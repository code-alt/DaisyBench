//! Runs firmware and board together, offline.

use std::path::Path;
use std::time::{Duration, Instant};

use board_core::resolve::Owner;
use board_core::{PinMode, Pull, ValidatedBoard};
use mcu_runtime::{
    AudioFormat, ClockMode, Fault, LoadError, LogSource, MainState, McuIo, MidiPort, PinMismatch,
    PinUse, Project, compare_pins, start,
};
use sim_devices::{Automation, Panel, Workbench};

use crate::card::CardCopy;
use crate::signal::{Signal, SignalError};
use crate::{DisplayFrame, Frame};

/// Time between updates of controls and pins, in microseconds.
const STEP_US: u64 = 1000;
/// How long the firmware may take to start its audio, in its own time. After that,
/// it counts as a program without sound.
const STARTUP_LIMIT_US: u64 = 5_000_000;

#[derive(Debug, Clone, PartialEq)]
pub struct MidiMessage {
    /// Seconds from the start of the audio or, if there is none, from reset.
    pub at: f64,
    pub port: MidiPort,
    pub bytes: Vec<u8>,
}

/// Everything that decides what a run sounds like.
pub struct Scenario<'a> {
    pub board: &'a ValidatedBoard,
    pub input: &'a Signal,
    /// Folder of the project, for relative file names in `input` and the SD card.
    pub folder: &'a Path,
    pub seconds: f64,
    /// Control positions from the start on, by index into the board's controls.
    pub controls: &'a [(usize, f64)],
    pub automation: &'a Automation,
    /// In order of time.
    pub midi: &'a [MidiMessage],
}

