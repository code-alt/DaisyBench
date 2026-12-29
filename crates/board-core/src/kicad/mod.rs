//! Imports the netlist that KiCad's schematic editor exports
//! (File > Export > Netlist, "KiCad" format).
//!
//! Parts from KiCad's standard libraries are recognised by symbol name. Two
//! custom fields on a symbol override that:
//!
//! - `DaisyBench.Type` and `DaisyBench.Params` set the part type and its
//!   parameters (JSON), e.g. to turn a TRS jack into an `expression_pedal`.
//! - `DaisyBench.Pins` on the MCU symbol holds the `mcu.pins` object, since a
//!   schematic has no other place for the firmware's pin configuration.

mod sexpr;
mod value;

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::{Map, Value};

use sexpr::Sexpr;
pub use sexpr::SyntaxError;
pub use value::parse_quantity;
use value::{parse_pot, rail_volts};

use crate::mcu::{McuProfile, ProfileRegistry};
use crate::parts::{
    AudioJack, Capacitor, Component, DisplayBus, Generic, GenericPin, GenericRole, Led, PartKind,
    Potentiometer, Pushbutton, Resistor, RotaryEncoder, Ssd1306,
};
use crate::schema::{Board, McuInstance, Net, PinConfig, PinRef, SCHEMA_VERSION};

const TYPE_FIELD: &str = "DaisyBench.Type";
const PARAMS_FIELD: &str = "DaisyBench.Params";
const PINS_FIELD: &str = "DaisyBench.Pins";

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ImportError {
    #[error("not a valid KiCad netlist: {0}")]
    Syntax(#[from] SyntaxError),
    #[error("not a KiCad netlist: expected (export ...), found ({0} ...)")]
    NotANetlist(String),
    #[error("the netlist contains no known MCU module; supported: {0}")]
    NoMcu(String),
    #[error("the netlist contains more than one MCU module: {0}")]
    MultipleMcus(String),
    #[error("{component}: field {field}: {message}")]
    InvalidField {
        component: String,
        field: &'static str,
        message: String,
    },
    #[error("net {net}: {mcu} has no pad {pin}")]
    UnknownMcuPad {
        net: String,
        mcu: String,
        pin: String,
    },
}

/// An imported board and the assumptions made along the way.
#[derive(Debug, Clone, PartialEq)]
pub struct Import {
    pub board: Board,
    pub notes: Vec<String>,
}

/// A symbol in the netlist.
struct Symbol<'a> {
    reference: &'a str,
    value: &'a str,
    /// Library symbol name, e.g. `R_Potentiometer`.
    part: &'a str,
    fields: BTreeMap<&'a str, &'a str>,
    connections: Vec<Connection<'a>>,
}

struct Connection<'a> {
    net: usize,
    pin: &'a str,
    function: Option<&'a str>,
    kind: &'a str,
}

/// Converts the text of a `.net` file.
pub fn import_netlist(text: &str, registry: &ProfileRegistry) -> Result<Import, ImportError> {
    let root = Sexpr::parse(text)?;
    if root.name() != Some("export") {
        let found = root.name().unwrap_or_default().to_owned();
        return Err(ImportError::NotANetlist(found));
    }

    let mut notes = Vec::new();
    let mut nets = read_nets(&root, &mut notes);
    let symbols = read_symbols(&root, &nets);
    let (mcu, profile) = find_mcu(&symbols, registry)?;

    for connection in &mcu.connections {
        let found = profile
            .find_pin(connection.pin)
            .or_else(|| profile.find_pin(connection.function?));
        let Some(pin) = found else {
            return Err(ImportError::UnknownMcuPad {
                net: nets[connection.net].0.name.clone(),
                mcu: mcu.reference.to_owned(),
                pin: connection.pin.to_owned(),
            });
        };
        let pin = PinRef::new(mcu.reference, &profile.pins()[pin].name);
        nets[connection.net].0.pins.push(pin);
    }

    let mut components = Vec::new();
    for symbol in symbols.iter().filter(|s| s.reference != mcu.reference) {
        let part = convert_symbol(symbol, &mut notes)?;
        let pins = part.pins();
        for connection in &symbol.connections {
            let index = match_pin(&part, connection).expect("convert_symbol checked every pin");
            let pin = PinRef::new(symbol.reference, &pins[index].name);
            nets[connection.net].0.pins.push(pin);
        }
        components.push(Component::new(symbol.reference, part));
    }

    let name = root
        .child("design")
        .and_then(|d| d.value("source"))
        .and_then(|path| path.rsplit(['/', '\\']).next())
        .map(|file| file.trim_end_matches(".kicad_sch").trim_end_matches(".sch"))
        .filter(|name| !name.is_empty())
        .unwrap_or("Imported board");
    let pins = mcu_pins(mcu)?;
    if pins.is_empty() {
        notes.push(format!(
            "pin modes are not part of a netlist; fill in mcu.pins or add a {PINS_FIELD} field to {}",
            mcu.reference
        ));
    }
    let board = Board {
        schema: None,
        schema_version: SCHEMA_VERSION,
        name: name.to_owned(),
        description: None,
        outline: None,
        mcu: McuInstance {
            reference: mcu.reference.to_owned(),
            profile: profile.id().to_owned(),
            pins,
            placement: None,
        },
        components,
        nets: nets.into_iter().map(|(net, _)| net).collect(),
    };
    Ok(Import { board, notes })
}

