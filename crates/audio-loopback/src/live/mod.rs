//! Runs firmware and board in real time, with sound and MIDI.
//!
//! Four threads work together. The audio thread of the output device runs the
//! firmware's callback. The parts thread moves knobs, buttons and LEDs once per
//! millisecond and carries MIDI. A third thread opens devices, and reopens them
//! when they fail; the last one rebuilds the firmware. They share data with the
//! audio thread through atomics and lock-free queues only.

mod audio;
mod feed;
mod midi;
mod player;
mod resample;

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use board_core::ValidatedBoard;
use mcu_runtime::{HotReloader, McuIo, Project, Session, Toolchain};
use sim_devices::{Automation, Curve, Panel, UnknownControl, Workbench};

pub use audio::{
    Audio, AudioSettings, AudioStatus, DeviceInfo, Devices, Input, InputChannels, Output,
    audio_devices,
};
pub use feed::{Clip, DeviceFeed, DeviceInput, Feed, device_feed};
pub use midi::{MidiError, MidiEvent, MidiPorts, MidiRouter, MidiSettings, midi_ports};
pub use player::{Levels, Meters, Player, PlayerControl, ScopeFrame, SharedF32, player};

const STEP: Duration = Duration::from_millis(1);
/// Longest time to simulate in one step, after the computer was busy or asleep.
const LONGEST_STEP: Duration = Duration::from_millis(20);

/// Signals that can be recorded at the same time.
pub const PROBES: usize = 4;
/// Samples kept, at about one per millisecond.
const PROBE_HISTORY: usize = 20_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Probe {
    /// A net, by its index in the board.
    Net(usize),
    /// A pin by its GPIO number, for one that is on no net.
    Gpio(u16),
}

/// Voltages at one moment. PWM counts with its average.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProbeSample {
    /// Since the workbench started.
    pub seconds: f64,
    /// NaN where there is nothing to measure.
    pub volts: [f32; PROBES],
}

struct Parts {
    bench: Workbench,
    automation: Option<(Automation, Instant)>,
    probes: [Option<Probe>; PROBES],
    samples: VecDeque<ProbeSample>,
}

impl Parts {
    fn sample(&mut self, seconds: f64, io: &McuIo) {
        if self.probes == [None; PROBES] {
            return;
        }
        let volts = self.probes.map(|probe| {
            let volts = match probe {
                Some(Probe::Net(net)) => self.bench.panel().net_volts(net),
                Some(Probe::Gpio(pin)) => io.pin_volts(pin),
                None => None,
            };
            volts.map_or(f32::NAN, |v| v as f32)
        });
        if self.samples.len() == PROBE_HISTORY {
            self.samples.pop_front();
        }
        self.samples.push_back(ProbeSample { seconds, volts });
    }
}

/// A board with running firmware.
pub struct Live {
    // Dropped in this order: sound off first, then the firmware.
    pub audio: Audio,
    pub firmware: HotReloader,
    pub midi: Arc<MidiRouter>,
    io: Arc<McuIo>,
    parts: Arc<Mutex<Parts>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

fn lock(parts: &Mutex<Parts>) -> MutexGuard<'_, Parts> {
    parts.lock().unwrap_or_else(|e| e.into_inner())
}

impl Live {
    /// Starts everything. The firmware is heard as soon as it has been built.
    pub fn start(
        project: Project,
        toolchain: Toolchain,
        board: &ValidatedBoard,
        audio: AudioSettings,
    ) -> Self {
        let io = McuIo::new(board.board().profile().logic_volts());
        let parts = Arc::new(Mutex::new(Parts {
            bench: Workbench::new(board, io.clone()),
            automation: None,
            probes: [None; PROBES],
            samples: VecDeque::new(),
        }));
        let midi = MidiRouter::new(io.clone());
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (parts, midi, stop) = (parts.clone(), midi.clone(), stop.clone());
            let io = io.clone();
            std::thread::Builder::new()
                .name("parts".to_owned())
                .spawn(move || run_parts(&parts, &midi, &io, &stop))
                .expect("threads can be created")
        };
        let (session, engine) = Session::new(io.clone(), toolchain, project);
        Self {
            audio: Audio::spawn(engine, audio),
            firmware: HotReloader::spawn(session),
            midi,
            io,
            parts,
            stop,
            thread: Some(thread),
        }
    }

    /// The firmware's surroundings, for inspection.
    pub fn io(&self) -> &Arc<McuIo> {
        &self.io
    }

    /// Controls and indicators of the current board.
    pub fn panel(&self) -> Panel {
        lock(&self.parts).bench.panel().clone()
    }

    /// Replaces the board while the firmware goes on. Controls with the same
    /// name keep their position. Automation and probes end.
    pub fn set_board(&self, board: &ValidatedBoard) -> Panel {
        let mut parts = lock(&self.parts);
        let old = parts.bench.panel().clone();
        self.io.detach_all();
        parts.automation = None;
        parts.probes = [None; PROBES];
        parts.samples.clear();
        parts.bench = Workbench::new(board, self.io.clone());
        let panel = parts.bench.panel().clone();
        for (index, control) in old.controls().enumerate() {
            if let Ok(new) = panel.find(&control.name) {
                panel.set(new, old.value(index));
            }
        }
        panel
    }

    /// Moves controls along curves from now on. No curves, no automation.
    pub fn automate(&self, curves: &BTreeMap<String, Curve>) -> Result<(), UnknownControl> {
        let mut parts = lock(&self.parts);
        let automation = Automation::new(curves, parts.bench.panel())?;
        parts.automation = (!automation.is_empty()).then(|| (automation, Instant::now()));
        Ok(())
    }

    /// Chooses what to record from now on.
    pub fn set_probes(&self, probes: [Option<Probe>; PROBES]) {
        let mut parts = lock(&self.parts);
        if parts.probes != probes {
            parts.probes = probes;
            parts.samples.clear();
        }
    }

    /// The last `seconds` of what the probes recorded, at most 20 s.
    pub fn probe_samples(&self, seconds: f64) -> Vec<ProbeSample> {
        let parts = lock(&self.parts);
        let end = parts.samples.back().map_or(0.0, |s| s.seconds);
        let first = parts.samples.partition_point(|s| s.seconds < end - seconds);
        parts.samples.range(first..).copied().collect()
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run_parts(parts: &Mutex<Parts>, midi: &MidiRouter, io: &McuIo, stop: &AtomicBool) {
    let start = Instant::now();
    let mut last = start;
    while !stop.load(Relaxed) {
        std::thread::sleep(STEP);
        let now = Instant::now();
        {
            let mut parts = lock(parts);
            if let Some((automation, started)) = &parts.automation {
                automation.apply(parts.bench.panel(), started.elapsed().as_secs_f64());
            }
            let step = (now - last).min(LONGEST_STEP);
            parts.bench.step(step.as_secs_f64() * 1e6);
            parts.sample((now - start).as_secs_f64(), io);
        }
        last = now;
        midi.forward();
    }
}
