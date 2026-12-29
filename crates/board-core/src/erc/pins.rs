//! Rules about MCU pin configuration and bus wiring.

use std::collections::BTreeMap;

use super::{Context, Rule};
use crate::circuit::{Circuit, PortRole};
use crate::mcu::{AltFunction, McuPinKind, PinMode};
use crate::parts::{DisplayBus, PartKind};
use crate::resolve::{Owner, ResolvedBoard};

pub(super) fn check(cx: &mut Context) {
    pin_modes(cx);
    peripheral_conflicts(cx);
    unconfigured_pins(cx);
    buses(cx);
    i2c_addresses(cx);
    dangling_nets(cx);
}

/// The peripheral signal that serves an MCU pin's configured mode.
fn assigned_function(board: &ResolvedBoard, pin: usize) -> Option<&AltFunction> {
    let config = board.mcu_config(pin)?;
    board.profile().pins()[pin].function(config.mode, config.peripheral.as_deref())
}

fn pin_modes(cx: &mut Context) {
    let board = cx.board;
    for (index, pin, config) in board.mcu_pins() {
        let Some(config) = config else { continue };
        let name = board.pin_ref(Owner::Mcu, index);
        let problem = if !matches!(pin.kind, McuPinKind::Io { .. }) {
            Some(format!("{name} is not a GPIO pin and cannot be configured"))
        } else if !config.mode.is_plain_gpio() && assigned_function(board, index).is_none() {
            Some(unsupported_mode(
                board,
                index,
                config.mode,
                config.peripheral.as_deref(),
            ))
        } else if !config.pull.is_none() && !config.mode.allows_internal_pull() {
            Some(format!(
                "{name} is in {} mode, which has no internal pull resistor; add an external one",
                config.mode
            ))
        } else {
            None
        };
        if let Some(message) = problem {
            let nodes = board.net_of(Owner::Mcu, index).map(Circuit::net_node);
            cx.report(Rule::UnsupportedPinMode, message, nodes, [name]);
        }
    }
}

fn unsupported_mode(
    board: &ResolvedBoard,
    index: usize,
    mode: PinMode,
    peripheral: Option<&str>,
) -> String {
    let name = board.pin_ref(Owner::Mcu, index);
    let supports = |p: Option<&str>| {
        let pins = board.profile().pins().iter();
        let names: Vec<_> = pins
            .filter(|pin| pin.function(mode, p).is_some())
            .map(|pin| pin.name.as_str())
            .collect();
        names.join(", ")
    };
    let wanted = peripheral.map_or_else(|| mode.to_string(), |p| format!("{p} {mode}"));
    let alternatives = supports(peripheral);
    if alternatives.is_empty() {
        format!("{name} cannot be {wanted}; no pin on this MCU can")
    } else {
        format!("{name} cannot be {wanted}; use one of {alternatives}")
    }
}

fn peripheral_conflicts(cx: &mut Context) {
    let board = cx.board;
    let mut users: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (index, _, _) in board.mcu_pins() {
        if let Some(function) = assigned_function(board, index) {
            users.entry(function.to_string()).or_default().push(index);
        }
    }
    for (function, pins) in users.into_iter().filter(|(_, pins)| pins.len() > 1) {
        let refs: Vec<_> = pins.iter().map(|&p| board.pin_ref(Owner::Mcu, p)).collect();
        let names: Vec<_> = refs.iter().map(ToString::to_string).collect();
        let nodes = pins
            .iter()
            .filter_map(|&p| board.net_of(Owner::Mcu, p))
            .map(Circuit::net_node);
        let message = format!(
            "{function} is assigned to {}; move one, or set \"peripheral\" to use another instance",
            names.join(" and ")
        );
        cx.report(Rule::PeripheralConflict, message, nodes, refs);
    }
}

fn unconfigured_pins(cx: &mut Context) {
    let circuit = cx.circuit;
    let unconfigured = circuit
        .ports()
        .iter()
        .filter(|p| p.role == PortRole::Unconfigured && p.net.is_some());
    for port in unconfigured {
        let message = format!(
            "{} is wired but has no entry in mcu.pins, so it cannot be checked fully",
            port.pin
        );
        cx.report(
            Rule::UnconfiguredPin,
            message,
            [port.node],
            [port.pin.clone()],
        );
    }
}

/// Part pin name and the MCU modes that can serve it.
type BusPins = &'static [(&'static str, &'static [PinMode])];

const I2C_BUS: BusPins = &[("scl", &[PinMode::I2cScl]), ("sda", &[PinMode::I2cSda])];
/// Plain GPIO is accepted where firmware may bit-bang the line.
const SPI_BUS: BusPins = &[
    ("sck", &[PinMode::SpiSck, PinMode::GpioOut]),
    ("mosi", &[PinMode::SpiMosi, PinMode::GpioOut]),
    ("miso", &[PinMode::SpiMiso, PinMode::GpioIn]),
    ("cs", &[PinMode::SpiCs, PinMode::GpioOut]),
    ("dc", &[PinMode::GpioOut]),
    ("res", &[PinMode::GpioOut]),
];

