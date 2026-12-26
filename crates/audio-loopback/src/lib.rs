//! Sends test signals through firmware and looks at what comes out.
//!
//! [`render`] runs firmware and board in lockstep, faster than real time and
//! with the same result every time. [`Suite`] describes tests in `tests.json`,
//! and the `daisybench-test` program runs them.

pub mod analysis;
mod render;
mod signal;
mod suite;
mod wav;

pub use render::{MidiMessage, RenderError, Rendered, Scenario, render};
pub use signal::{Signal, SignalError};
pub use suite::{
    Allowance, Channel, Check, Measure, Outcome, Suite, SuiteError, TestCase, load_board,
};
pub use wav::{WavError, read_wav, write_wav};

pub use sim_devices::Frame as DisplayFrame;

/// One stereo sample, left then right.
pub type Frame = [f32; 2];
