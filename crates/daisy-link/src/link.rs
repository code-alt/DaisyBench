//! Does everything with the Daisy on a thread of its own, for the window.

use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crate::job::{Done, Job, Step, run};
use crate::program::Failure;
use crate::usb::{Board, Hardware};

/// How often to look whether something was connected.
const INTERVAL: Duration = Duration::from_millis(700);

/// What the window shows.
#[derive(Debug, Clone, Default)]
pub struct Status {
    pub board: Board,
    /// The job that is being done, and how far it is.
    pub job: Option<(Job, Step)>,
    /// How the last job ended.
    pub last: Option<(Job, Result<Done, Failure>)>,
    /// Goes up with every job that ends.
    pub finished: u64,
    pub driver: DriverState,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum DriverState {
    #[default]
    Idle,
    /// Windows is asking the user, or installs it.
    Installing,
    Failed(String),
}

#[derive(Default)]
struct Shared {
    status: Mutex<Status>,
    /// Lines that the Daisy printed.
    printed: Mutex<Vec<String>>,
    cancel: AtomicBool,
    listen: AtomicBool,
}

impl Shared {
    fn status(&self) -> MutexGuard<'_, Status> {
        self.status.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn printed(&self) -> MutexGuard<'_, Vec<String>> {
        self.printed.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A connection to the Daisy, which may come and go.
pub struct DaisyLink {
    shared: Arc<Shared>,
    hardware: Arc<dyn Hardware>,
    jobs: Sender<Job>,
}

impl DaisyLink {
    pub fn new(hardware: Arc<dyn Hardware>) -> Self {
        let shared = Arc::new(Shared::default());
        let (jobs, receiver) = channel();
        let worker = Worker {
            shared: shared.clone(),
            hardware: hardware.clone(),
            port: None,
        };
        std::thread::Builder::new()
            .name("daisy".to_owned())
            .spawn(move || worker.run(&receiver))
            .expect("threads can be started");
        Self {
            shared,
            hardware,
            jobs,
        }
    }

    pub fn status(&self) -> Status {
        self.shared.status().clone()
    }

    /// Starts a job, unless there is one.
    pub fn start(&self, job: Job) {
        let mut status = self.shared.status();
        if status.job.is_none() {
            self.shared.cancel.store(false, Relaxed);
            status.last = None;
            status.job = Some((job.clone(), Step::Building));
            let _ = self.jobs.send(job);
        }
    }

    pub fn cancel(&self) {
        self.shared.cancel.store(true, Relaxed);
    }

    /// Whether to read what programs on the Daisy print. Other programs cannot do so
    /// at the same time.
    pub fn listen(&self, listen: bool) {
        self.shared.listen.store(listen, Relaxed);
    }

    /// Lines that were printed since the last call.
    pub fn take_printed(&self) -> Vec<String> {
        std::mem::take(&mut self.shared.printed())
    }