const DATA_LINE: &[PinMode] = &[PinMode::GpioOut];
const MULTIPLEXER: BusPins = &[
    ("common", &[PinMode::Adc, PinMode::GpioIn]),
    ("a", DATA_LINE),
    ("b", DATA_LINE),
    ("c", DATA_LINE),
];
const INPUT_REGISTER: BusPins = &[
    ("q8", &[PinMode::GpioIn]),
    ("clk", DATA_LINE),
    ("latch", DATA_LINE),
];
const OUTPUT_REGISTER: BusPins = &[
    ("ser", DATA_LINE),
    ("srclk", DATA_LINE),
    ("rclk", DATA_LINE),
];
const CHARACTER_DISPLAY: BusPins = &[
    ("rs", DATA_LINE),
    ("en", DATA_LINE),
    ("d4", DATA_LINE),
    ("d5", DATA_LINE),
    ("d6", DATA_LINE),
    ("d7", DATA_LINE),
];

fn bus_pins(part: &PartKind) -> BusPins {
    match part {
        PartKind::Dotstar(_) => SPI_BUS,
        PartKind::I2cSensor(_) | PartKind::Mcp23017(_) => I2C_BUS,
        PartKind::Cd4051(_) => MULTIPLEXER,
        PartKind::Cd4021(_) => INPUT_REGISTER,
        PartKind::Hc595(_) => OUTPUT_REGISTER,
        PartKind::Hd44780(_) => CHARACTER_DISPLAY,
        PartKind::Ssd1306(p) if p.bus == DisplayBus::Spi => SPI_BUS,
        PartKind::SpiDevice(_) => SPI_BUS,
        PartKind::Ssd1306(_) | PartKind::I2cDevice(_) => I2C_BUS,
        _ => &[],
    }
}

fn buses(cx: &mut Context) {
    let board = cx.board;
    for (part, component) in board.board().components.iter().enumerate() {
        let owner = Owner::Part(part);
        let mut peripherals: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        let mut nodes = Vec::new();

        for &(name, modes) in bus_pins(&component.part) {
            let Some(pin) = board.find_pin(owner, name) else {
                continue;
            };
            let Some(net) = board.net_of(owner, pin) else {
                continue;
            };
            for (mcu_pin, _, config) in board.mcu_pins() {
                let Some(config) = config else { continue };
                if board.net_of(Owner::Mcu, mcu_pin) != Some(net) {
                    continue;
                }
                let part_ref = board.pin_ref(owner, pin);
                let mcu_ref = board.pin_ref(Owner::Mcu, mcu_pin);
                if !modes.contains(&config.mode) {
                    let message = format!(
                        "{part_ref} is wired to {mcu_ref}, which is configured as {} instead of {}",
                        config.mode, modes[0]
                    );
                    let node = Circuit::net_node(net);
                    cx.report(Rule::BusMiswired, message, [node], [part_ref, mcu_ref]);
                } else if let Some(function) = assigned_function(board, mcu_pin) {
                    let users = peripherals.entry(&function.peripheral).or_default();
                    users.push(format!("{name} on {}", function.peripheral));
                    nodes.push(Circuit::net_node(net));
                }
            }
        }

        if peripherals.len() > 1 {
            let split: Vec<_> = peripherals.into_values().flatten().collect();
            let message = format!(
                "{} is split across peripherals: {}",
                component.reference,
                split.join(", ")
            );
            cx.report(Rule::BusMiswired, message, nodes, []);
        }
    }
}

fn i2c_addresses(cx: &mut Context) {
    let board = cx.board;
    // Devices share a bus when they share the SDA net.
    let mut users: BTreeMap<(usize, u8), Vec<usize>> = BTreeMap::new();
    for (part, component) in board.board().components.iter().enumerate() {
        let owner = Owner::Part(part);
        if let Some(address) = component.part.i2c_address()
            && let Some(sda) = board.find_pin(owner, "sda")
            && let Some(net) = board.net_of(owner, sda)
        {
            users.entry((net, address)).or_default().push(part);
        }
    }
    for ((net, address), parts) in users.into_iter().filter(|(_, parts)| parts.len() > 1) {
        let names: Vec<_> = parts
            .iter()
            .map(|&p| board.board().components[p].reference.as_str())
            .collect();
        let message = format!("{} share I2C address {address:#04x}", names.join(" and "));
        cx.report(
            Rule::I2cAddressConflict,
            message,
            [Circuit::net_node(net)],
            [],
        );
    }
}

fn dangling_nets(cx: &mut Context) {
    let board = cx.board;
    for (net, definition) in board.board().nets.iter().enumerate() {
        let pins = board.pins_on_net(net);
        // The supply is the other end of a rail.
        let needed = if definition.rail_volts.is_some() {
            1
        } else {
            2
        };
        if pins < needed {
            let message = match pins {
                0 => format!("net {} has no pins", definition.name),
                _ => format!(
                    "net {} connects only {}",
                    definition.name, definition.pins[0]
                ),
            };
            let refs = definition.pins.first().cloned();
            cx.report(Rule::DanglingNet, message, [Circuit::net_node(net)], refs);
        }
    }
}
