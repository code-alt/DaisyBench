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
    /// Gate or clock from other gear: 0 V, or `high_volts`. Pins `tip`, `sleeve`.
    GateSource(GateSource),
    /// Light sensor (LDR) or force sensor (FSR), whose resistance falls. Pins `1`, `2`.
    ResistiveSensor(ResistiveSensor),
    /// Two potentiometers and a button. Pins `gnd`, `vcc`, `x`, `y`, `sw`.
    Joystick(Joystick),
    /// Momentary contact. Pins `1`, `2`.
    Pushbutton(Pushbutton),
    /// Switch that stays where it is put. Pins `a`, `common`, `b`.
    ToggleSwitch(ToggleSwitch),
    /// Quadrature encoder with push switch. Pins `a`, `b`, `c` (common), `s1`, `s2`.
    RotaryEncoder(RotaryEncoder),
    /// Pins `cathode` (1), `anode` (2).
    Led(Led),
    /// Three LEDs in one. Pins `red`, `common`, `green`, `blue`.
    RgbLed(RgbLed),
    /// Strip of APA102 (DotStar) RGB LEDs. Pins `gnd`, `vcc`, `sck` (CI), `mosi` (DI).
    Dotstar(Dotstar),
    /// OLED display. I2C pins: `gnd`, `vcc`, `scl`, `sda`.
    /// SPI pins: `gnd`, `vcc`, `sck`, `mosi`, `res`, `dc`, `cs`.
    Ssd1306(Ssd1306),
    /// Character display with 2 lines of 16, used with 4 data lines.
    /// Pins `gnd`, `vcc`, `vo`, `rs`, `rw`, `en`, `d4` to `d7`.
    Hd44780(Hd44780),
    /// A sensor module that is simulated. Pins `gnd`, `vcc`, `scl`, `sda`.
    I2cSensor(I2cSensor),
    /// CD4051 or 74HC4051: connects one of 8 analog inputs to `common`.
    /// Pins `x0` to `x7`, `common`, `a`, `b`, `c`, `inh`, `vcc`, `gnd`, `vee`.
    Cd4051(Cd4051),
    /// Shift register for 8 inputs. Pins `p1` to `p8`, `ser`, `clk`, `latch`, `q8`,
    /// `vcc`, `gnd`. `q8` goes to the Daisy, or to `ser` of the one before it.
    Cd4021(Cd4021),
    /// 74HC595 shift register for 8 outputs. Pins `qa` to `qh`, `ser`, `srclk`, `rclk`,
    /// `clr`, `oe`, `qh2` (to `ser` of the next one), `vcc`, `gnd`.
    Hc595(Hc595),
    /// 16 more GPIO pins by I2C. Pins `gnd`, `vcc`, `scl`, `sda`, `a0` to `a7`, `b0` to `b7`.
    Mcp23017(Mcp23017),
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

/// What a potentiometer looks like.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PotStyle {
    #[default]
    Rotary,
    /// A fader.
    Slider,
}

params! {
    Potentiometer {
        ohms: f64 = 10_000.0,
        taper: Taper = Taper::Linear,
        #[serde(skip_serializing_if = "is_default")]
        style: PotStyle = PotStyle::Rotary,
    }
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

params! {
    GateSource {
        high_volts: f64 = 5.0,
        output_ohms: f64 = 1_000.0,
    }
}

/// What a resistive sensor reacts to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ResistiveKind {
    #[default]
    Light,
    Force,
}

params! {
    ResistiveSensor {
        senses: ResistiveKind = ResistiveKind::Light,
        /// In bright light, or under full force.
        min_ohms: f64 = 1_000.0,
        /// In the dark, or untouched.
        max_ohms: f64 = 500_000.0,
    }
}

params! {
    Joystick {
        ohms: f64 = 10_000.0,
        bounce_ms: f64 = 5.0,
    }
}