    /// Asks for permission to install the driver. Works while a job waits for it.
    pub fn install_driver(&self) {
        let mut status = self.shared.status();
        if status.driver == DriverState::Installing {
            return;
        }
        status.driver = DriverState::Installing;
        let (shared, hardware) = (self.shared.clone(), self.hardware.clone());
        std::thread::spawn(move || {
            let result = hardware.install_driver();
            shared.status().driver = match result {
                Ok(()) => DriverState::Idle,
                Err(error) => DriverState::Failed(error),
            };
        });
    }
}

struct Worker {
    shared: Arc<Shared>,
    hardware: Arc<dyn Hardware>,
    port: Option<Listener>,
}

impl Worker {
    fn run(mut self, jobs: &Receiver<Job>) {
        loop {
            match jobs.recv_timeout(INTERVAL) {
                Ok(job) => {
                    // The port would be in the way when the Daisy goes.
                    self.port = None;
                    self.work(&job);
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            let board = self.hardware.look();
            self.listen(&board);
            self.shared.status().board = board;
        }
    }

    fn work(&self, job: &Job) {
        let shared = &self.shared;
        let result = run(job, &*self.hardware, &mut |step| {
            if let Some((_, now)) = &mut shared.status().job {
                *now = step;
            }
            !shared.cancel.load(Relaxed)
        });
        let mut status = shared.status();
        status.job = None;
        status.last = Some((job.clone(), result));
        status.finished += 1;
    }

    fn listen(&mut self, board: &Board) {
        let wanted = match board {
            Board::Printing { port } if self.shared.listen.load(Relaxed) => Some(port),
            _ => None,
        };
        let current = self.port.as_ref().filter(|p| !p.is_over());
        if current.map(|p| &p.name) != wanted {
            self.port = wanted.and_then(|port| {
                let source = self.hardware.listen(port).ok()?;
                Some(Listener::start(port, source, self.shared.clone()))
            });
        }
    }
}

/// Reads from a serial port until it is dropped, or the port is gone.
struct Listener {
    name: String,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Listener {
    fn start(name: &str, mut source: Box<dyn Read + Send>, shared: Arc<Shared>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let thread = std::thread::spawn(move || {
            let mut lines = Lines::default();
            let mut buffer = [0; 1024];
            while !stopped.load(Relaxed) {
                match source.read(&mut buffer) {
                    Ok(0) => return,
                    Ok(length) => {
                        let lines = lines.add(&buffer[..length]);
                        let mut printed = shared.printed();
                        printed.extend(lines);
                        // Nobody may be there to take them.
                        let excess = printed.len().saturating_sub(1000);
                        printed.drain(..excess);
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::TimedOut => {}
                    Err(_) => return,
                }
            }
        });
        Self {
            name: name.to_owned(),
            stop,
            thread: Some(thread),
        }
    }

    fn is_over(&self) -> bool {
        self.thread.as_ref().is_none_or(|t| t.is_finished())
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Puts lines together that arrive in pieces.
#[derive(Default)]
pub struct Lines(Vec<u8>);

impl Lines {
    pub fn add(&mut self, data: &[u8]) -> Vec<String> {
        const LONGEST: usize = 500;
        let mut lines = Vec::new();
        for byte in data {
            if *byte != b'\n' {
                self.0.push(*byte);
            }
            if *byte == b'\n' || self.0.len() >= LONGEST {
                let line = String::from_utf8_lossy(&self.0);
                lines.push(line.trim_end().to_owned());
                self.0.clear();
            }
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::simulated::SimulatedDaisy;
    use std::time::Instant;

    fn wait(link: &DaisyLink, mut condition: impl FnMut(&Status) -> bool) -> Status {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let status = link.status();
            if condition(&status) {
                return status;
            }
            assert!(Instant::now() < deadline, "{status:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn the_driver_can_be_installed_while_a_job_waits() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("copy.bin");
        let daisy = SimulatedDaisy::new();
        daisy.fill(|i| i as u8);
        daisy.set_board(Board::NeedsDriver);
        daisy.refuse_driver(true);
        let link = DaisyLink::new(Arc::new(daisy.clone()));
        wait(&link, |s| s.board == Board::NeedsDriver);
        link.start(Job::Save(file.clone()));
        wait(&link, |s| {
            matches!(s.job, Some((_, Step::Waiting(crate::Need::Driver))))
        });
        link.install_driver();
        wait(&link, |s| matches!(s.driver, DriverState::Failed(_)));
        daisy.refuse_driver(false);
        link.install_driver();
        let status = wait(&link, |s| s.job.is_none());
        assert_eq!(status.finished, 1);
        assert!(status.last.unwrap().1.is_ok());
        assert_eq!(std::fs::read(file).unwrap(), daisy.memory());
    }

    #[test]
    fn a_job_can_be_cancelled() {
        let daisy = SimulatedDaisy::new();
        daisy.set_board(Board::Absent);
        let link = DaisyLink::new(Arc::new(daisy));
        link.start(Job::Save("nowhere.bin".into()));
        // A second one does not get in line.
        link.start(Job::Save("elsewhere.bin".into()));
        link.cancel();
        let status = wait(&link, |s| s.job.is_none());
        assert!(status.last.unwrap().1.unwrap_err().is_cancelled());
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(link.status().finished, 1);
    }

    #[test]
    fn printed_text_arrives_in_lines() {
        let daisy = SimulatedDaisy::new();
        let port = "COM7".to_owned();
        daisy.set_board(Board::Printing { port });
        daisy.print("Hel");
        daisy.print("lo\r\nWor");
        daisy.print("ld\r\nand");
        let link = DaisyLink::new(Arc::new(daisy.clone()));
        wait(&link, |s| matches!(s.board, Board::Printing { .. }));
        assert!(link.take_printed().is_empty());
        link.listen(true);
        let mut lines = Vec::new();
        wait(&link, |_| {
            lines.extend(link.take_printed());
            lines.len() >= 2
        });
        assert_eq!(lines, ["Hello", "World"]);
    }

    #[test]
    fn endless_lines_are_cut() {
        let mut lines = Lines::default();
        assert_eq!(lines.add(&[b'x'; 1200]).len(), 2);
        assert_eq!(lines.add(b"\n"), ["x".repeat(200)]);
    }
}
