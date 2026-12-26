//! Keeps the recent audio for the scope, and records it.
//!
//! This has a thread of its own because the window stops drawing while it is
//! moved or minimized, and a recording must not have gaps.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use audio_loopback::Recorder;
use audio_loopback::live::{Audio, Meters, ScopeFrame};

const POLL_INTERVAL: Duration = Duration::from_millis(5);
/// About 1.4 s at 96 kHz.
const HISTORY: usize = 1 << 17;

#[derive(Default)]
struct Recording {
    recorder: Option<Recorder>,
    /// Why it ended, if nobody asked for that.
    problem: Option<String>,
}

struct Shared {
    meters: Arc<Meters>,
    history: Mutex<VecDeque<ScopeFrame>>,
    recording: Mutex<Recording>,
    stop: AtomicBool,
}

pub struct Telemetry {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

impl Telemetry {
    /// # Panics
    ///
    /// Panics if the audio's scope has already been taken.
    pub fn start(audio: &mut Audio) -> Self {
        let mut scope = audio.take_scope().expect("nothing else uses the scope");
        let shared = Arc::new(Shared {
            meters: audio.meters.clone(),
            history: Mutex::default(),
            recording: Mutex::default(),
            stop: AtomicBool::new(false),
        });
        let running = shared.clone();
        let run = move || {
            while !running.stop.load(Relaxed) {
                std::thread::sleep(POLL_INTERVAL);
                let count = scope.slots();
                if let Ok(chunk) = scope.read_chunk(count) {
                    let frames: Vec<ScopeFrame> = chunk.into_iter().collect();
                    running.take(&frames);
                }
            }
        };
        let thread = std::thread::Builder::new()
            .name("telemetry".to_owned())
            .spawn(run)
            .expect("threads can be created");
        Self {
            shared,
            thread: Some(thread),
        }
    }

    /// Sample rate of the frames, or 0 before the first ones.
    pub fn rate(&self) -> f64 {
        self.shared.meters.rate.get().into()
    }

    /// Up to `count` of the latest frames, oldest first.
    pub fn latest(&self, count: usize) -> Vec<ScopeFrame> {
        let history = lock(&self.shared.history);
        let first = history.len().saturating_sub(count);
        history.range(first..).copied().collect()
    }

    pub fn start_recording(&self, path: &Path) -> Result<(), String> {
        let rate = self.rate() as u32;
        if rate == 0 {
            return Err("nothing is playing yet".to_owned());
        }
        let recorder = Recorder::create(path, rate).map_err(|e| e.to_string())?;
        *lock(&self.shared.recording) = Recording {
            recorder: Some(recorder),
            problem: None,
        };
        Ok(())
    }

    /// Returns what has been recorded.
    pub fn stop_recording(&self) -> Option<Result<String, String>> {
        let recorder = lock(&self.shared.recording).recorder.take()?;
        let (seconds, path) = (recorder.seconds(), recorder.path().display().to_string());
        Some(match recorder.finish() {
            Ok(()) => Ok(format!("Recorded {seconds:.1} s to {path}")),
            Err(error) => Err(error.to_string()),
        })
    }

    /// Length of the recording in progress.
    pub fn recorded_seconds(&self) -> Option<f64> {
        let recording = lock(&self.shared.recording);
        recording.recorder.as_ref().map(Recorder::seconds)
    }

    /// Why a recording has ended early, once.
    pub fn take_problem(&self) -> Option<String> {
        lock(&self.shared.recording).problem.take()
    }
}

impl Shared {
    fn take(&self, frames: &[ScopeFrame]) {
        {
            let mut history = lock(&self.history);
            let excess = (history.len() + frames.len()).saturating_sub(HISTORY);
            let excess = excess.min(history.len());
            history.drain(..excess);
            history.extend(&frames[frames.len().saturating_sub(HISTORY)..]);
        }

        let recording = &mut *lock(&self.recording);
        let Some(recorder) = &mut recording.recorder else {
            return;
        };
        let problem = if self.meters.rate.get() as u32 != recorder.rate() {
            Some("The recording ended because the sample rate changed".to_owned())
        } else {
            let output = frames.iter().map(|[_, _, left, right]| [*left, *right]);
            recorder.write(output).err().map(|e| e.to_string())
        };
        if problem.is_some() {
            recording.problem = problem;
            if let Some(Err(error)) = recording.recorder.take().map(Recorder::finish) {
                recording.problem = Some(error.to_string());
            }
        }
    }
}

impl Drop for Telemetry {
    fn drop(&mut self) {
        self.shared.stop.store(true, Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        // Brings the length in the file up to date.
        self.stop_recording();
    }
}
