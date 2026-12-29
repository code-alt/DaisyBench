//! Chips that give the microcontroller more pins.
//!
//! The firmware talks to them much faster than the circuit is simulated. So they react
//! to its pins at once, and exchange levels and voltages with the circuit through
//! atomics whenever that takes a step.

use std::sync::atomic::{
    AtomicBool, AtomicU8, AtomicU16, AtomicU64,
    Ordering::{AcqRel, Acquire, Relaxed, Release},
};

use mcu_runtime::{I2cDevice, McuIo, PinWatcher, VoltageSource};

use crate::workbench::Shared;

/// An input of a chip. If it is wired to a pin of the microcontroller, that is asked;
/// if not, the circuit says how it is.
#[derive(Debug, Default)]
pub struct Line {
    pub gpio: Option<u16>,
    pub high: AtomicBool,
}

impl Line {
    pub fn is_high(&self, io: &McuIo) -> bool {
        match self.gpio {
            Some(pin) => io.output(pin) >= 0.5,
            None => self.high.load(Relaxed),
        }
    }
}

/// CD4051: the pin sees the voltage of the input that is selected.
#[derive(Debug)]
pub struct Mux {
    pub inputs: [Shared; 8],
    /// `a`, `b`, `c`, `inh`.
    pub lines: [Line; 4],
}

impl VoltageSource for Mux {
    fn volts(&self, io: &McuIo) -> f64 {
        let [a, b, c, off] = [0, 1, 2, 3].map(|i| usize::from(self.lines[i].is_high(io)));
        if off == 1 {
            return 0.0;
        }
        self.inputs[a | b << 1 | c << 2].get()
    }
}

/// CD4021s in a row, up to 8. Bit 0 is `p8` of the one next to the microcontroller,
/// which comes out first.
#[derive(Debug)]
pub struct InputRegister {
    pub clock: u16,
    pub latch: u16,
    pub data: u16,
    pub inputs: AtomicU64,
    pub state: AtomicU64,
}

impl InputRegister {
    /// Takes over the inputs for as long as `latch` is high.
    pub fn refresh(&self, io: &McuIo) {
        if io.output(self.latch) >= 0.5 {
            self.state.store(self.inputs.load(Acquire), Release);
        }
        self.show(io);
    }

    fn show(&self, io: &McuIo) {
        let is_high = self.state.load(Acquire) & 1 == 1;
        io.set_input(self.data, if is_high { io.logic_volts() } else { 0.0 });
    }
}

impl PinWatcher for InputRegister {
    fn changed(&self, io: &McuIo, pin: u16, high: bool) {
        if pin == self.clock && high && io.output(self.latch) < 0.5 {
            let _ = self.state.try_update(AcqRel, Acquire, |s| Some(s >> 1));
        }
        self.refresh(io);
    }
}

/// 74HC595s in a row, up to 8. Bit 0 is `qa` of the one next to the microcontroller.
#[derive(Debug)]
pub struct OutputRegister {
    pub data: u16,
    pub clock: u16,
    pub latch: u16,
    /// Clears the register while it is low.
    pub clear: Line,
    pub state: AtomicU64,
    pub outputs: AtomicU64,
}

impl PinWatcher for OutputRegister {
    fn changed(&self, io: &McuIo, pin: u16, high: bool) {
        if !self.clear.is_high(io) {
            self.state.store(0, Release);
        } else if pin == self.clock && high {
            let bit = u64::from(io.output(self.data) >= 0.5);
            let shift = |state: u64| Some(state << 1 | bit);
            let _ = self.state.try_update(AcqRel, Acquire, shift);
        }
        if pin == self.latch && high {
            self.outputs.store(self.state.load(Acquire), Release);
        }
    }
}

/// MCP23017, without interrupts.
#[derive(Debug)]
pub struct Expander {
    registers: [AtomicU8; 0x16],
    selected: AtomicU8,
    /// What is on the pins. Port A has the lower 8 bits.
    pub levels: AtomicU16,
}

impl Default for Expander {
    fn default() -> Self {
        Self {
            // Every pin is an input at first.
            registers: std::array::from_fn(|i| AtomicU8::new(if i < 2 { 0xff } else { 0 })),
            selected: AtomicU8::new(0),
            levels: AtomicU16::new(0),
        }
    }
}

