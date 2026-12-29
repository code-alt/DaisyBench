//! Everything outside the microcontroller, as its firmware sees it: pin
//! voltages, bus devices, MIDI and a log.
//!
//! One [`McuIo`] outlives any number of firmware reloads. Methods marked RT are
//! used from the audio thread and never lock, allocate or wait.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, RwLock};

use board_core::{PinMode, Pull};
use crossbeam_queue::ArrayQueue;

/// GPIO numbers are below this. See `McuProfile::gpio_number`.
pub const PIN_COUNT: usize = 256;

const MIDI_IN_CAPACITY: usize = 4096;
const MIDI_OUT_CAPACITY: usize = 1024;
const LOG_CAPACITY: usize = 2000;

/// What the firmware has configured a pin as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PinUse {
    #[default]
    Unused,
    /// Analog without telling whether it is for the ADC; reported as [`PinMode::Adc`].
    Mode(PinMode),
    /// Wired to the SD card, whatever else the firmware does with it.
    SdCard,
}

impl PinUse {
    /// In the order of `db_pin_mode`.
    const ALL: [PinUse; 16] = [
        PinUse::Unused,
        PinUse::Mode(PinMode::GpioIn),
        PinUse::Mode(PinMode::GpioOut),
        PinUse::Mode(PinMode::GpioOutOpenDrain),
        PinUse::Mode(PinMode::Adc),
        PinUse::Mode(PinMode::Pwm),
        PinUse::Mode(PinMode::Dac),
        PinUse::Mode(PinMode::I2cScl),
        PinUse::Mode(PinMode::I2cSda),
        PinUse::Mode(PinMode::SpiSck),
        PinUse::Mode(PinMode::SpiMosi),
        PinUse::Mode(PinMode::SpiMiso),
        PinUse::Mode(PinMode::SpiCs),
        PinUse::Mode(PinMode::UartTx),
        PinUse::Mode(PinMode::UartRx),
        PinUse::SdCard,
    ];

    fn from_abi(value: u8) -> Self {
        Self::ALL
            .get(usize::from(value))
            .copied()
            .unwrap_or_default()
    }
}

fn pull_from_abi(value: u8) -> Pull {
    match value {
        1 => Pull::Up,
        2 => Pull::Down,
        _ => Pull::None,
    }
}

#[derive(Debug)]
struct Pin {
    mode: AtomicU8,
    pull: AtomicU8,
    /// Volts applied from outside, as `f32` bits; NaN while nothing is connected.
    input: AtomicU32,
    /// What the input's Schmitt trigger currently reads.
    level: AtomicBool,
    /// 0 to 1, as `f32` bits.
    output: AtomicU32,
    /// Whether there is a watcher or a source for it, so that other pins stay fast.
    is_watched: AtomicBool,
    has_source: AtomicBool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MidiPort {
    Usb = 0,
    Uart = 1,
}

/// Up to 16 bytes that the firmware sent in one go. Longer messages are split.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MidiChunk {
    pub port: MidiPort,
    pub time_us: u64,
    len: u8,
    data: [u8; 16],
}

impl MidiChunk {
    pub fn bytes(&self) -> &[u8] {
        &self.data[..usize::from(self.len)]
    }
}

#[derive(Debug)]
struct MidiInput {
    bytes: ArrayQueue<u8>,
    /// Keeps messages from different senders whole. Never taken by firmware.
    sending: Mutex<()>,
}

/// Something that answers at an I2C address.
pub trait I2cDevice: Send + Sync {
    /// Handles a write followed by a read, either of which may be empty.
    /// Returns whether the device acknowledged.
    fn transfer(&self, tx: &[u8], rx: &mut [u8]) -> bool;
}

/// Something on an SPI bus.
pub trait SpiDevice: Send + Sync {
    /// Called while the device is selected. `io` gives access to extra signals
    /// such as a display's data/command line.
    fn exchange(&self, io: &McuIo, tx: Option<&[u8]>, rx: Option<&mut [u8]>);
}

/// Something that reacts when the firmware switches a pin.
pub trait PinWatcher: Send + Sync {
    /// Must not lock or wait, unless no firmware would do this in its audio callback.
    fn changed(&self, io: &McuIo, pin: u16, high: bool);
}