#[derive(Debug, thiserror::Error)]
pub enum RenderError {
    #[error(transparent)]
    Load(#[from] LoadError),
    #[error(transparent)]
    Signal(#[from] SignalError),
    #[error("cannot copy the files for the SD card: {0}")]
    Card(#[source] std::io::Error),
    #[error("the firmware crashed before starting its audio: {}", .0.cause())]
    CrashedEarly(Box<Fault>),
}

/// A pin that the firmware has set up.
#[derive(Debug, Clone, PartialEq)]
pub struct PinState {
    pub pin: String,
    /// What the board calls it.
    pub label: Option<String>,
    pub mode: PinMode,
    pub pull: Pull,
    /// For PWM, the average.
    pub volts: Option<f64>,
}

/// The result of a run.
#[derive(Debug, Clone)]
pub struct Rendered {
    pub format: AudioFormat,
    /// Whether the firmware ever started its audio. If not, `output` is silent.
    pub plays_audio: bool,
    pub input: Vec<Frame>,
    pub output: Vec<Frame>,
    pub faults: Vec<Fault>,
    pub main_state: MainState,
    /// The main loop never waited, so the run may not be exactly repeatable.
    pub main_loop_spins: bool,
    /// Pins that board and firmware use differently.
    pub pin_mismatches: Vec<PinMismatch>,
    /// Lines the firmware printed, and what the SD card has to say.
    pub printed: Vec<String>,
    /// MIDI the firmware sent, with times in seconds.
    pub midi: Vec<MidiMessage>,
    /// LED currents in amperes, once per millisecond.
    pub leds: Vec<(String, Vec<f32>)>,
    /// What each display showed at the end.
    pub displays: Vec<(String, DisplayFrame)>,
    /// What was on each character display at the end.
    pub texts: Vec<(String, [String; 2])>,
    /// Colours of the LEDs on strips and button grids at the end.
    pub lights: Vec<(String, Vec<[u8; 3]>)>,
    /// Positions of the controls at the end.
    pub controls: Vec<(String, f64)>,
    /// Voltages of the nets at the end, where something determines them.
    pub nets: Vec<(String, Option<f64>)>,
    /// The pins that the firmware used at the end.
    pub pins: Vec<PinState>,
    /// The SD card as it was left, if there is one.
    pub card: Option<CardCopy>,
    /// Time this computer spent in the audio callback, as a fraction of real
    /// time. Says nothing about the microcontroller.
    pub load: f64,
}

impl Rendered {
    pub fn channel(&self, index: usize) -> Vec<f32> {
        self.output.iter().map(|f| f[index]).collect()
    }
}

fn pin_states(board: &ValidatedBoard, io: &McuIo, panel: &Panel) -> Vec<PinState> {
    let board = board.board();
    let pins = board.mcu_pins().filter_map(|(index, pin, config)| {
        let number = board.profile().gpio_number(index)?;
        let (PinUse::Mode(mode), pull) = io.pin_use(number) else {
            return None;
        };
        let net = board.net_of(Owner::Mcu, index);
        Some(PinState {
            pin: pin.name.clone(),
            label: config.and_then(|c| c.label.clone()),
            mode,
            pull,
            volts: net
                .and_then(|n| panel.net_volts(n))
                .or_else(|| io.pin_volts(number)),
        })
    });
    pins.collect()
}

/// Starts the firmware from reset and runs it for `scenario.seconds` of audio.
///
/// The callback's output is recorded without the latency of a real converter:
/// an impulse passed straight through comes out at the same sample.
///
/// Firmware that only blinks an LED, say, has no audio to wait for. Its time starts
/// at reset.
pub fn render(dll: &Path, scenario: &Scenario) -> Result<Rendered, RenderError> {
    if let Some(rendered) = run(dll, scenario, true)? {
        return Ok(rendered);
    }
    let rendered = run(dll, scenario, false)?;
    Ok(rendered.expect("it did not wait for audio"))
}

/// Returns nothing if there is no audio, but it should wait for that.
fn run(
    dll: &Path,
    scenario: &Scenario,
    wait_for_audio: bool,
) -> Result<Option<Rendered>, RenderError> {
    let io = McuIo::new(scenario.board.board().profile().logic_volts());
    let card = CardCopy::of(&scenario.folder.join(Project::CARD_FOLDER));
    let card = card.map_err(RenderError::Card)?;
    io.insert_card(card.folder());
    let mut bench = Workbench::new(scenario.board, io.clone());
    let panel = bench.panel().clone();
    for &(control, value) in scenario.controls {
        panel.set(control, value);
    }
    scenario.automation.apply(&panel, 0.0);
    // Let contacts settle before the power comes on.
    for _ in 0..50 {
        bench.step(STEP_US as f64);
    }

    let (main_loop, mut processor) = start(dll, &io, ClockMode::Lockstep)?;
    if !wait_for_audio {
        main_loop.run_until(0);
    } else if !main_loop.run_until_audio(STARTUP_LIMIT_US, || bench.step(STEP_US as f64)) {
        return match main_loop.crash() {
            Some(crash) => Err(RenderError::CrashedEarly(Box::new(crash))),
            None => Ok(None),
        };
    }

    let format = processor.format();
    let rate = f64::from(format.sample_rate);
    let count = (scenario.seconds * rate).round() as usize;
    let input = scenario.input.frames(count, rate, scenario.folder)?;

    let started_us = main_loop.now();
    let mut now = started_us;
    let mut output: Vec<Frame> = Vec::with_capacity(count);
    let mut waiting_midi = scenario.midi.iter().peekable();
    let mut leds: Vec<(String, Vec<f32>)> = panel
        .leds()
        .map(|(name, _)| (name.to_owned(), Vec::new()))
        .collect();
    let mut main_loop_spins = false;
    let mut busy = Duration::ZERO;
    while output.len() < count {
        let block_time = started_us + (output.len() as f64 * 1e6 / rate).round() as u64;
        // At least once per block, so that things due at time zero happen first.
        loop {
            let next = (now + STEP_US).min(block_time).max(now);
            let seconds = (next - started_us) as f64 * 1e-6;
            scenario.automation.apply(&panel, seconds);
            while let Some(message) = waiting_midi.next_if(|m| m.at <= seconds) {
                io.send_midi(message.port, &message.bytes);
            }
            bench.step((next - now) as f64);
            main_loop_spins |= !main_loop.run_until(next);
            now = next;
            if now >= block_time {
                break;
            }
        }
        for ((_, trace), (_, amps)) in leds.iter_mut().zip(panel.leds()) {
            let milliseconds = ((now - started_us) / 1000) as usize;
            trace.resize(milliseconds + 1, amps as f32);
        }

        let rest = &input[output.len()..];
        let started = Instant::now();
        let block = processor.process(|block| {
            let samples = rest.as_flattened();
            let available = samples.len().min(block.len());
            block[..available].copy_from_slice(&samples[..available]);
            block[available..].fill(0.0);
        });
        busy += started.elapsed();
        output.extend_from_slice(block.as_chunks::<2>().0);
    }
    output.truncate(count);

    let midi = std::iter::from_fn(|| io.receive_midi()).map(|chunk| MidiMessage {
        at: (chunk.time_us as f64 - started_us as f64) * 1e-6,
        port: chunk.port,
        bytes: chunk.bytes().to_vec(),
    });
    let mut rendered = Rendered {
        format,
        plays_audio: format.running || processor.format().running,
        input,
        output,
        faults: main_loop.faults(),
        main_state: main_loop.state(),
        main_loop_spins,
        pin_mismatches: compare_pins(scenario.board.board(), &io),
        printed: Vec::new(),
        midi: midi.collect(),
        leds,
        displays: panel
            .displays()
            .map(|(name, display)| (name.to_owned(), display.frame()))
            .collect(),
        texts: (panel.texts())
            .map(|(name, lcd)| (name.to_owned(), lcd.lines()))
            .collect(),
        lights: (panel.lights())
            .map(|(name, lights)| (name.to_owned(), lights.colors().collect()))
            .collect(),
        controls: panel
            .controls()
            .enumerate()
            .map(|(index, control)| (control.name.clone(), panel.value(index)))
            .collect(),
        nets: (scenario.board.board().board().nets.iter().enumerate())
            .map(|(index, net)| (net.name.clone(), panel.net_volts(index)))
            .collect(),
        pins: pin_states(scenario.board, &io, &panel),
        card: None,
        load: if scenario.seconds > 0.0 {
            busy.as_secs_f64() / scenario.seconds
        } else {
            0.0
        },
    };
    // Switching off decides what is left of files that are still open.
    main_loop.stop();
    let log = io.log_since(0).into_iter();
    let printed = log.filter(|l| l.source == LogSource::Firmware);
    rendered.printed = printed.map(|l| l.text).collect();
    rendered.card = card.folder().is_dir().then_some(card);
    Ok(Some(rendered))
}
