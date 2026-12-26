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

use std::collections::BTreeMap;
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

struct Parts {
    bench: Workbench,
    automation: Option<(Automation, Instant)>,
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
        }));
        let midi = MidiRouter::new(io.clone());
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (parts, midi, stop) = (parts.clone(), midi.clone(), stop.clone());
            std::thread::Builder::new()
                .name("parts".to_owned())
                .spawn(move || run_parts(&parts, &midi, &stop))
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
    /// name keep their position. Automation ends.
    pub fn set_board(&self, board: &ValidatedBoard) -> Panel {
        let mut parts = lock(&self.parts);
        let old = parts.bench.panel().clone();
        self.io.detach_all();
        parts.automation = None;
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
}

impl Drop for Live {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run_parts(parts: &Mutex<Parts>, midi: &MidiRouter, stop: &AtomicBool) {
    let mut last = Instant::now();
    while !stop.load(Relaxed) {
        std::thread::sleep(STEP);
        let now = Instant::now();
        {
            let Parts { bench, automation } = &mut *lock(parts);
            if let Some((automation, started)) = automation {
                automation.apply(bench.panel(), started.elapsed().as_secs_f64());
            }
            let step = (now - last).min(LONGEST_STEP);
            bench.step(step.as_secs_f64() * 1e6);
        }
        last = now;
        midi.forward();
    }
}
