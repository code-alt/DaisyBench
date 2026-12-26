//! Board description, MCU pin maps, netlist import and electrical rule checks.
//!
//! The usual flow is:
//!
//! 1. Load a [`Board`] from `board.json` ([`Board::from_json`]) or a KiCad
//!    netlist ([`kicad::import_netlist`]).
//! 2. Call [`validate`] to resolve names and run the electrical rule checker.
//! 3. Hand the resulting [`ValidatedBoard`] to the simulator. It can only be
//!    obtained from a board with no ERC errors, so a faulty circuit cannot
//!    reach the simulation by accident.

pub mod circuit;
mod daisy_seed;
pub mod erc;
pub mod kicad;
pub mod mcu;
pub mod parts;
pub mod resolve;
pub mod schema;

pub use daisy_seed::DaisySeed;
pub use erc::{ErcOptions, Report, Rule, Severity, ValidatedBoard, Violation, check, validate};
pub use mcu::{McuPin, McuPinKind, McuProfile, PinMode, ProfileRegistry};
pub use parts::{Component, PartKind};
pub use resolve::{ResolvedBoard, StructureError};
pub use schema::{Board, LoadError, Net, PinConfig, PinRef, Pull, SCHEMA_VERSION};
