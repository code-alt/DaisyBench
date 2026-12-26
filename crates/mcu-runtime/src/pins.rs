//! Compares what a board says about its pins with what the firmware does.

use std::fmt;

use board_core::{PinConfig, PinMode, Pull, ResolvedBoard};

use crate::io::{McuIo, PinUse};

/// A pin that the board and the firmware disagree about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinMismatch {
    /// Name of the pin, e.g. `D7`.
    pub pin: String,
    /// What the board expects, or `None` if it does not mention the pin.
    pub board: Option<(PinMode, Pull)>,
    /// What the firmware has set up, or `None` if it does not use the pin.
    pub firmware: Option<(PinMode, Pull)>,
}

impl fmt::Display for PinMismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let describe = |side: Option<(PinMode, Pull)>| match side {
            None => "unused".to_owned(),
            Some((mode, Pull::None)) => mode.to_string(),
            Some((mode, Pull::Up)) => format!("{mode} with pull-up"),
            Some((mode, Pull::Down)) => format!("{mode} with pull-down"),
        };
        write!(
            f,
            "{}: {} on the board but {} in the firmware",
            self.pin,
            describe(self.board),
            describe(self.firmware)
        )
    }
}

/// Lists disagreements. Call this once the firmware has set up its pins.
///
/// A pin that only the board uses counts, too: the firmware ignores a control.
pub fn compare_pins(board: &ResolvedBoard, io: &McuIo) -> Vec<PinMismatch> {
    let normal = |mode: PinMode, pull: Pull| {
        let pull = if mode.allows_internal_pull() {
            pull
        } else {
            Pull::None
        };
        (mode, pull)
    };
    let mut mismatches = Vec::new();
    for (index, pin, config) in board.mcu_pins() {
        let Some(number) = board.profile().gpio_number(index) else {
            continue;
        };
        let expected = config.map(|c: &PinConfig| normal(c.mode, c.pull));
        let actual = match io.pin_use(number) {
            (PinUse::Unused, _) => None,
            (PinUse::Mode(mode), pull) => Some(normal(mode, pull)),
        };
        if expected != actual {
            mismatches.push(PinMismatch {
                pin: pin.name.clone(),
                board: expected,
                firmware: actual,
            });
        }
    }
    mismatches
}
