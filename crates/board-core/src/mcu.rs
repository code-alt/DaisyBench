//! MCU descriptions: which pads exist, what they tolerate and what they can do.
//!
//! Everything board-specific lives behind [`McuProfile`], so supporting another
//! module (RP2040, ESP32, ...) means adding a profile, not editing the checker.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// How firmware configures an MCU pin.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum PinMode {
    GpioIn,
    GpioOut,
    GpioOutOpenDrain,
    Adc,
    Dac,
    Pwm,
    I2cScl,
    I2cSda,
    SpiSck,
    SpiMosi,
    SpiMiso,
    SpiCs,
    UartTx,
    UartRx,
}

impl PinMode {
    /// Modes every general-purpose pin supports without a dedicated peripheral.
    pub fn is_plain_gpio(self) -> bool {
        matches!(
            self,
            PinMode::GpioIn | PinMode::GpioOut | PinMode::GpioOutOpenDrain
        )
    }

    /// Whether the internal pull resistor can be enabled in this mode.
    ///
    /// libDaisy configures I2C, SPI and UART pins with `GPIO_NOPULL`, and the
    /// STM32 disconnects the pulls in analog mode, so only GPIO modes qualify.
    pub fn allows_internal_pull(self) -> bool {
        matches!(self, PinMode::GpioIn | PinMode::GpioOutOpenDrain)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            PinMode::GpioIn => "gpio_in",
            PinMode::GpioOut => "gpio_out",
            PinMode::GpioOutOpenDrain => "gpio_out_open_drain",
            PinMode::Adc => "adc",
            PinMode::Dac => "dac",
            PinMode::Pwm => "pwm",
            PinMode::I2cScl => "i2c_scl",
            PinMode::I2cSda => "i2c_sda",
            PinMode::SpiSck => "spi_sck",
            PinMode::SpiMosi => "spi_mosi",
            PinMode::SpiMiso => "spi_miso",
            PinMode::SpiCs => "spi_cs",
            PinMode::UartTx => "uart_tx",
            PinMode::UartRx => "uart_rx",
        }
    }
}

impl fmt::Display for PinMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A peripheral signal that can be routed to a pin, e.g. `I2C1` / `SCL`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AltFunction {
    pub mode: PinMode,
    pub peripheral: String,
    pub signal: String,
}

impl fmt::Display for AltFunction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}_{}", self.peripheral, self.signal)
    }
}

/// Electrical nature of a pad, independent of how firmware configures it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum McuPinKind {
    /// General-purpose I/O.
    Io {
        max_volts: f64,
        /// The pad survives 5 V while used as a digital input.
        five_volt_tolerant: bool,
    },
    /// AC-coupled codec input.
    AudioIn {
        max_abs_volts: f64,
    },
    /// AC-coupled codec output.
    AudioOut {
        peak_volts: f64,
    },
    /// Supply input with its permitted range.
    PowerIn {
        min_volts: f64,
        max_volts: f64,
    },
    /// Regulated supply output.
    PowerOut {
        volts: f64,
    },
    Ground,
}

/// One pad of an MCU module.
#[derive(Debug, Clone, PartialEq)]
pub struct McuPin {
    /// Physical pad number as printed on the module.
    pub pad: String,
    /// Preferred name, used in reports.
    pub name: String,
    pub aliases: Vec<String>,
    pub kind: McuPinKind,
    pub functions: Vec<AltFunction>,
}

impl McuPin {
    pub fn matches(&self, name: &str) -> bool {
        self.pad.eq_ignore_ascii_case(name)
            || self.name.eq_ignore_ascii_case(name)
            || self.aliases.iter().any(|a| a.eq_ignore_ascii_case(name))
    }

    /// Finds the peripheral function that serves `mode`, optionally restricted
    /// to one peripheral instance.
    pub fn function(&self, mode: PinMode, peripheral: Option<&str>) -> Option<&AltFunction> {
        self.functions.iter().find(|f| {
            f.mode == mode && peripheral.is_none_or(|p| f.peripheral.eq_ignore_ascii_case(p))
        })
    }
}

/// Describes an MCU module to the rest of the workbench.
pub trait McuProfile: fmt::Debug + Send + Sync {
    /// Identifier used in `board.json`, e.g. `daisy_seed`.
    fn id(&self) -> &str;
    fn display_name(&self) -> &str;
    fn pins(&self) -> &[McuPin];

    /// Output-high voltage of the I/O bank.
    fn logic_volts(&self) -> f64 {
        3.3
    }

    /// Typical internal pull-up / pull-down resistance.
    fn internal_pull_ohms(&self) -> f64 {
        40_000.0
    }

    /// Pairs of pad names the board designer must connect externally.
    fn required_ties(&self) -> &[(&'static str, &'static str)] {
        &[]
    }

    /// Whether a KiCad library part name or value refers to this module.
    fn matches_kicad_part(&self, part: &str) -> bool {
        normalise(part).contains(&normalise(self.id()))
    }

    /// The number firmware uses for a pad's GPIO, or `None` for power, audio
    /// and other pads that are not GPIOs. Must be below 256.
    ///
    /// The desktop firmware shim for the module uses the same numbers.
    fn gpio_number(&self, pin: usize) -> Option<u16>;

    /// GPIO number of a light on the module itself, which firmware can switch.
    fn user_led(&self) -> Option<u16> {
        None
    }

    /// Zero-based index of a bus peripheral such as `I2C1`.
    ///
    /// The default suits vendors that count from one, like ST.
    fn bus_index(&self, peripheral: &str) -> Option<u8> {
        let name = peripheral.trim_end_matches(|c: char| c.is_ascii_digit());
        peripheral[name.len()..].parse::<u8>().ok()?.checked_sub(1)
    }

    /// Index of the pad called `name`, by pad number, name or alias.
    fn find_pin(&self, name: &str) -> Option<usize> {
        self.pins().iter().position(|p| p.matches(name))
    }
}

fn normalise(s: &str) -> String {
    s.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// The set of MCU profiles a board may refer to.
#[derive(Debug, Clone)]
pub struct ProfileRegistry {
    profiles: BTreeMap<String, Arc<dyn McuProfile>>,
}

impl ProfileRegistry {
    pub fn empty() -> Self {
        Self {
            profiles: BTreeMap::new(),
        }
    }

    /// Adds a profile, replacing any existing one with the same id.
    pub fn register(&mut self, profile: Arc<dyn McuProfile>) {
        self.profiles.insert(profile.id().to_owned(), profile);
    }

    pub fn get(&self, id: &str) -> Option<Arc<dyn McuProfile>> {
        self.profiles.get(id).cloned()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Arc<dyn McuProfile>> {
        self.profiles.values()
    }

    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.profiles.keys().map(String::as_str)
    }
}

impl Default for ProfileRegistry {
    /// All profiles that ship with DaisyBench.
    fn default() -> Self {
        let mut registry = Self::empty();
        registry.register(Arc::new(crate::DaisySeed));
        registry
    }
}
