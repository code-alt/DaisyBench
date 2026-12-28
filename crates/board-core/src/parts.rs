//! The parts that can be placed on a board, with their parameters and pins.

use schemars::JsonSchema;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use crate::schema::Placement;

/// A part placed on the board.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[schemars(extend("unevaluatedProperties" = false))]
pub struct Component {
    /// Reference designator, unique on the board, e.g. `RV1`.
    #[serde(rename = "ref")]
    pub reference: String,
    #[serde(flatten)]
    pub part: PartKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement: Option<Placement>,
}

impl Component {
    pub fn new(reference: impl Into<String>, part: PartKind) -> Self {
        Self {
            reference: reference.into(),
            part,
            placement: None,
        }
    }
}

// Derived `Deserialize` cannot combine `flatten` with `deny_unknown_fields`,
// and a misspelt field that is silently ignored is worse than an error.
impl<'de> Deserialize<'de> for Component {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Raw {
            #[serde(rename = "ref")]
            reference: String,
            #[serde(rename = "type")]
            kind: String,
            #[serde(default)]
            params: Map<String, Value>,
            #[serde(default)]
            placement: Option<Placement>,
        }

        let raw = Raw::deserialize(deserializer)?;
        let tagged = serde_json::json!({ "type": raw.kind, "params": raw.params });
        let part = serde_json::from_value(tagged)
            .map_err(|e| D::Error::custom(format!("component {}: {e}", raw.reference)))?;
        Ok(Self {
            reference: raw.reference,
            part,
            placement: raw.placement,
        })
    }
}

/// What a component is. Serialised as `"type"` plus a `"params"` object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", content = "params", rename_all = "snake_case")]
#[schemars(transform = make_params_optional)]
pub enum PartKind {
    /// Pins `1`, `2`.
    Resistor(Resistor),
    /// Pins `1`, `2`. Open at DC, a short at audio frequencies.
    Capacitor(Capacitor),
    /// Pins `a` (1), `wiper` (2), `b` (3).
    Potentiometer(Potentiometer),
    /// TRS expression pedal. Pins `tip` (wiper), `ring` (supply), `sleeve` (ground).
    ExpressionPedal(ExpressionPedal),
    /// External control voltage. Pins `tip`, `sleeve`.
    CvSource(CvSource),
    /// Momentary contact. Pins `1`, `2`.
    Pushbutton(Pushbutton),
    /// Quadrature encoder with push switch. Pins `a`, `b`, `c` (common), `s1`, `s2`.
    RotaryEncoder(RotaryEncoder),
    /// Pins `cathode` (1), `anode` (2).
    Led(Led),
    /// Three LEDs in one. Pins `red`, `common`, `green`, `blue`.
    RgbLed(RgbLed),
    /// Monochrome OLED. I2C pins: `gnd`, `vcc`, `scl`, `sda`.
    /// SPI pins: `gnd`, `vcc`, `sck`, `mosi`, `res`, `dc`, `cs`.
    Ssd1306(Ssd1306),
    /// Any other I2C peripheral. Pins `vcc`, `gnd`, `scl`, `sda`.
    I2cDevice(I2cDevice),
    /// Any other SPI peripheral. Pins `vcc`, `gnd`, `sck`, `mosi`, `miso`, `cs`.
    SpiDevice(SpiDevice),
    /// Line-level jack. Pins `tip`, `ring` (optional), `sleeve`.
    AudioJack(AudioJack),
    /// A part without a behavioural model; its pins are declared inline.
    Generic(Generic),
}

/// Lets the JSON Schema accept what [`Component`]'s `Deserialize` does: a part
/// without `"params"` uses the defaults.
fn make_params_optional(schema: &mut schemars::Schema) {
    let variants = schema.get_mut("oneOf").and_then(Value::as_array_mut);
    for variant in variants.into_iter().flatten() {
        if let Some(required) = variant.get_mut("required").and_then(Value::as_array_mut) {
            required.retain(|name| name != "params");
        }
    }
}

