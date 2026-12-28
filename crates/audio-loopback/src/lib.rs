//! Sends sound through firmware: test signals, or live audio.
//!
//! [`render`] runs firmware and board in lockstep, faster than real time and
//! with the same result every time. [`Suite`] describes tests in `tests.json`,
//! and the `daisybench-test` program runs them.
//!
//! [`live::Live`] runs them in real time with audio and MIDI devices.

pub mod analysis;
mod card;
pub mod live;
mod new_project;
mod picture;
mod render;
mod signal;
mod suite;
mod wav;

pub use card::{CardCopy, CardFile};
pub use new_project::{Carrier, NewProject, Starter, name_problem, update_home};
pub use picture::{save_display, save_png};
pub use render::{MidiMessage, PinState, RenderError, Rendered, Scenario, render};
pub use signal::{Signal, SignalError};
pub use suite::{
    Allowance, Channel, Check, Measure, MidiInput, NO_AUDIO, Outcome, Suite, SuiteError, TestCase,
    load_board,
};
pub use wav::{Recorder, WavError, read_wav, write_wav};

pub use sim_devices::Frame as DisplayFrame;

/// One stereo sample, left then right.
pub type Frame = [f32; 2];