/// Creates the nets, still without pins, paired with their source expression.
fn read_nets<'a>(root: &'a Sexpr, notes: &mut Vec<String>) -> Vec<(Net, &'a Sexpr)> {
    let nets = root
        .child("nets")
        .into_iter()
        .flat_map(|n| n.children("net"));
    nets.filter_map(|net| {
        let full_name = net.value("name").unwrap_or_default();
        // KiCad gives every unconnected pin a net of its own.
        if full_name.starts_with("unconnected-") {
            return None;
        }
        let rail_volts = rail_volts(full_name);
        if let Some(volts) = rail_volts.filter(|&v| v != 0.0) {
            notes.push(format!("net {full_name} is treated as a {volts} V supply"));
        }
        let net_definition = Net {
            name: full_name.strip_prefix('/').unwrap_or(full_name).to_owned(),
            rail_volts,
            pins: Vec::new(),
        };
        Some((net_definition, net))
    })
    .collect()
}

fn read_symbols<'a>(root: &'a Sexpr, nets: &[(Net, &'a Sexpr)]) -> Vec<Symbol<'a>> {
    let mut connections: BTreeMap<&str, Vec<Connection>> = BTreeMap::new();
    for (index, (_, net)) in nets.iter().enumerate() {
        for node in net.children("node") {
            if let (Some(reference), Some(pin)) = (node.value("ref"), node.value("pin")) {
                connections.entry(reference).or_default().push(Connection {
                    net: index,
                    pin,
                    function: node.value("pinfunction"),
                    kind: node.value("pintype").unwrap_or("passive"),
                });
            }
        }
    }

    let components = root.child("components");
    let components = components.into_iter().flat_map(|c| c.children("comp"));
    components
        .filter_map(|comp| {
            let reference = comp.value("ref")?;
            let fields = comp
                .child("fields")
                .into_iter()
                .flat_map(|f| f.children("field"))
                .filter_map(|field| Some((field.value("name")?, field.items().get(2)?.as_atom()?)))
                .collect();
            Some(Symbol {
                reference,
                value: comp.value("value").unwrap_or_default(),
                part: comp
                    .child("libsource")
                    .and_then(|l| l.value("part"))
                    .unwrap_or_default(),
                fields,
                connections: connections.remove(reference).unwrap_or_default(),
            })
        })
        .collect()
}

fn find_mcu<'s, 'a>(
    symbols: &'s [Symbol<'a>],
    registry: &ProfileRegistry,
) -> Result<(&'s Symbol<'a>, Arc<dyn McuProfile>), ImportError> {
    let mut found = symbols.iter().filter_map(|symbol| {
        let profile = registry
            .iter()
            .find(|p| p.matches_kicad_part(symbol.part) || p.matches_kicad_part(symbol.value))?;
        Some((symbol, profile.clone()))
    });
    let Some(first) = found.next() else {
        let known: Vec<_> = registry.iter().map(|p| p.display_name()).collect();
        return Err(ImportError::NoMcu(known.join(", ")));
    };
    let others: Vec<_> = found.map(|(symbol, _)| symbol.reference).collect();
    if others.is_empty() {
        Ok(first)
    } else {
        let all = format!("{}, {}", first.0.reference, others.join(", "));
        Err(ImportError::MultipleMcus(all))
    }
}

fn mcu_pins(mcu: &Symbol) -> Result<BTreeMap<String, PinConfig>, ImportError> {
    let Some(json) = mcu.fields.get(PINS_FIELD) else {
        return Ok(BTreeMap::new());
    };
    serde_json::from_str(json).map_err(|e| invalid_field(mcu, PINS_FIELD, e.to_string()))
}

fn invalid_field(symbol: &Symbol, field: &'static str, message: String) -> ImportError {
    ImportError::InvalidField {
        component: symbol.reference.to_owned(),
        field,
        message,
    }
}

/// Picks the part type for a symbol, falling back to a generic part.
fn convert_symbol(symbol: &Symbol, notes: &mut Vec<String>) -> Result<PartKind, ImportError> {
    let unmatched_pin = |part: &PartKind| {
        let mut connections = symbol.connections.iter();
        connections.find(|c| match_pin(part, c).is_none())
    };

    if let Some(part) = overridden_part(symbol)? {
        if let Some(connection) = unmatched_pin(&part) {
            let message = format!("{} has no pin \"{}\"", part.type_name(), connection.pin);
            return Err(invalid_field(symbol, TYPE_FIELD, message));
        }
        return Ok(part);
    }

    match recognise(symbol) {
        Ok(part) if unmatched_pin(&part).is_none() => return Ok(part),
        Ok(part) => notes.push(format!(
            "{} ({}) has pins a {} does not, so it was imported as a generic part",
            symbol.reference,
            symbol.part,
            part.type_name()
        )),
        Err(Some(reason)) => notes.push(format!(
            "{} was imported as a generic part: {reason}",
            symbol.reference
        )),
        Err(None) => notes.push(format!(
            "{} ({}) has no behavioural model and was imported as a generic part",
            symbol.reference, symbol.part
        )),
    }
    Ok(generic_part(symbol, notes))
}

fn overridden_part(symbol: &Symbol) -> Result<Option<PartKind>, ImportError> {
    let Some(kind) = symbol.fields.get(TYPE_FIELD) else {
        return Ok(None);
    };
    let params: Map<String, Value> = match symbol.fields.get(PARAMS_FIELD) {
        Some(json) => serde_json::from_str(json)
            .map_err(|e| invalid_field(symbol, PARAMS_FIELD, e.to_string()))?,
        None => Map::new(),
    };
    serde_json::from_value(serde_json::json!({ "type": kind, "params": params }))
        .map(Some)
        .map_err(|e| invalid_field(symbol, TYPE_FIELD, e.to_string()))
}

/// Recognises symbols from KiCad's `Device`, `Switch` and `Connector_Audio`
/// libraries. Fails with a reason if the type is clear but its value is not.
fn recognise(symbol: &Symbol) -> Result<PartKind, Option<String>> {
    let part = symbol.part.to_ascii_lowercase();
    let is = |name: &str| part == name || part.starts_with(&format!("{name}_"));
    let unreadable = || Some(format!("cannot read the value \"{}\"", symbol.value));

    if part.contains("ssd1306") || symbol.value.to_ascii_lowercase().contains("ssd1306") {
        let has_select = symbol.connections.iter().any(|c| {
            c.function
                .is_some_and(|f| f.eq_ignore_ascii_case("cs") || f.eq_ignore_ascii_case("dc"))
        });
        let bus = if has_select {
            DisplayBus::Spi
        } else {
            DisplayBus::I2c
        };
        return Ok(PartKind::Ssd1306(Ssd1306 {
            bus,
            ..Default::default()
        }));
    }
    if is("r_potentiometer") {
        let (ohms, taper) = parse_pot(symbol.value).ok_or_else(unreadable)?;
        return Ok(PartKind::Potentiometer(Potentiometer {
            ohms,
            taper,
            ..Default::default()
        }));
    }
    if matches!(part.as_str(), "r" | "r_small" | "r_us" | "r_small_us") {
        let ohms = parse_quantity(symbol.value).ok_or_else(unreadable)?;
        return Ok(PartKind::Resistor(Resistor { ohms }));
    }
    if is("c") {
        let farads = parse_quantity(symbol.value).ok_or_else(unreadable)?;
        return Ok(PartKind::Capacitor(Capacitor { farads }));
    }
    if is("led") {
        return Ok(PartKind::Led(Led::default()));
    }
    if is("sw_push") || is("sw_spst") {
        return Ok(PartKind::Pushbutton(Pushbutton::default()));
    }
    if is("sw_spdt") {
        return Ok(PartKind::ToggleSwitch(Default::default()));
    }
    if is("r_photo") || part == "ldr03" || part == "ldr07" {
        return Ok(PartKind::ResistiveSensor(Default::default()));
    }
    if is("rotaryencoder") {
        return Ok(PartKind::RotaryEncoder(RotaryEncoder::default()));
    }
    if matches!(part.as_str(), "audiojack2" | "audiojack3") {
        return Ok(PartKind::AudioJack(AudioJack::default()));
    }
    Err(None)
}

fn match_pin(part: &PartKind, connection: &Connection) -> Option<usize> {
    let pins = part.pins();
    let find = |name: &str| pins.iter().position(|p| p.matches(name));
    find(connection.pin).or_else(|| find(connection.function?))
}

fn generic_part(symbol: &Symbol, notes: &mut Vec<String>) -> PartKind {
    let mut pins: Vec<GenericPin> = Vec::new();
    for connection in &symbol.connections {
        if pins
            .iter()
            .any(|p| p.name.eq_ignore_ascii_case(connection.pin))
        {
            continue;
        }
        // KiCad appends "+no_connect" to the type of pins marked as unused.
        let role = match connection.kind.split('+').next().unwrap_or_default() {
            "input" => GenericRole::Input { max_volts: None },
            "output" => {
                notes.push(format!(
                    "{}.{} is assumed to output 0 to 3.3 V; edit its role if that is wrong",
                    symbol.reference, connection.pin
                ));
                GenericRole::Output {
                    min_volts: 0.0,
                    max_volts: 3.3,
                }
            }
            "open_collector" => GenericRole::OpenDrain,
            "no_connect" => GenericRole::NoConnect,
            _ => GenericRole::Passive,
        };
        pins.push(GenericPin {
            name: connection.pin.to_owned(),
            role,
        });
    }
    let description = [symbol.value, symbol.part]
        .into_iter()
        .find(|s| !s.is_empty());
    PartKind::Generic(Generic {
        description: description.map(str::to_owned),
        pins,
    })
}
