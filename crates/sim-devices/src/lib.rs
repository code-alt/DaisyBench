//! Behaviour of the parts around the microcontroller.
//!
//! A [`Workbench`] turns control positions into pin voltages, one millisecond at
//! a time, and pin outputs into LED brightness. Its [`Panel`] is the lock-free
//! side of it that a user interface holds. [`Automation`] moves controls on a
//! schedule, the same way every time.

mod automation;
mod contacts;
mod lcd;
mod lights;
mod logic;
mod registers;
mod screen;
mod sensors;
mod ssd1306;
mod workbench;

pub use automation::{Automation, Curve, UnknownControl, Waveform};
pub use lcd::Lcd;
pub use lights::Lights;
pub use registers::{RegisterFile, SpiRecorder};
pub use screen::{Frame, Screen};
pub use workbench::{Control, ControlKind, Panel, Workbench};
