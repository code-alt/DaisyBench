//! The firmware's sense of time.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Longest uninterrupted sleep, which bounds how long a stop request can take.
const SLICE: Duration = Duration::from_millis(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClockMode {
    /// Follows the computer's clock.
    Realtime,
    /// Moves only when told to, and the main loop runs in between. Every run
    /// with the same inputs is identical.
    Lockstep,
}

#[derive(Debug)]
pub(crate) struct Clock {
    mode: ClockMode,
    started: Instant,
    /// Lockstep time in microseconds.
    now: AtomicU64,
    stopping: AtomicBool,
    main_loop: Mutex<MainLoopState>,
    changed: Condvar,
}

#[derive(Debug, Default)]
struct MainLoopState {
    /// Set while the main loop waits for this time.
    waiting_until: Option<u64>,
    finished: bool,
}

impl Clock {
    pub fn new(mode: ClockMode) -> Self {
        Self {
            mode,
            started: Instant::now(),
            now: AtomicU64::new(0),
            stopping: AtomicBool::new(false),
            main_loop: Mutex::default(),
            changed: Condvar::new(),
        }
    }

    pub fn mode(&self) -> ClockMode {
        self.mode
    }

    /// Never locks or waits.
    pub fn now(&self) -> u64 {
        match self.mode {
            ClockMode::Realtime => self.started.elapsed().as_micros() as u64,
            ClockMode::Lockstep => self.now.load(SeqCst),
        }
    }

    /// Asks the main loop to leave at its next wait.
    pub fn stop(&self) {
        // Taking the lock keeps the wake-up from slipping in between the main
        // loop's check and its wait.
        let _state = self.state();
        self.stopping.store(true, SeqCst);
        self.changed.notify_all();
    }

    /// Called by the main loop. Returns false once it should shut down.
    pub fn wait_until(&self, time: u64) -> bool {
        match self.mode {
            ClockMode::Realtime => {
                while !self.stopping.load(SeqCst) {
                    let Some(rest) = time.checked_sub(self.now()).filter(|&r| r > 0) else {
                        return true;
                    };
                    std::thread::sleep(Duration::from_micros(rest).min(SLICE));
                }
            }
            ClockMode::Lockstep => {
                let mut state = self.state();
                state.waiting_until = Some(time);
                self.changed.notify_all();
                while !self.stopping.load(SeqCst) {
                    if self.now() >= time {
                        state.waiting_until = None;
                        return true;
                    }
                    state = self.wait(state, SLICE * 100);
                }
                state.waiting_until = None;
            }
        }
        false
    }

    /// Called when the main loop has ended, for whatever reason.
    pub fn finish(&self) {
        self.state().finished = true;
        self.changed.notify_all();
    }

    /// Moves lockstep time forward and lets the main loop catch up.
    pub fn advance_to(&self, time: u64) {
        let _state = self.state();
        self.now.fetch_max(time, SeqCst);
        self.changed.notify_all();
    }

    /// The time the main loop is waiting for, if it is.
    pub fn next_wake(&self) -> Option<u64> {
        self.state().waiting_until
    }

    /// Waits until the main loop has nothing left to do at the current time.
    /// Returns false if that takes longer than `timeout`.
    pub fn wait_idle(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut state = self.state();
        loop {
            let idle = state.waiting_until.is_some_and(|t| t > self.now());
            if idle || state.finished {
                return true;
            }
            let Some(rest) = deadline.checked_duration_since(Instant::now()) else {
                return false;
            };
            state = self.wait(state, rest);
        }
    }

    fn state(&self) -> MutexGuard<'_, MainLoopState> {
        self.main_loop.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn wait<'a>(
        &self,
        state: MutexGuard<'a, MainLoopState>,
        timeout: Duration,
    ) -> MutexGuard<'a, MainLoopState> {
        let result = self.changed.wait_timeout(state, timeout);
        result.unwrap_or_else(|e| e.into_inner()).0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lockstep_runs_the_main_loop_between_steps() {
        let clock = Clock::new(ClockMode::Lockstep);
        let wakes = Mutex::new(Vec::new());
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let mut next = 0;
                while clock.wait_until(next) {
                    wakes.lock().unwrap().push(clock.now());
                    next += 300;
                }
                clock.finish();
            });
            for time in [100, 200, 300, 1000] {
                clock.advance_to(time);
                assert!(clock.wait_idle(Duration::from_secs(5)));
            }
            clock.stop();
            assert!(clock.wait_idle(Duration::from_secs(5)));
        });
        // It wakes once for each missed deadline, always at the current time.
        assert_eq!(*wakes.lock().unwrap(), [100, 300, 1000, 1000]);
    }

    #[test]
    fn stopping_interrupts_a_long_wait() {
        for mode in [ClockMode::Realtime, ClockMode::Lockstep] {
            let clock = Clock::new(mode);
            std::thread::scope(|scope| {
                let waiter = scope.spawn(|| clock.wait_until(60_000_000));
                std::thread::sleep(Duration::from_millis(20));
                let asked = Instant::now();
                clock.stop();
                assert!(!waiter.join().unwrap());
                assert!(asked.elapsed() < Duration::from_secs(1));
            });
        }
    }

    #[test]
    fn an_unresponsive_main_loop_is_noticed() {
        let clock = Clock::new(ClockMode::Lockstep);
        assert!(!clock.wait_idle(Duration::from_millis(20)));
        clock.finish();
        assert!(clock.wait_idle(Duration::from_millis(20)));
    }
}
