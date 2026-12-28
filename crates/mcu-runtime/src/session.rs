//! Keeps one firmware project running: builds it, swaps it in, and does so again
//! whenever its source code changes.

use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::clock::ClockMode;
use crate::compile::{BuildError, Diagnostic, Toolchain};
use crate::engine::{AudioEngine, EngineControl, engine};
use crate::firmware::{self, AudioFormat, Fault, LoadError, MainLoop, MainState};
use crate::io::{LogSource, McuIo};
use crate::project::{Project, Watcher};

/// How long new firmware may take to call `StartAudio` before it is swapped in
/// regardless. Until then the old one keeps sounding.
const START_PATIENCE: Duration = Duration::from_secs(3);
const POLL_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Debug, thiserror::Error)]
pub enum SwapError {
    #[error(transparent)]
    Build(#[from] BuildError),
    #[error(transparent)]
    Load(#[from] LoadError),
    #[error("the firmware crashed while starting: {}", .0.cause())]
    Crashed(Box<Fault>),
    #[error("the audio engine is not running")]
    NoEngine,
}

/// The firmware project, its running instance and the way to the audio thread.
pub struct Session {
    io: Arc<McuIo>,
    toolchain: Toolchain,
    project: Project,
    control: EngineControl,
    main_loop: Option<MainLoop>,
}

/// What a successful swap did.
#[derive(Debug)]
pub struct Swap {
    pub warnings: Vec<Diagnostic>,
    pub build_time: Duration,
    pub format: AudioFormat,
}

impl Session {
    /// The engine starts out silent and goes to the audio thread.
    pub fn new(io: Arc<McuIo>, toolchain: Toolchain, project: Project) -> (Self, AudioEngine) {
        io.insert_card(project.card_folder());
        let (control, engine) = engine();
        let session = Self {
            io,
            toolchain,
            project,
            control,
            main_loop: None,
        };
        (session, engine)
    }

    pub fn project(&self) -> &Project {
        &self.project
    }

    /// Builds the current source code and replaces the running firmware.
    ///
    /// If it does not compile, the running firmware is left alone. Settings are
    /// not carried over: like a reflashed board, new firmware starts afresh.
    pub fn rebuild(&mut self) -> Result<Swap, SwapError> {
        let build = self.toolchain.build(&self.project)?;

        // Two main loops would fight over the same pins. The old audio callback
        // keeps running until the new one is ready.
        self.main_loop = None;
        let (main_loop, processor) = firmware::start(build.dll(), &self.io, ClockMode::Realtime)?;
        let started = Instant::now();
        while !main_loop.audio_format().running && started.elapsed() < START_PATIENCE {
            match main_loop.state() {
                MainState::Running => std::thread::sleep(Duration::from_millis(1)),
                MainState::Crashed => match main_loop.crash() {
                    Some(crash) => return Err(SwapError::Crashed(Box::new(crash))),
                    None => break,
                },
                _ => break,
            }
        }
        let format = main_loop.audio_format();
        self.main_loop = Some(main_loop);
        self.control
            .play(processor)
            .map_err(|_| SwapError::NoEngine)?;
        Ok(Swap {
            warnings: build.warnings.clone(),
            build_time: build.duration,
            format,
        })
    }

    /// Frees what the audio thread is done with. Call now and then.
    pub fn poll(&mut self) {
        self.control.collect();
    }

    pub fn main_state(&self) -> Option<MainState> {
        self.main_loop.as_ref().map(MainLoop::state)
    }

    pub fn faults(&self) -> Vec<Fault> {
        self.main_loop
            .as_ref()
            .map_or_else(Vec::new, MainLoop::faults)
    }

    pub fn audio_format(&self) -> Option<AudioFormat> {
        self.main_loop.as_ref().map(MainLoop::audio_format)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BuildState {
    #[default]
    Waiting,
    Building,
    /// The latest source code is running.
    Current,
    /// The latest source code does not compile or start; see `error`.
    Failed,
}

/// A snapshot for display.
#[derive(Debug, Clone, Default)]
pub struct Status {
    pub build: BuildState,
    /// Successful swaps so far.
    pub swaps: u32,
    pub build_time: Option<Duration>,
    pub error: Option<String>,
    /// From the last build, successful or not.
    pub diagnostics: Vec<Diagnostic>,
    pub main_state: Option<MainState>,
    pub format: Option<AudioFormat>,
    pub faults: Vec<Fault>,
}

enum Request {
    Rebuild,
    Watch(bool),
    Quit,
}

/// Runs a [`Session`] on a thread of its own.
pub struct HotReloader {
    requests: Sender<Request>,
    status: Arc<Mutex<Status>>,
    thread: Option<JoinHandle<()>>,
}

impl HotReloader {
    /// Starts with a build, then watches the source code for changes.
    pub fn spawn(session: Session) -> Self {
        let (requests, inbox) = channel();
        let status = Arc::new(Mutex::new(Status::default()));
        let shared = status.clone();
        let thread = std::thread::Builder::new()
            .name("firmware builds".to_owned())
            .spawn(move || run(session, &inbox, &shared))
            .expect("threads can be created");
        let _ = requests.send(Request::Rebuild);
        Self {
            requests,
            status,
            thread: Some(thread),
        }
    }

    pub fn rebuild(&self) {
        let _ = self.requests.send(Request::Rebuild);
    }

    /// Turns automatic rebuilding on or off. It starts out on.
    pub fn set_watching(&self, watch: bool) {
        let _ = self.requests.send(Request::Watch(watch));
    }

    pub fn status(&self) -> Status {
        self.status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

impl Drop for HotReloader {
    fn drop(&mut self) {
        let _ = self.requests.send(Request::Quit);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run(mut session: Session, inbox: &Receiver<Request>, status: &Mutex<Status>) {
    let update = |change: &dyn Fn(&mut Status)| {
        change(&mut status.lock().unwrap_or_else(|e| e.into_inner()));
    };
    let mut watcher = Watcher::new(&session.project);
    let mut watching = true;
    loop {
        let mut rebuild = false;
        match inbox.recv_timeout(POLL_INTERVAL) {
            Ok(Request::Rebuild) => rebuild = true,
            Ok(Request::Watch(watch)) => watching = watch,
            Err(RecvTimeoutError::Timeout) => {}
            Ok(Request::Quit) | Err(RecvTimeoutError::Disconnected) => return,
        }
        // Keep looking while not watching, so that turning it on does not
        // bring up old changes.
        rebuild |= watcher.changed(&session.project) && watching;

        if rebuild {
            update(&|s| s.build = BuildState::Building);
            let result = session.rebuild();
            let io = session.io.clone();
            match result {
                Ok(swap) => {
                    let seconds = swap.build_time.as_secs_f64();
                    io.log(
                        LogSource::Info,
                        format!("Built and loaded in {seconds:.1} s"),
                    );
                    for warning in &swap.warnings {
                        io.log(LogSource::Info, warning.to_string());
                    }
                    update(&|s| {
                        s.build = BuildState::Current;
                        s.swaps += 1;
                        s.build_time = Some(swap.build_time);
                        s.error = None;
                        s.diagnostics = swap.warnings.clone();
                    });
                }
                Err(error) => {
                    io.log(LogSource::Error, error.to_string());
                    let diagnostics = match &error {
                        SwapError::Build(e) => e.diagnostics().to_vec(),
                        SwapError::Crashed(crash) => crash.diagnostic().into_iter().collect(),
                        _ => Vec::new(),
                    };
                    update(&|s| {
                        s.build = BuildState::Failed;
                        s.error = Some(error.to_string());
                        s.diagnostics = diagnostics.clone();
                    });
                }
            }
        }

        session.poll();
        let (main_state, format) = (session.main_state(), session.audio_format());
        let faults = session.faults();
        update(&|s| {
            s.main_state = main_state;
            s.format = format;
            s.faults = faults.clone();
        });
    }
}
