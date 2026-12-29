//! Runs Daisy firmware on the desktop.
//!
//! Firmware source code is compiled against a desktop version of libDaisy
//! ([`Toolchain`]), loaded as a DLL, and split into its two halves ([`start`]):
//! the main loop, which gets a thread of its own, and the audio callback, which
//! runs wherever audio is needed. Both see the outside world through [`McuIo`].
//!
//! For live use, a [`HotReloader`] watches the source code and hands each new
//! build to the [`AudioEngine`], which crossfades to it. For tests, use
//! [`ClockMode::Lockstep`] and drive both halves from one thread.

#[cfg(not(all(windows, target_arch = "x86_64")))]
compile_error!("DaisyBench runs firmware on 64-bit Windows only");

mod abi;
mod clock;
mod compile;
mod engine;
mod extras;
mod firmware;
mod io;
mod pins;
mod project;
mod session;
mod symbols;

pub use abi::MAX_BLOCK_SIZE;
pub use clock::ClockMode;
pub use compile::{
    Build, BuildError, Diagnostic, DiagnosticLevel, Toolchain, bundled_compiler, home,
};
pub use engine::{AudioEngine, EngineControl, engine};
pub use extras::Extras;
pub use firmware::{
    AudioFormat, AudioProcessor, Fault, FaultKind, LoadError, MainLoop, MainState, start,
};
pub use io::{
    I2cDevice, LogLine, LogSource, McuIo, MidiChunk, MidiPort, PIN_COUNT, PinUse, PinWatcher,
    SpiDevice, VoltageSource,
};
pub use pins::{PinMismatch, compare_pins};
pub use project::{Project, ProjectConfig, ProjectError, Watcher};
pub use session::{BuildState, HotReloader, Session, Status, Swap, SwapError};
pub use symbols::Place;