/// Declares a parameter struct whose defaults double as the `Default` impl.
macro_rules! params {
    ($(#[$meta:meta])* $name:ident { $($(#[$field_meta:meta])* $field:ident: $ty:ty = $default:expr,)* }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
        #[serde(deny_unknown_fields, default)]
        pub struct $name {
            $($(#[$field_meta])* pub $field: $ty,)*
        }

        impl Default for $name {
            fn default() -> Self {
                Self { $($field: $default,)* }
            }
        }
    };
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Resistor {
    pub ohms: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Capacitor {
    pub farads: f64,
}

/// Relationship between rotation and resistance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Taper {
    #[default]
    Linear,
    Log,
    ReverseLog,
}

params! {
    Potentiometer {
        ohms: f64 = 10_000.0,
        taper: Taper = Taper::Linear,
    }
}

params! {
    ExpressionPedal {
        ohms: f64 = 10_000.0,
        /// Resistor between the wiper and the tip, fitted in many pedals.
        tip_series_ohms: f64 = 0.0,
    }
}

params! {
    CvSource {
        min_volts: f64 = 0.0,
        max_volts: f64 = 5.0,
        output_ohms: f64 = 1_000.0,
    }
}

params! {
    Pushbutton {
        normally_closed: bool = false,
        /// How long the contact chatters after each edge.
        bounce_ms: f64 = 5.0,
    }
}

params! {
    RotaryEncoder {
        detents: u16 = 24,
        bounce_ms: f64 = 2.0,
    }
}

params! {
    Led {
        forward_volts: f64 = 2.0,
        /// CSS-style colour used when drawing the part.
        color: String = "#ff3b30".to_owned(),
    }
}

/// Which side the colours of an RGB LED share.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LedCommon {
    /// To the supply; a colour lights while its pin is low.
    #[default]
    Anode,
    /// To ground; a colour lights while its pin is high.
    Cathode,
}

params! {
    RgbLed {
        common: LedCommon = LedCommon::Anode,
        /// Resistor in series with each colour, if they are on the module.
        series_ohms: f64 = 0.0,
    }
}

impl RgbLed {
    /// Name, index of the pin and forward voltage of each colour.
    pub const COLORS: [(&'static str, usize, f64); 3] =
        [("red", 0, 2.0), ("green", 2, 2.8), ("blue", 3, 2.8)];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DisplayBus {
    #[default]
    I2c,
    Spi,
}

params! {
    Ssd1306 {
        bus: DisplayBus = DisplayBus::I2c,
        width: u16 = 128,
        height: u16 = 64,
        /// 7-bit I2C address. Ignored on SPI.
        address: u8 = 0x3C,
        min_supply_volts: f64 = 3.0,
        max_supply_volts: f64 = 5.0,
        /// Pull-ups from `scl`/`sda` to `vcc` fitted on the module, if any.
        onboard_pullup_ohms: Option<f64> = None,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct I2cDevice {
    /// 7-bit address.
    pub address: u8,
    #[serde(default = "default_min_supply")]
    pub min_supply_volts: f64,
    #[serde(default = "default_max_supply")]
    pub max_supply_volts: f64,
    /// Pull-ups from `scl`/`sda` to `vcc` fitted on the module, if any.
    #[serde(default)]
    pub onboard_pullup_ohms: Option<f64>,
}

fn default_min_supply() -> f64 {
    3.0
}

fn default_max_supply() -> f64 {
    3.6
}

params! {
    SpiDevice {
        min_supply_volts: f64 = default_min_supply(),
        max_supply_volts: f64 = default_max_supply(),
        /// Output-high voltage on `miso`.
        logic_volts: f64 = 3.3,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum JackDirection {
    /// Feeds a signal into the board.
    #[default]
    Input,
    /// Takes a signal from the board.
    Output,
}

params! {
    AudioJack {
        direction: JackDirection = JackDirection::Input,
        /// Largest signal swing the connected gear can produce. The default is
        /// 1 Vrms line level; Eurorack signals reach 5 V or more.
        peak_volts: f64 = std::f64::consts::SQRT_2,
        source_ohms: f64 = 600.0,
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Generic {
    /// Free-form description, e.g. the manufacturer part number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub pins: Vec<GenericPin>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GenericPin {
    pub name: String,
    #[serde(default)]
    pub role: GenericRole,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum GenericRole {
    /// Not checked beyond its connections.
    #[default]
    Passive,
    NoConnect,
    Input {
        #[serde(default)]
        max_volts: Option<f64>,
    },
    Output {
        min_volts: f64,
        max_volts: f64,
    },
    OpenDrain,
    PowerIn {
        min_volts: f64,
        max_volts: f64,
    },
    /// A regulator or other supply output.
    PowerOut {
        volts: f64,
    },
    Ground,
}

/// Name of a part pin plus the other names it answers to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartPin {
    pub name: String,
    pub aliases: &'static [&'static str],
}

impl PartPin {
    pub fn matches(&self, name: &str) -> bool {
        self.name.eq_ignore_ascii_case(name)
            || self.aliases.iter().any(|a| a.eq_ignore_ascii_case(name))
    }
}

type PinTable = &'static [(&'static str, &'static [&'static str])];

const TWO_PINS: PinTable = &[("1", &[]), ("2", &[])];
const POT_PINS: PinTable = &[("a", &["1"]), ("wiper", &["2", "w"]), ("b", &["3"])];
const TRS_PINS: PinTable = &[("tip", &["t"]), ("ring", &["r"]), ("sleeve", &["s"])];
const TS_PINS: PinTable = &[("tip", &["t", "1"]), ("sleeve", &["s", "2"])];
const ENCODER_PINS: PinTable = &[
    ("a", &[]),
    ("b", &[]),
    ("c", &["com"]),
    ("s1", &["sw1", "d"]),
    ("s2", &["sw2", "e"]),
];
const LED_PINS: PinTable = &[("cathode", &["k", "1"]), ("anode", &["a", "2"])];
const RGB_LED_PINS: PinTable = &[
    ("red", &["r", "1"]),
    ("common", &["com", "2"]),
    ("green", &["g", "3"]),
    ("blue", &["b", "4"]),
];
const I2C_PINS: PinTable = &[
    ("gnd", &["vss"]),
    ("vcc", &["vdd", "vin"]),
    ("scl", &["sck"]),
    ("sda", &[]),
];
const OLED_SPI_PINS: PinTable = &[
    ("gnd", &["vss"]),
    ("vcc", &["vdd", "vin"]),
    ("sck", &["clk", "d0", "scl"]),
    ("mosi", &["din", "d1", "sda"]),
    ("res", &["rst", "reset"]),
    ("dc", &["d/c"]),
    ("cs", &[]),
];
const SPI_PINS: PinTable = &[
    ("vcc", &["vdd", "vin"]),
    ("gnd", &["vss"]),
    ("sck", &["clk", "sclk"]),
    ("mosi", &["sdi", "din"]),
    ("miso", &["sdo", "dout"]),
    ("cs", &["nss", "ss"]),
];

impl PartKind {
    /// The `"type"` string used in `board.json`.
    pub fn type_name(&self) -> &'static str {
        match self {
            PartKind::Resistor(_) => "resistor",
            PartKind::Capacitor(_) => "capacitor",
            PartKind::Potentiometer(_) => "potentiometer",
            PartKind::ExpressionPedal(_) => "expression_pedal",
            PartKind::CvSource(_) => "cv_source",
            PartKind::Pushbutton(_) => "pushbutton",
            PartKind::RotaryEncoder(_) => "rotary_encoder",
            PartKind::Led(_) => "led",
            PartKind::RgbLed(_) => "rgb_led",
            PartKind::Ssd1306(_) => "ssd1306",
            PartKind::I2cDevice(_) => "i2c_device",
            PartKind::SpiDevice(_) => "spi_device",
            PartKind::AudioJack(_) => "audio_jack",
            PartKind::Generic(_) => "generic",
        }
    }

    /// Pins in a fixed order; pin indices elsewhere refer to this order.
    pub fn pins(&self) -> Vec<PartPin> {
        let table = match self {
            PartKind::Resistor(_) | PartKind::Capacitor(_) | PartKind::Pushbutton(_) => TWO_PINS,
            PartKind::Potentiometer(_) => POT_PINS,
            PartKind::ExpressionPedal(_) | PartKind::AudioJack(_) => TRS_PINS,
            PartKind::CvSource(_) => TS_PINS,
            PartKind::RotaryEncoder(_) => ENCODER_PINS,
            PartKind::Led(_) => LED_PINS,
            PartKind::RgbLed(_) => RGB_LED_PINS,
            PartKind::Ssd1306(p) if p.bus == DisplayBus::Spi => OLED_SPI_PINS,
            PartKind::Ssd1306(_) | PartKind::I2cDevice(_) => I2C_PINS,
            PartKind::SpiDevice(_) => SPI_PINS,
            PartKind::Generic(g) => {
                return g
                    .pins
                    .iter()
                    .map(|p| PartPin {
                        name: p.name.clone(),
                        aliases: &[],
                    })
                    .collect();
            }
        };
        table
            .iter()
            .map(|&(name, aliases)| PartPin {
                name: name.to_owned(),
                aliases,
            })
            .collect()
    }

    /// Describes every out-of-range parameter.
    pub fn parameter_errors(&self) -> Vec<String> {
        let mut errors = Vec::new();
        let mut positive = |name: &str, value: f64| {
            if !(value.is_finite() && value > 0.0) {
                errors.push(format!("{name} must be greater than zero, got {value}"));
            }
        };
        match self {
            // 0 ohm links are real parts.
            PartKind::Resistor(p) if p.ohms == 0.0 => {}
            PartKind::Resistor(p) => positive("ohms", p.ohms),
            PartKind::Capacitor(p) => positive("farads", p.farads),
            PartKind::Potentiometer(p) => positive("ohms", p.ohms),
            PartKind::ExpressionPedal(p) => {
                positive("ohms", p.ohms);
                if p.tip_series_ohms != 0.0 {
                    positive("tip_series_ohms", p.tip_series_ohms);
                }
            }
            PartKind::CvSource(p) => positive("output_ohms", p.output_ohms),
            PartKind::RotaryEncoder(p) => positive("detents", f64::from(p.detents)),
            PartKind::Led(p) => positive("forward_volts", p.forward_volts),
            PartKind::RgbLed(p) if p.series_ohms == 0.0 => {}
            PartKind::RgbLed(p) => positive("series_ohms", p.series_ohms),
            PartKind::Ssd1306(p) => {
                positive("width", f64::from(p.width));
                positive("height", f64::from(p.height));
                if let Some(ohms) = p.onboard_pullup_ohms {
                    positive("onboard_pullup_ohms", ohms);
                }
            }
            PartKind::I2cDevice(p) => {
                if let Some(ohms) = p.onboard_pullup_ohms {
                    positive("onboard_pullup_ohms", ohms);
                }
            }
            PartKind::SpiDevice(p) => positive("logic_volts", p.logic_volts),
            PartKind::AudioJack(p) => {
                positive("peak_volts", p.peak_volts);
                positive("source_ohms", p.source_ohms);
            }
            PartKind::Pushbutton(_) | PartKind::Generic(_) => {}
        }

        let bounce = match self {
            PartKind::Pushbutton(p) => p.bounce_ms,
            PartKind::RotaryEncoder(p) => p.bounce_ms,
            _ => 0.0,
        };
        if !(bounce.is_finite() && bounce >= 0.0) {
            errors.push(format!("bounce_ms must not be negative, got {bounce}"));
        }

        for (min, max) in self.voltage_ranges() {
            if !(min.is_finite() && max.is_finite() && min <= max) {
                errors.push(format!("voltage range {min} to {max} is not valid"));
            }
        }
        if let Some(address) = self.i2c_address()
            && address > 0x7F
        {
            errors.push(format!("I2C address {address:#04x} does not fit in 7 bits"));
        }
        errors
    }

    /// 7-bit address, for parts that sit on an I2C bus.
    pub fn i2c_address(&self) -> Option<u8> {
        match self {
            PartKind::Ssd1306(p) if p.bus == DisplayBus::I2c => Some(p.address),
            PartKind::I2cDevice(p) => Some(p.address),
            _ => None,
        }
    }

    fn voltage_ranges(&self) -> Vec<(f64, f64)> {
        match self {
            PartKind::CvSource(p) => vec![(p.min_volts, p.max_volts)],
            PartKind::Ssd1306(p) => vec![(p.min_supply_volts, p.max_supply_volts)],
            PartKind::I2cDevice(p) => vec![(p.min_supply_volts, p.max_supply_volts)],
            PartKind::SpiDevice(p) => vec![(p.min_supply_volts, p.max_supply_volts)],
            PartKind::Generic(g) => g
                .pins
                .iter()
                .filter_map(|p| match p.role {
                    GenericRole::Output {
                        min_volts,
                        max_volts,
                    }
                    | GenericRole::PowerIn {
                        min_volts,
                        max_volts,
                    } => Some((min_volts, max_volts)),
                    GenericRole::PowerOut { volts } => Some((volts, volts)),
                    GenericRole::Input { max_volts: Some(v) } => Some((v, v)),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        }
    }
}
