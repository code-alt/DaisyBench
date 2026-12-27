//! Builds firmware for a real Daisy Seed and sends it there over USB, without any other
//! software.

mod dfu;
pub mod driver;
mod job;
mod kit;
mod link;
mod program;
#[doc(hidden)]
pub mod simulated;
mod usb;

pub use dfu::{Dfu, MemoryMap, Pipe, Progress, Report, Request, Sectors};
pub use job::{BOOTLOADED, Done, Job, Need, Step, Watch, run};
pub use kit::Kit;
pub use link::{DaisyLink, DriverState, Lines, Status};
pub use program::{FLASH, Failure, Program, Region, build, build_blink};
pub use usb::{Board, Hardware, Usb};
