//! The `board.json` document.

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;
use std::str::FromStr;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::mcu::PinMode;
use crate::parts::Component;

/// Version written to, and required in, `board.json`.
pub const SCHEMA_VERSION: u32 = 1;

/// A complete board: one MCU module, the parts around it and the wiring.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Board {
    /// Optional pointer to the JSON Schema, for editor completion.
    #[serde(rename = "$schema", default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    pub schema_version: u32,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The circuit board that everything sits on, such as a Daisy Pod. Only for looks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outline: Option<Outline>,
    pub mcu: McuInstance,
    #[serde(default)]
    pub components: Vec<Component>,
    #[serde(default)]
    pub nets: Vec<Net>,
}

/// The MCU module and how firmware configures its pins.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct McuInstance {
    #[serde(rename = "ref", default = "default_mcu_ref")]
    pub reference: String,
    /// Profile id, e.g. `daisy_seed`.
    pub profile: String,
    /// Pin configuration, keyed by pad number, name or alias.
    #[serde(default)]
    pub pins: BTreeMap<String, PinConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement: Option<Placement>,
}

fn default_mcu_ref() -> String {
    "U1".to_owned()
}

/// Firmware-side configuration of one MCU pin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PinConfig {
    pub mode: PinMode,
    #[serde(default, skip_serializing_if = "Pull::is_none")]
    pub pull: Pull,
    /// Peripheral instance, e.g. `I2C1`. Defaults to the first one available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peripheral: Option<String>,
    /// Name shown in the editor and reports.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

impl PinConfig {
    pub fn new(mode: PinMode) -> Self {
        Self {
            mode,
            pull: Pull::None,
            peripheral: None,
            label: None,
        }
    }

    pub fn with_pull(mode: PinMode, pull: Pull) -> Self {
        Self {
            pull,
            ..Self::new(mode)
        }
    }
}

/// Internal pull resistor selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Pull {
    #[default]
    None,
    Up,
    Down,
}

impl Pull {
    pub fn is_none(&self) -> bool {
        *self == Pull::None
    }
}

/// A set of pins joined by copper.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Net {
    pub name: String,
    /// Set when the net is a supply rail fed from outside the MCU module
    /// (bench supply, battery, USB 5 V), or `0` for ground.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rail_volts: Option<f64>,
    pub pins: Vec<PinRef>,
}

/// Refers to a pin as `REF.PIN`, e.g. `U1.A0` or `RV1.wiper`.
#[derive(
    Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(try_from = "String", into = "String")]
#[schemars(with = "String")]
pub struct PinRef {
    pub component: String,
    pub pin: String,
}

impl PinRef {
    pub fn new(component: impl Into<String>, pin: impl Into<String>) -> Self {
        Self {
            component: component.into(),
            pin: pin.into(),
        }
    }
}

impl fmt::Display for PinRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.component, self.pin)
    }
}

impl FromStr for PinRef {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.split_once('.') {
            Some((component, pin)) if !component.is_empty() && !pin.is_empty() => {
                Ok(Self::new(component, pin))
            }
            _ => Err(format!("\"{s}\" is not a pin reference; expected REF.PIN")),
        }
    }
}

impl TryFrom<String> for PinRef {
    type Error = String;

    fn try_from(s: String) -> Result<Self, Self::Error> {
        s.parse()
    }
}

impl From<PinRef> for String {
    fn from(pin: PinRef) -> Self {
        pin.to_string()
    }
}

/// A circuit board drawn behind the parts, in units of the 2.54 mm breadboard grid.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Outline {
    /// What it is called, e.g. `Daisy Pod`.
    pub name: String,
    /// The upper left corner.
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Position in the 2D editor, in units of the 2.54 mm breadboard grid.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Placement {
    pub x: f64,
    pub y: f64,
    /// Clockwise rotation in degrees.
    #[serde(default)]
    pub rotation: f64,
}

/// Why a `board.json` file could not be loaded.
#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    #[error("cannot read {path}: {source}")]
    Io {
        path: String,
        source: std::io::Error,
    },
    #[error("invalid board.json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("board.json has schema_version {found}, this build supports {SCHEMA_VERSION}")]
    Version { found: u64 },
}

impl Board {
    pub fn from_json(json: &str) -> Result<Self, LoadError> {
        // Check the version first so a newer file reports that, rather than
        // whichever unfamiliar field happens to come first.
        #[derive(Deserialize)]
        struct Header {
            schema_version: u64,
        }
        let json = json.trim_start_matches('\u{feff}');
        let header: Header = serde_json::from_str(json)?;
        if header.schema_version != u64::from(SCHEMA_VERSION) {
            return Err(LoadError::Version {
                found: header.schema_version,
            });
        }
        Ok(serde_json::from_str(json)?)
    }

    pub fn load(path: impl AsRef<Path>) -> Result<Self, LoadError> {
        let path = path.as_ref();
        let json = std::fs::read_to_string(path).map_err(|source| LoadError::Io {
            path: path.display().to_string(),
            source,
        })?;
        Self::from_json(&json)
    }

    pub fn to_json(&self) -> String {
        let mut json = serde_json::to_string_pretty(self).expect("board serialises to JSON");
        json.push('\n');
        json
    }

    /// JSON Schema for `board.json`, committed as `schemas/board.schema.json`.
    pub fn json_schema() -> String {
        let schema = schemars::schema_for!(Board);
        let mut json = serde_json::to_string_pretty(&schema).expect("schema serialises to JSON");
        json.push('\n');
        json
    }
}