impl Expander {
    const DIRECTION: u8 = 0x00;
    const INVERSION: u8 = 0x02;
    const CONTROL: u8 = 0x0a;
    const PULL_UPS: u8 = 0x0c;
    const PINS: u8 = 0x12;
    const OUTPUTS: u8 = 0x14;

    fn pair(&self, register: u8) -> u16 {
        let at = usize::from(register);
        u16::from_le_bytes([at, at + 1].map(|i| self.registers[i].load(Relaxed)))
    }

    /// Whether a pin pulls high, pulls low and has its pull-up switched on.
    pub fn drive(&self, pin: usize) -> [bool; 3] {
        let bit = |register| self.pair(register) >> pin & 1 == 1;
        let is_output = !bit(Self::DIRECTION);
        let high = bit(Self::OUTPUTS);
        [is_output && high, is_output && !high, bit(Self::PULL_UPS)]
    }

    fn read(&self, register: u8) -> u8 {
        if register & 0xfe == Self::PINS {
            let inverted = self.pair(Self::INVERSION) & self.pair(Self::DIRECTION);
            let levels = self.levels.load(Relaxed) ^ inverted;
            return levels.to_le_bytes()[usize::from(register & 1)];
        }
        let value = self.registers.get(usize::from(register));
        value.map_or(0, |value| value.load(Relaxed))
    }

    fn write(&self, register: u8, value: u8) {
        let (register, twin) = match register & 0xfe {
            // Writing to the pins is writing to the outputs.
            Self::PINS => (register - Self::PINS + Self::OUTPUTS, None),
            // Both addresses are the same register.
            Self::CONTROL => (register, Some(register ^ 1)),
            _ => (register, None),
        };
        for at in [Some(register), twin].into_iter().flatten() {
            if let Some(target) = self.registers.get(usize::from(at)) {
                target.store(value, Relaxed);
            }
        }
    }

    /// Registers follow each other, or alternate between the ports if bit 5 is set.
    fn next(&self) -> u8 {
        let at = self.selected.load(Relaxed);
        let stays = self.read(Self::CONTROL) & 0x20 != 0;
        let next = if stays { at ^ 1 } else { (at + 1) % 0x16 };
        self.selected.store(next, Relaxed);
        at
    }
}

impl I2cDevice for Expander {
    fn transfer(&self, tx: &[u8], rx: &mut [u8]) -> bool {
        if let Some((&register, data)) = tx.split_first() {
            self.selected.store(register % 0x16, Relaxed);
            for &value in data {
                self.write(self.next(), value);
            }
        }
        for value in rx {
            *value = self.read(self.next());
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_expander_drives_and_reads_its_pins() {
        let chip = Expander::default();
        chip.levels.store(0x8001, Relaxed);
        assert_eq!(chip.drive(0), [false; 3]);
        chip.transfer(&[0x00, 0xfe, 0x7f], &mut []);
        chip.transfer(&[0x12, 0x01], &mut []);
        chip.transfer(&[0x0d, 0x01], &mut []);
        assert_eq!(chip.drive(0), [true, false, false]);
        assert_eq!(chip.drive(15), [false, true, false]);
        assert_eq!(chip.drive(8), [false, false, true]);
        chip.transfer(&[0x02, 0x06], &mut []);
        let mut read = [0; 2];
        chip.transfer(&[0x12], &mut read);
        assert_eq!(read, [0x07, 0x80], "two of the inputs are inverted");
    }

    #[test]
    fn a_multiplexer_asks_the_pins() {
        let mux = Mux {
            inputs: std::array::from_fn(|i| Shared::new(i as f64 / 10.0)),
            lines: std::array::from_fn(|i| Line {
                gpio: (i < 2).then_some(i as u16),
                high: AtomicBool::new(i == 2),
            }),
        };
        let io = McuIo::new(3.3);
        assert_eq!(mux.volts(&io), 0.4);
        io.write_output(1, 1.0);
        assert_eq!(mux.volts(&io), 0.6);
        mux.lines[3].high.store(true, Relaxed);
        assert_eq!(mux.volts(&io), 0.0);
    }
}