params! {
    ToggleSwitch {
        /// 2, or 3 with a position in the middle that connects nothing.
        positions: u8 = 2,
        bounce_ms: f64 = 5.0,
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

/// The chip that drives an OLED display.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DisplayController {
    /// Or SSD1309.
    #[default]
    Ssd1306,
    Sh1106,
    /// 16 levels of grey, up to 128 x 128. SPI only.
    Ssd1327,
    /// Colour, up to 128 x 128. SPI only.
    Ssd1351,
}

params! {
    Ssd1306 {
        #[serde(skip_serializing_if = "is_default")]
        controller: DisplayController = DisplayController::Ssd1306,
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

params! {
    Dotstar {
        /// Number of LEDs, up to 64.
        count: u16 = 8,
    }
}

params! { Hd44780 {} }
params! { Cd4051 {} }
params! { Cd4021 {} }
params! { Hc595 {} }

params! {
    Mcp23017 {
        /// 7-bit address, 0x20 to 0x27.
        address: u8 = 0x27,
        /// Pull-ups from `scl`/`sda` to `vcc` fitted on the module, if any.
        onboard_pullup_ohms: Option<f64> = Some(10_000.0),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SensorModel {
    /// 12 touch pads.
    #[default]
    Mpr121,
    /// Acceleration, rotation and magnetic field.
    Icm20948,
    /// Distance, colour and gestures.
    Apds9960,
    /// Air pressure and temperature.
    Dps310,
    /// Magnetic field in three directions.
    Tlv493d,
    /// 16 buttons with RGB lights.
    Neotrellis,
}

impl SensorModel {
    pub const ALL: [Self; 6] = [
        Self::Mpr121,
        Self::Icm20948,
        Self::Apds9960,
        Self::Dps310,
        Self::Tlv493d,
        Self::Neotrellis,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Mpr121 => "Touch pads (MPR121)",
            Self::Icm20948 => "Motion (ICM-20948)",
            Self::Apds9960 => "Distance (APDS-9960)",
            Self::Dps310 => "Pressure (DPS310)",
            Self::Tlv493d => "Magnetic (TLV493D)",
            Self::Neotrellis => "Button grid (NeoTrellis)",
        }
    }

    /// The one that modules come with, and that libDaisy expects.
    pub fn default_address(self) -> u8 {
        match self {
            Self::Mpr121 => 0x5A,
            Self::Icm20948 => 0x69,
            Self::Apds9960 => 0x39,
            Self::Dps310 => 0x77,
            Self::Tlv493d => 0x5E,
            Self::Neotrellis => 0x2E,
        }
    }
}

params! {
    I2cSensor {
        model: SensorModel = SensorModel::Mpr121,
        /// 7-bit address, if it is not the usual one.
        address: Option<u8> = None,
        /// Pull-ups from `scl`/`sda` to `vcc` fitted on the module, if any.
        onboard_pullup_ohms: Option<f64> = Some(10_000.0),
    }
}

impl I2cSensor {
    pub fn address(&self) -> u8 {
        self.address.unwrap_or(self.model.default_address())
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
const TOGGLE_PINS: PinTable = &[("a", &["1"]), ("common", &["com", "2"]), ("b", &["3"])];
const JOYSTICK_PINS: PinTable = &[
    ("gnd", &["vss"]),
    ("vcc", &["vdd", "+5v"]),
    ("x", &["vrx"]),
    ("y", &["vry"]),
    ("sw", &[]),
];
const DOTSTAR_PINS: PinTable = &[
    ("gnd", &["vss"]),
    ("vcc", &["vdd", "5v"]),
    ("sck", &["ci", "clock", "clk"]),
    ("mosi", &["di", "data"]),
];
const LCD_PINS: PinTable = &[
    ("gnd", &["vss", "1"]),
    ("vcc", &["vdd", "2"]),
    ("vo", &["v0", "3"]),
    ("rs", &["4"]),
    ("rw", &["r/w", "5"]),
    ("en", &["e", "6"]),
    ("d4", &["11"]),
    ("d5", &["12"]),
    ("d6", &["13"]),
    ("d7", &["14"]),
];
const CD4051_PINS: PinTable = &[
    ("x0", &["13"]),
    ("x1", &["14"]),
    ("x2", &["15"]),
    ("x3", &["12"]),
    ("x4", &["1"]),
    ("x5", &["5"]),
    ("x6", &["2"]),
    ("x7", &["4"]),
    ("common", &["x", "com", "z", "3"]),
    ("a", &["s0", "11"]),
    ("b", &["s1", "10"]),
    ("c", &["s2", "9"]),
    ("inh", &["e", "en", "6"]),
    ("vcc", &["vdd", "16"]),
    ("gnd", &["vss", "8"]),
    ("vee", &["7"]),
];
const CD4021_PINS: PinTable = &[
    ("p1", &["7"]),
    ("p2", &["6"]),
    ("p3", &["5"]),
    ("p4", &["4"]),
    ("p5", &["13"]),
    ("p6", &["14"]),
    ("p7", &["15"]),
    ("p8", &["1"]),
    ("ser", &["ds", "11"]),
    ("clk", &["cp", "10"]),
    ("latch", &["p/s", "9"]),
    ("q8", &["3"]),
    ("vcc", &["vdd", "16"]),
    ("gnd", &["vss", "8"]),
];
const HC595_PINS: PinTable = &[
    ("qa", &["q0", "15"]),
    ("qb", &["q1", "1"]),
    ("qc", &["q2", "2"]),
    ("qd", &["q3", "3"]),
    ("qe", &["q4", "4"]),
    ("qf", &["q5", "5"]),
    ("qg", &["q6", "6"]),
    ("qh", &["q7", "7"]),
    ("ser", &["ds", "14"]),
    ("srclk", &["shcp", "11"]),
    ("rclk", &["stcp", "12"]),
    ("clr", &["srclr", "mr", "10"]),
    ("oe", &["13"]),
    ("qh2", &["qh'", "q7s", "9"]),
    ("vcc", &["16"]),
    ("gnd", &["8"]),
];
const MCP23017_PINS: PinTable = &[
    ("gnd", &["vss"]),
    ("vcc", &["vdd"]),
    ("scl", &["sck"]),
    ("sda", &[]),
    ("a0", &["gpa0"]),
    ("a1", &["gpa1"]),
    ("a2", &["gpa2"]),
    ("a3", &["gpa3"]),
    ("a4", &["gpa4"]),
    ("a5", &["gpa5"]),
    ("a6", &["gpa6"]),
    ("a7", &["gpa7"]),
    ("b0", &["gpb0"]),
    ("b1", &["gpb1"]),
    ("b2", &["gpb2"]),
    ("b3", &["gpb3"]),
    ("b4", &["gpb4"]),
    ("b5", &["gpb5"]),
    ("b6", &["gpb6"]),
    ("b7", &["gpb7"]),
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
            PartKind::GateSource(_) => "gate_source",
            PartKind::ResistiveSensor(_) => "resistive_sensor",
            PartKind::Joystick(_) => "joystick",
            PartKind::Pushbutton(_) => "pushbutton",
            PartKind::ToggleSwitch(_) => "toggle_switch",
            PartKind::RotaryEncoder(_) => "rotary_encoder",
            PartKind::Led(_) => "led",
            PartKind::RgbLed(_) => "rgb_led",
            PartKind::Dotstar(_) => "dotstar",
            PartKind::Ssd1306(_) => "ssd1306",
            PartKind::Hd44780(_) => "hd44780",
            PartKind::I2cSensor(_) => "i2c_sensor",
            PartKind::Cd4051(_) => "cd4051",
            PartKind::Cd4021(_) => "cd4021",
            PartKind::Hc595(_) => "hc595",
            PartKind::Mcp23017(_) => "mcp23017",
            PartKind::I2cDevice(_) => "i2c_device",
            PartKind::SpiDevice(_) => "spi_device",
            PartKind::AudioJack(_) => "audio_jack",
            PartKind::Generic(_) => "generic",
        }
    }

    /// Pins in a fixed order; pin indices elsewhere refer to this order.
    pub fn pins(&self) -> Vec<PartPin> {
        let table = match self {
            PartKind::Resistor(_)
            | PartKind::Capacitor(_)
            | PartKind::ResistiveSensor(_)
            | PartKind::Pushbutton(_) => TWO_PINS,
            PartKind::Joystick(_) => JOYSTICK_PINS,
            PartKind::ToggleSwitch(_) => TOGGLE_PINS,
            PartKind::Dotstar(_) => DOTSTAR_PINS,
            PartKind::Hd44780(_) => LCD_PINS,
            PartKind::Cd4051(_) => CD4051_PINS,
            PartKind::Cd4021(_) => CD4021_PINS,
            PartKind::Hc595(_) => HC595_PINS,
            PartKind::Mcp23017(_) => MCP23017_PINS,
            PartKind::Potentiometer(_) => POT_PINS,
            PartKind::ExpressionPedal(_) | PartKind::AudioJack(_) => TRS_PINS,
            PartKind::CvSource(_) | PartKind::GateSource(_) => TS_PINS,
            PartKind::RotaryEncoder(_) => ENCODER_PINS,
            PartKind::Led(_) => LED_PINS,
            PartKind::RgbLed(_) => RGB_LED_PINS,
            PartKind::Ssd1306(p) if p.bus == DisplayBus::Spi => OLED_SPI_PINS,
            PartKind::Ssd1306(_) | PartKind::I2cDevice(_) | PartKind::I2cSensor(_) => I2C_PINS,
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
            PartKind::GateSource(p) => {
                positive("high_volts", p.high_volts);
                positive("output_ohms", p.output_ohms);
            }
            PartKind::ResistiveSensor(p) => {
                positive("min_ohms", p.min_ohms);
                positive("max_ohms - min_ohms", p.max_ohms - p.min_ohms);
            }
            PartKind::Joystick(p) => positive("ohms", p.ohms),
            PartKind::RotaryEncoder(p) => positive("detents", f64::from(p.detents)),
            PartKind::Dotstar(p) => positive("count", f64::from(p.count)),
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
            PartKind::I2cDevice(I2cDevice {
                onboard_pullup_ohms,
                ..
            })
            | PartKind::I2cSensor(I2cSensor {
                onboard_pullup_ohms,
                ..
            })
            | PartKind::Mcp23017(Mcp23017 {
                onboard_pullup_ohms,
                ..
            }) => {
                if let Some(ohms) = onboard_pullup_ohms {
                    positive("onboard_pullup_ohms", *ohms);
                }
            }
            PartKind::SpiDevice(p) => positive("logic_volts", p.logic_volts),
            PartKind::AudioJack(p) => {
                positive("peak_volts", p.peak_volts);
                positive("source_ohms", p.source_ohms);
            }
            PartKind::Pushbutton(_)
            | PartKind::ToggleSwitch(_)
            | PartKind::Hd44780(_)
            | PartKind::Cd4051(_)
            | PartKind::Cd4021(_)
            | PartKind::Hc595(_)
            | PartKind::Generic(_) => {}
        }

        match self {
            PartKind::ToggleSwitch(p) if !matches!(p.positions, 2 | 3) => {
                errors.push(format!("positions must be 2 or 3, got {}", p.positions));
            }
            PartKind::Dotstar(p) if p.count > 64 => {
                errors.push(format!("count must be 64 or less, got {}", p.count));
            }
            PartKind::Ssd1306(p) => {
                use DisplayController::{Ssd1327, Ssd1351};
                let is_square = matches!(p.controller, Ssd1327 | Ssd1351);
                let tallest = if is_square { 128 } else { 64 };
                if p.width > 128 || p.height > tallest {
                    errors.push(format!(
                        "this display controller has at most 128 x {tallest} pixels, not {} x {}",
                        p.width, p.height
                    ));
                }
                if is_square && p.bus == DisplayBus::I2c {
                    errors.push("this display controller needs \"bus\": \"spi\"".to_owned());
                }
            }
            _ => {}
        }

        let bounce = match self {
            PartKind::Pushbutton(p) => p.bounce_ms,
            PartKind::RotaryEncoder(p) => p.bounce_ms,
            PartKind::ToggleSwitch(p) => p.bounce_ms,
            PartKind::Joystick(p) => p.bounce_ms,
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
            PartKind::I2cSensor(p) => Some(p.address()),
            PartKind::Mcp23017(p) => Some(p.address),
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
