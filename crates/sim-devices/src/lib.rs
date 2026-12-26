//! Behaviour of the parts around the microcontroller.
//!
//! A [`Workbench`] turns control positions into pin voltages, one millisecond at
//! a time, and pin outputs into LED brightness. Its [`Panel`] is the lock-free
//! side of it that a user interface holds. [`Automation`] moves controls on a
//! schedule, the same way every time.

mod automation;
mod contacts;
mod registers;
mod ssd1306;
mod workbench;

pub use automation::{Automation, Curve, UnknownControl, Waveform};
pub use registers::{RegisterFile, SpiRecorder};
pub use ssd1306::{Frame, Ssd1306};
pub use workbench::{Control, ControlKind, Panel, Workbench};