/// Something that applies a voltage which depends on what the firmware does.
pub trait VoltageSource: Send + Sync {
    /// Must not lock or wait.
    fn volts(&self, io: &McuIo) -> f64;
}

struct SpiSlot {
    bus: u8,
    /// Active-low chip select, or `None` if the device is always selected.
    select: Option<u16>,
    device: Arc<dyn SpiDevice>,
}

#[derive(Default)]
struct Buses {
    i2c: Vec<(u8, u8, Arc<dyn I2cDevice>)>,
    spi: Vec<SpiSlot>,
    watchers: Vec<(u16, Arc<dyn PinWatcher>)>,
    sources: Vec<(u16, Arc<dyn VoltageSource>)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogSource {
    /// Printed by the firmware.
    Firmware,
    Info,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogLine {
    /// Counts up from zero, so a reader can ask for what it has not seen.
    pub sequence: u64,
    pub source: LogSource,
    pub text: String,
}

#[derive(Default)]
struct Log {
    lines: VecDeque<LogLine>,
    next_sequence: u64,
    /// Printed text without a line break yet.
    partial: String,
}

impl Log {
    fn push(&mut self, source: LogSource, text: String) {
        if self.lines.len() == LOG_CAPACITY {
            self.lines.pop_front();
        }
        self.lines.push_back(LogLine {
            sequence: self.next_sequence,
            source,
            text,
        });
        self.next_sequence += 1;
    }
}

/// A folder that serves as the SD card.
#[derive(Debug)]
struct Card {
    folder: PathBuf,
    /// The log says where it is.
    announced: bool,
}

pub struct McuIo {
    logic_volts: f32,
    pins: Box<[Pin]>,
    midi_in: [MidiInput; 2],
    midi_out: ArrayQueue<MidiChunk>,
    dropped_midi: AtomicU64,
    buses: RwLock<Buses>,
    card: Mutex<Option<Card>>,
    log: Mutex<Log>,
}

impl McuIo {
    pub fn new(logic_volts: f64) -> Arc<Self> {
        let midi_input = || MidiInput {
            bytes: ArrayQueue::new(MIDI_IN_CAPACITY),
            sending: Mutex::new(()),
        };
        let pin = |_| Pin {
            mode: AtomicU8::new(0),
            pull: AtomicU8::new(0),
            input: AtomicU32::new(f32::NAN.to_bits()),
            level: AtomicBool::new(false),
            output: AtomicU32::new(0),
            is_watched: AtomicBool::new(false),
            has_source: AtomicBool::new(false),
        };
        Arc::new(Self {
            logic_volts: logic_volts as f32,
            pins: (0..PIN_COUNT).map(pin).collect(),
            midi_in: [midi_input(), midi_input()],
            midi_out: ArrayQueue::new(MIDI_OUT_CAPACITY),
            dropped_midi: AtomicU64::new(0),
            buses: RwLock::default(),
            card: Mutex::default(),
            log: Mutex::default(),
        })
    }

    fn pin(&self, pin: u16) -> Option<&Pin> {
        self.pins.get(usize::from(pin))
    }

    // --- The outside world ---------------------------------------------------

    /// RT. Applies a voltage to a pin.
    pub fn set_input(&self, pin: u16, volts: f64) {
        let Some(pin) = self.pin(pin) else { return };
        let volts = volts as f32;
        pin.input.store(volts.to_bits(), Relaxed);
        // STM32 inputs switch at 0.3 and 0.7 times the supply and hold between.
        if volts >= 0.7 * self.logic_volts {
            pin.level.store(true, Relaxed);
        } else if volts <= 0.3 * self.logic_volts {
            pin.level.store(false, Relaxed);
        }
    }

    /// RT. The voltage applied to a pin, or `None` if nothing is connected.
    pub fn input_volts(&self, pin: u16) -> Option<f64> {
        let state = self.pin(pin)?;
        // The list is only locked for writing while a board is set up.
        if state.has_source.load(Relaxed)
            && let Ok(buses) = self.buses.try_read()
            && let Some((_, source)) = buses.sources.iter().find(|(p, _)| *p == pin)
        {
            return Some(source.volts(self));
        }
        let volts = f32::from_bits(state.input.load(Relaxed));
        (!volts.is_nan()).then_some(f64::from(volts))
    }

    /// RT. What the pin drives: a level, PWM duty cycle or DAC value from 0 to 1.
    pub fn output(&self, pin: u16) -> f64 {
        self.pin(pin)
            .map_or(0.0, |p| f64::from(f32::from_bits(p.output.load(Relaxed))))
    }

    /// RT. The voltage at a pin: that of the circuit, or else what the pin
    /// drives. PWM counts with its average.
    pub fn pin_volts(&self, pin: u16) -> Option<f64> {
        let drives = matches!(
            self.pin_use(pin).0,
            PinUse::Mode(PinMode::GpioOut | PinMode::Pwm | PinMode::Dac)
        );
        let own = || drives.then(|| self.output(pin) * f64::from(self.logic_volts));
        self.input_volts(pin).or_else(own)
    }

    /// RT. How the firmware has configured the pin.
    pub fn pin_use(&self, pin: u16) -> (PinUse, Pull) {
        self.pin(pin).map_or((PinUse::Unused, Pull::None), |p| {
            (
                PinUse::from_abi(p.mode.load(Relaxed)),
                pull_from_abi(p.pull.load(Relaxed)),
            )
        })
    }

    /// Sends a MIDI message to the firmware. Returns false, sending nothing, if
    /// its buffer is full.
    pub fn send_midi(&self, port: MidiPort, message: &[u8]) -> bool {
        let input = &self.midi_in[port as usize];
        let _whole_messages = input.sending.lock().unwrap_or_else(|e| e.into_inner());
        if input.bytes.capacity() - input.bytes.len() < message.len() {
            self.dropped_midi.fetch_add(1, Relaxed);
            return false;
        }
        for &byte in message {
            // Only consumers run concurrently, so there is still room.
            let _ = input.bytes.push(byte);
        }
        true
    }

    /// RT. Takes the oldest MIDI output of the firmware.
    pub fn receive_midi(&self) -> Option<MidiChunk> {
        self.midi_out.pop()
    }

    /// Messages lost because the receiving side did not keep up.
    pub fn dropped_midi(&self) -> u64 {
        self.dropped_midi.load(Relaxed)
    }

    pub fn attach_i2c(&self, bus: u8, address: u8, device: Arc<dyn I2cDevice>) {
        let mut buses = self.buses.write().unwrap_or_else(|e| e.into_inner());
        buses.i2c.push((bus, address, device));
    }

    pub fn attach_spi(&self, bus: u8, select: Option<u16>, device: Arc<dyn SpiDevice>) {
        let mut buses = self.buses.write().unwrap_or_else(|e| e.into_inner());
        buses.spi.push(SpiSlot {
            bus,
            select,
            device,
        });
    }

    /// What a pin puts out when it is high.
    pub fn logic_volts(&self) -> f64 {
        f64::from(self.logic_volts)
    }

    /// Tells a part whenever the firmware switches one of these pins.
    pub fn attach_watcher(&self, pins: &[u16], watcher: Arc<dyn PinWatcher>) {
        let mut buses = self.buses.write().unwrap_or_else(|e| e.into_inner());
        for &number in pins {
            if let Some(pin) = self.pin(number) {
                buses.watchers.push((number, watcher.clone()));
                pin.is_watched.store(true, Relaxed);
            }
        }
    }

    /// Replaces the voltage of `set_input` by one that is asked for whenever the
    /// firmware reads the pin.
    pub fn attach_source(&self, number: u16, source: Arc<dyn VoltageSource>) {
        let mut buses = self.buses.write().unwrap_or_else(|e| e.into_inner());
        if let Some(pin) = self.pin(number) {
            buses.sources.push((number, source));
            pin.has_source.store(true, Relaxed);
        }
    }

    /// Unplugs everything, to make way for another board.
    pub fn detach_all(&self) {
        *self.buses.write().unwrap_or_else(|e| e.into_inner()) = Buses::default();
        for pin in &self.pins {
            pin.input.store(f32::NAN.to_bits(), Relaxed);
            pin.level.store(false, Relaxed);
            pin.is_watched.store(false, Relaxed);
            pin.has_source.store(false, Relaxed);
        }
    }

    /// Puts an SD card in the slot, whose files are those of `folder`. The folder is
    /// made when firmware first looks for the card.
    pub fn insert_card(&self, folder: PathBuf) {
        let card = Card {
            folder,
            announced: false,
        };
        *self.card.lock().unwrap_or_else(|e| e.into_inner()) = Some(card);
    }

    pub fn log(&self, source: LogSource, text: impl Into<String>) {
        let mut log = self.log.lock().unwrap_or_else(|e| e.into_inner());
        log.push(source, text.into());
    }

    /// Log lines from `sequence` on, oldest first.
    pub fn log_since(&self, sequence: u64) -> Vec<LogLine> {
        let log = self.log.lock().unwrap_or_else(|e| e.into_inner());
        let new = log.lines.iter().filter(|l| l.sequence >= sequence);
        new.cloned().collect()
    }

    /// Returns every pin to its state after a reset, before new firmware starts.
    pub(crate) fn reset(&self) {
        for pin in &self.pins {
            pin.mode.store(0, Relaxed);
            pin.pull.store(0, Relaxed);
            pin.output.store(0, Relaxed);
        }
        for input in &self.midi_in {
            while input.bytes.pop().is_some() {}
        }
        if let Some(card) = &mut *self.card.lock().unwrap_or_else(|e| e.into_inner()) {
            card.announced = false;
        }
    }

    // --- The firmware --------------------------------------------------------

    pub(crate) fn configure(&self, pin: u16, mode: u8, pull: u8) {
        if self.pin_use(pin).0 == PinUse::SdCard {
            return;
        }
        if let Some(pin) = self.pin(pin) {
            pin.mode.store(mode, Relaxed);
            pin.pull.store(pull, Relaxed);
        }
    }

    pub(crate) fn read_level(&self, number: u16) -> bool {
        let Some(pin) = self.pin(number) else {
            return false;
        };
        let (pin_use, pull) = self.pin_use(number);
        let driven_high = self.output(number) >= 0.5;
        match pin_use {
            PinUse::Mode(PinMode::GpioOut) => driven_high,
            PinUse::Mode(PinMode::GpioOutOpenDrain) if !driven_high => false,
            _ if pin.has_source.load(Relaxed) => {
                let volts = self.input_volts(number).unwrap_or(0.0);
                volts >= f64::from(self.logic_volts) / 2.0
            }
            _ if self.input_volts(number).is_some() => pin.level.load(Relaxed),
            _ => pull == Pull::Up,
        }
    }

    /// RT. Drives a pin as the firmware would, with a value from 0 to 1.
    pub fn write_output(&self, number: u16, value: f32) {
        let Some(pin) = self.pin(number) else { return };
        let before = pin.output.swap(value.clamp(0.0, 1.0).to_bits(), Relaxed);
        let is_high = value >= 0.5;
        if pin.is_watched.load(Relaxed)
            && (f32::from_bits(before) >= 0.5) != is_high
            && let Ok(buses) = self.buses.try_read()
        {
            for (_, watcher) in buses.watchers.iter().filter(|(p, _)| *p == number) {
                watcher.changed(self, number, is_high);
            }
        }
    }

    pub(crate) fn read_adc(&self, pin: u16) -> u16 {
        let volts = self.input_volts(pin).unwrap_or(0.0) as f32;
        // Casting saturates, as the converter does.
        (volts / self.logic_volts * 65535.0).round() as u16
    }

    pub(crate) fn i2c_transfer(&self, bus: u8, address: u8, tx: &[u8], rx: &mut [u8]) -> bool {
        let device = {
            let buses = self.buses.read().unwrap_or_else(|e| e.into_inner());
            let matching = |(b, a, _): &&(u8, u8, _)| *b == bus && *a == address;
            buses.i2c.iter().find(matching).map(|(_, _, d)| d.clone())
        };
        device.is_some_and(|d| d.transfer(tx, rx))
    }

    /// `hardware_select` is the chip-select pin if the peripheral drives it.
    pub(crate) fn spi_transfer(
        &self,
        bus: u8,
        hardware_select: Option<u16>,
        tx: Option<&[u8]>,
        mut rx: Option<&mut [u8]>,
    ) {
        if let Some(rx) = &mut rx {
            rx.fill(0xff);
        }
        let devices: Vec<_> = {
            let buses = self.buses.read().unwrap_or_else(|e| e.into_inner());
            let selected = |slot: &&SpiSlot| {
                slot.bus == bus
                    && slot.select.is_none_or(|pin| {
                        hardware_select == Some(pin)
                            || (self.pin_use(pin).0 != PinUse::Unused && self.output(pin) < 0.5)
                    })
            };
            let all = buses.spi.iter().filter(selected);
            all.map(|s| (s.select.is_some(), s.device.clone()))
                .collect()
        };
        // All of them listen. Parts without a select pin, such as LED strips, do not answer
        // if another one can.
        let answers = devices.iter().position(|(has_select, _)| *has_select);
        for (index, (_, device)) in devices.iter().enumerate() {
            let is_answer = index == answers.unwrap_or(0);
            device.exchange(self, tx, if is_answer { rx.take() } else { None });
        }
    }

    /// The folder of the SD card, if there is one.
    pub(crate) fn open_card(&self) -> Option<PathBuf> {
        let mut slot = self.card.lock().unwrap_or_else(|e| e.into_inner());
        let card = slot.as_mut()?;
        let folder = card.folder.display();
        if let Err(error) = std::fs::create_dir_all(&card.folder) {
            let text = format!("The folder for the SD card, {folder}, cannot be made: {error}");
            self.log(LogSource::Error, text);
            return None;
        }
        if !card.announced {
            self.log(
                LogSource::Info,
                format!("The SD card is the folder {folder}"),
            );
            card.announced = true;
        }
        // In this form, Windows gives no names a special meaning.
        let plain = std::fs::canonicalize(&card.folder);
        Some(plain.unwrap_or_else(|_| card.folder.clone()))
    }

    pub(crate) fn take_midi(&self, port: u8, out: &mut [u8]) -> usize {
        let Some(input) = self.midi_in.get(usize::from(port)) else {
            return 0;
        };
        let mut count = 0;
        while count < out.len() {
            let Some(byte) = input.bytes.pop() else { break };
            out[count] = byte;
            count += 1;
        }
        count
    }

    pub(crate) fn put_midi(&self, port: u8, time_us: u64, message: &[u8]) {
        let port = if port == MidiPort::Usb as u8 {
            MidiPort::Usb
        } else {
            MidiPort::Uart
        };
        for part in message.chunks(16) {
            let mut data = [0; 16];
            data[..part.len()].copy_from_slice(part);
            let chunk = MidiChunk {
                port,
                time_us,
                len: part.len() as u8,
                data,
            };
            if self.midi_out.push(chunk).is_err() {
                self.dropped_midi.fetch_add(1, Relaxed);
            }
        }
    }

    pub(crate) fn print(&self, text: &str) {
        let mut log = self.log.lock().unwrap_or_else(|e| e.into_inner());
        log.partial.push_str(text);
        while let Some(end) = log.partial.find('\n') {
            let rest = log.partial.split_off(end + 1);
            let line = std::mem::replace(&mut log.partial, rest);
            log.push(LogSource::Firmware, line.trim_end().to_owned());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use super::*;

    const INPUT: u8 = 1;
    const OUTPUT: u8 = 2;
    const OPEN_DRAIN: u8 = 3;

    #[test]
    fn inputs_switch_with_hysteresis() {
        let io = McuIo::new(3.3);
        io.configure(5, INPUT, 0);
        let read_at = |volts| {
            io.set_input(5, volts);
            io.read_level(5)
        };
        assert!(!read_at(0.0));
        assert!(!read_at(1.65), "holds low in the undefined band");
        assert!(read_at(2.4));
        assert!(read_at(1.65), "holds high in the undefined band");
        assert!(!read_at(0.9));
    }

    #[test]
    fn unconnected_inputs_follow_their_pull() {
        let io = McuIo::new(3.3);
        for (pull, expected) in [(0, false), (1, true), (2, false)] {
            io.configure(5, INPUT, pull);
            assert_eq!(io.read_level(5), expected);
        }
        io.configure(5, INPUT, 0);
        io.set_input(5, 3.3);
        assert!(io.read_level(5));
        io.detach_all();
        assert_eq!((io.read_level(5), io.input_volts(5)), (false, None));
    }

    #[test]
    fn outputs_read_back_what_they_drive() {
        let io = McuIo::new(3.3);
        io.set_input(5, 3.3);
        io.configure(5, OUTPUT, 0);
        assert!(!io.read_level(5));
        io.write_output(5, 1.0);
        assert!(io.read_level(5));

        io.configure(5, OPEN_DRAIN, 0);
        assert!(io.read_level(5), "released, so the pull-up wins");
        io.write_output(5, 0.0);
        assert!(!io.read_level(5));
    }

    #[test]
    fn pins_of_the_sd_card_stay_with_it() {
        let io = McuIo::new(3.3);
        let sd_card = PinUse::ALL.len() as u8 - 1;
        io.configure(5, INPUT, 1);
        io.configure(5, sd_card, 0);
        io.configure(5, INPUT, 1);
        assert_eq!(io.pin_use(5).0, PinUse::SdCard);
        io.reset();
        assert_eq!(io.pin_use(5).0, PinUse::Unused);
    }

    #[test]
    fn the_folder_of_the_sd_card_is_made_when_needed() {
        let io = McuIo::new(3.3);
        assert_eq!(io.open_card(), None, "the slot is empty");
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("sdcard");
        io.insert_card(folder.clone());
        assert!(!folder.exists());
        io.open_card().unwrap();
        assert!(folder.is_dir());
        io.open_card().unwrap();
        assert_eq!(io.log_since(0).len(), 1, "said once");

        std::fs::write(dir.path().join("file"), "").unwrap();
        io.insert_card(dir.path().join("file"));
        assert_eq!(io.open_card(), None);
        assert_eq!(io.log_since(1)[0].source, LogSource::Error);
    }

    #[test]
    fn adc_covers_the_supply_range_and_saturates() {
        let io = McuIo::new(3.3);
        for (volts, expected) in [
            (-1.0, 0),
            (0.0, 0),
            (1.65, 32768),
            (3.3, 65535),
            (5.0, 65535),
        ] {
            io.set_input(5, volts);
            assert_eq!(io.read_adc(5), expected, "{volts} V");
        }
        assert_eq!(io.read_adc(6), 0, "nothing connected");
    }

    #[test]
    fn parts_follow_the_pins_at_once() {
        /// Repeats pin 5 on pin 6, and gives pin 7 as many volts as pin 5 has been high.
        #[derive(Default)]
        struct Follower(AtomicU32);
        impl PinWatcher for Follower {
            fn changed(&self, io: &McuIo, _: u16, high: bool) {
                io.set_input(6, if high { 3.3 } else { 0.0 });
                self.0.fetch_add(u32::from(high), Relaxed);
            }
        }
        impl VoltageSource for Follower {
            fn volts(&self, _: &McuIo) -> f64 {
                f64::from(self.0.load(Relaxed))
            }
        }
        let io = McuIo::new(3.3);
        let follower = Arc::new(Follower::default());
        io.attach_watcher(&[5], follower.clone());
        io.attach_source(7, follower);
        assert!(!io.read_level(7));
        for high in [1.0, 1.0, 0.0, 1.0] {
            io.write_output(5, high);
            assert_eq!(io.read_level(6), high == 1.0);
        }
        assert_eq!(io.input_volts(7), Some(2.0));
        assert!(io.read_level(7));
        assert_eq!(io.read_adc(7), 39718);
        io.detach_all();
        assert_eq!(io.input_volts(7), None);
    }

    #[test]
    fn numbers_outside_the_pin_bank_are_ignored() {
        let io = McuIo::new(3.3);
        io.configure(crate::abi::NO_PIN, OUTPUT, 0);
        io.write_output(crate::abi::NO_PIN, 1.0);
        io.set_input(crate::abi::NO_PIN, 1.0);
        assert!(!io.read_level(crate::abi::NO_PIN));
        assert_eq!(io.read_adc(crate::abi::NO_PIN), 0);
    }

    #[test]
    fn a_full_midi_input_drops_whole_messages() {
        let io = McuIo::new(3.3);
        let message = [0x90, 60, 100];
        let mut sent = 0;
        while io.send_midi(MidiPort::Usb, &message) {
            sent += 1;
        }
        assert_eq!(sent, MIDI_IN_CAPACITY / 3);
        assert_eq!(io.dropped_midi(), 1);

        let mut received = vec![0; MIDI_IN_CAPACITY];
        let count = io.take_midi(0, &mut received);
        assert_eq!(count, sent * 3);
        assert!(received[..count].chunks(3).all(|m| m == message));
        assert_eq!(io.take_midi(1, &mut received), 0, "ports are separate");
    }

    #[test]
    fn long_midi_output_is_split_but_complete() {
        let io = McuIo::new(3.3);
        let message: Vec<u8> = (0..40).collect();
        io.put_midi(1, 7, &message);
        let mut received = Vec::new();
        while let Some(chunk) = io.receive_midi() {
            assert_eq!((chunk.port, chunk.time_us), (MidiPort::Uart, 7));
            received.extend_from_slice(chunk.bytes());
        }
        assert_eq!(received, message);
    }

    #[test]
    fn printed_text_is_split_into_lines() {
        let io = McuIo::new(3.3);
        io.print("one\r\ntw");
        io.print("o\nthree");
        io.log(LogSource::Error, "bad");
        let lines = io.log_since(0);
        let texts: Vec<_> = lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, ["one", "two", "bad"]);
        assert_eq!(io.log_since(2), lines[2..]);
    }

    #[test]
    fn spi_devices_answer_only_while_selected() {
        struct Echo;
        impl SpiDevice for Echo {
            fn exchange(&self, _: &McuIo, tx: Option<&[u8]>, rx: Option<&mut [u8]>) {
                if let (Some(tx), Some(rx)) = (tx, rx) {
                    rx.copy_from_slice(tx);
                }
            }
        }
        let io = McuIo::new(3.3);
        io.attach_spi(0, Some(9), Arc::new(Echo));
        let transfer = |hardware_select| {
            let mut rx = [0; 2];
            io.spi_transfer(0, hardware_select, Some(&[1, 2]), Some(&mut rx));
            rx
        };
        assert_eq!(transfer(None), [0xff, 0xff], "select pin not configured");
        io.configure(9, OUTPUT, 0);
        assert_eq!(transfer(None), [1, 2]);
        io.write_output(9, 1.0);
        assert_eq!(transfer(None), [0xff, 0xff]);
        assert_eq!(transfer(Some(9)), [1, 2], "selected by the peripheral");
    }

    #[test]
    fn spi_devices_without_a_select_pin_listen_to_everything() {
        #[derive(Default)]
        struct Listener(AtomicUsize);
        impl SpiDevice for Listener {
            fn exchange(&self, _: &McuIo, tx: Option<&[u8]>, rx: Option<&mut [u8]>) {
                let count = tx.map_or(0, <[u8]>::len);
                self.0.fetch_add(count, Relaxed);
                if let Some(rx) = rx {
                    rx.fill(7);
                }
            }
        }
        let io = McuIo::new(3.3);
        let (strip, display) = (Arc::new(Listener::default()), Arc::new(Listener::default()));
        io.attach_spi(0, None, strip.clone());
        io.attach_spi(0, Some(9), display.clone());
        io.spi_transfer(0, None, Some(&[1, 2]), None);
        let mut rx = [0; 3];
        io.spi_transfer(0, Some(9), Some(&[1, 2, 3]), Some(&mut rx));
        assert_eq!(rx, [7; 3]);
        assert_eq!(strip.0.load(Relaxed), 5);
        assert_eq!(display.0.load(Relaxed), 3);
    }
}
