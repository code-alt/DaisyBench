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
    /// What the firmware has set up.
    pub firmware: (PinUse, Pull),
}

impl fmt::Display for PinMismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let describe = |mode: PinMode, pull| match pull {
            Pull::None => mode.to_string(),
            Pull::Up => format!("{mode} with pull-up"),
            Pull::Down => format!("{mode} with pull-down"),
        };
        let board = match self.board {
            None => "unused".to_owned(),
            Some((mode, pull)) => describe(mode, pull),
        };
        let firmware = match self.firmware {
            (PinUse::Unused, _) => "unused".to_owned(),
            (PinUse::Mode(mode), pull) => describe(mode, pull),
            (PinUse::SdCard, _) => "for the SD card".to_owned(),
        };
        let pin = &self.pin;
        write!(
            f,
            "{pin}: {board} on the board but {firmware} in the firmware"
        )
    }
}

/// Lists disagreements. Call this once the firmware has set up its pins.
///
/// A pin that only the board uses counts, too: the firmware ignores a control. The
/// pins of the SD card need no mention on the board, but nothing else may use them.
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
            (PinUse::Mode(mode), pull) => {
                let (mode, pull) = normal(mode, pull);
                (PinUse::Mode(mode), pull)
            }
            (other, _) => (other, Pull::None),
        };
        let agree = match (expected, actual) {
            (None, (PinUse::Unused | PinUse::SdCard, _)) => true,
            (Some((mode, pull)), actual) => actual == (PinUse::Mode(mode), pull),
            _ => false,
        };
        if !agree {
            mismatches.push(PinMismatch {
                pin: pin.name.clone(),
                board: expected,
                firmware: actual,
            });
        }
    }
    mismatches
}
