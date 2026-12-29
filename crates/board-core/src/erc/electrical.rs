//! Rules about voltages, shorts, floating nodes and supplies.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use super::{Context, Rule};
use crate::circuit::{Circuit, Coupling, ElementKind, Node, Port, PortRole, VoltageRange};
use crate::mcu::{McuPinKind, PinMode};
use crate::parts::PartKind;
use crate::resolve::Owner;

/// Differences smaller than this are rounding, not faults.
const TOLERANCE_VOLTS: f64 = 0.01;
/// Supplies closer than this may be joined.
const SAME_RAIL_VOLTS: f64 = 0.05;
/// Below this a resistor is a wire as far as shorts are concerned.
const SHORT_OHMS: f64 = 1.0;
/// CMOS input-high threshold as a fraction of the supply.
const LOGIC_HIGH_FRACTION: f64 = 0.7;

pub(super) fn check(cx: &mut Context) {
    let shorts = ShortPaths::new(cx.circuit);
    direct_shorts(cx);
    switched_shorts(cx, &shorts);
    leds(cx, &shorts);
    grounds(cx, &shorts);

    let dc = cx.circuit.voltage_ranges(Coupling::Dc);
    let audio = cx.circuit.voltage_ranges(Coupling::Audio);
    signal_voltages(cx, &dc, &audio);
    supplies(cx, &dc);
    floating_inputs(cx);
}

/// How strongly, and to what, a node is driven.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Drive {
    Fixed(f64),
    PushPull,
    TriState,
    OpenDrain,
}

impl Drive {
    /// Which rule is broken when two drives meet with no resistance between them.
    fn conflict(self, other: Drive) -> Option<Rule> {
        use Drive::{Fixed, OpenDrain, TriState};
        match (self, other) {
            (Fixed(a), Fixed(b)) => ((a - b).abs() > SAME_RAIL_VOLTS).then_some(Rule::RailShort),
            (TriState, TriState) | (OpenDrain, OpenDrain) => None,
            // An open-drain output can only pull low, so ground is harmless.
            (OpenDrain, Fixed(v)) | (Fixed(v), OpenDrain) => {
                (v.abs() > SAME_RAIL_VOLTS).then_some(Rule::OutputConflict)
            }
            _ => Some(Rule::OutputConflict),
        }
    }
}

fn port_drive(port: &Port) -> Option<Drive> {
    match port.role {
        PortRole::PushPull | PortRole::AudioOut => Some(Drive::PushPull),
        PortRole::TriState => Some(Drive::TriState),
        PortRole::OpenDrain => Some(Drive::OpenDrain),
        _ => None,
    }
}

/// Every drive on a node with the name of what provides it.
fn drives(circuit: &Circuit, node: Node) -> Vec<(Drive, String)> {
    let fixed = circuit.potentials(node).iter();
    let ports = circuit.ports().iter().filter(|p| p.node == node);
    fixed
        .map(|p| {
            (
                Drive::Fixed(p.volts),
                format!("{} ({} V)", p.source, p.volts),
            )
        })
        .chain(ports.filter_map(|p| Some((port_drive(p)?, p.pin.to_string()))))
        .collect()
}

/// The first pair of drives that cannot be joined, with the broken rule.
fn first_conflict<'a>(
    left: &'a [(Drive, String)],
    right: &'a [(Drive, String)],
) -> Option<(Rule, &'a str, &'a str)> {
    left.iter().find_map(|(a, a_name)| {
        right
            .iter()
            .filter(|(_, b_name)| a_name != b_name)
            .find_map(|(b, b_name)| Some((a.conflict(*b)?, a_name.as_str(), b_name.as_str())))
    })
}

fn drive_pins(cx: &Context, node: Node) -> Vec<crate::schema::PinRef> {
    cx.ports_on(node)
        .filter(|p| {
            port_drive(p).is_some() || matches!(p.role, PortRole::PowerOut | PortRole::Ground)
        })
        .map(|p| p.pin.clone())
        .collect()
}

/// Conflicts between things wired to the same net.
fn direct_shorts(cx: &mut Context) {
    for node in 0..cx.circuit.node_count() {
        let drives = drives(cx.circuit, node);
        // A net can be both a rail short and an output conflict; report each once.
        let mut reported = HashSet::new();
        for (i, first) in drives.iter().enumerate() {
            for second in &drives[i + 1..] {
                let pair = (std::slice::from_ref(first), std::slice::from_ref(second));
                let Some((rule, a, b)) = first_conflict(pair.0, pair.1) else {
                    continue;
                };
                if reported.insert(rule) {
                    let what = match rule {
                        Rule::RailShort => "shorts",
                        _ => "ties together",
                    };
                    let message = format!("{} {what} {a} and {b}", cx.describe_node(node));
                    let pins = drive_pins(cx, node);
                    cx.report(rule, message, [node], pins);
                }
            }
        }
    }
}

/// Conflicts that appear when a switch closes or a pot reaches an end stop.
fn switched_shorts(cx: &mut Context, shorts: &ShortPaths) {
    let circuit = cx.circuit;
    let all_drives: Vec<_> = (0..circuit.node_count())
        .map(|n| drives(circuit, n))
        .collect();
    for start in 0..circuit.node_count() {
        if all_drives[start].is_empty() {
            continue;
        }
        let reached = shorts.from(start, |node| !all_drives[node].is_empty());
        for (end, path) in reached {
            // Each path is found from both ends.
            if end <= start {
                continue;
            }
            let conflict = first_conflict(&all_drives[start], &all_drives[end]);
            if let Some((rule, a, b)) = conflict {
                let message = format!(
                    "{a} is connected to {b} without resistance through {}",
                    path.join(", ")
                );
                let mut pins = drive_pins(cx, start);
                pins.extend(drive_pins(cx, end));
                cx.report(rule, message, [start, end], pins);
            }
        }
    }
}

fn leds(cx: &mut Context, shorts: &ShortPaths) {
    let circuit = cx.circuit;
    let logic_volts = cx.board.profile().logic_volts();
    // Highest and lowest voltage a node can be tied to with no resistance.
    let extremes = |node: Node| {
        let driven = |n: Node| !drives(circuit, n).is_empty();
        let mut nodes: Vec<_> = shorts
            .from(node, driven)
            .into_iter()
            .map(|(n, _)| n)
            .collect();
        nodes.push(node);
        let mut high = None::<f64>;
        let mut low = None::<f64>;
        for (drive, _) in nodes.into_iter().flat_map(|n| drives(circuit, n)) {
            let (h, l) = match drive {
                Drive::Fixed(v) => (Some(v), v),
                Drive::PushPull | Drive::TriState => (Some(logic_volts), 0.0),
                Drive::OpenDrain => (None, 0.0),
            };
            high = high.into_iter().chain(h).reduce(f64::max);
            low = Some(low.map_or(l, |low| low.min(l)));
        }
        (high, low)
    };

    let mut found = Vec::new();
    for element in circuit.elements() {
        let ElementKind::Diode {
            anode,
            cathode,
            forward_volts,
        } = element.kind
        else {
            continue;
        };
        if let (Some(high), Some(low)) = (extremes(anode).0, extremes(cathode).1)
            && anode != cathode
            && high - low > forward_volts
        {
            found.push((element.label.clone(), anode, cathode, high - low));
        }
    }
    for (label, anode, cathode, volts) in found {
        let message = format!(
            "{label} can have {volts:.1} V across it with no series resistor; add one to limit the current"
        );
        cx.report(Rule::LedWithoutResistor, message, [anode, cathode], []);
    }
}

fn grounds(cx: &mut Context, shorts: &ShortPaths) {
    let profile = cx.board.profile().clone();
    let mcu_node = |cx: &Context, name: &str| {
        let index = profile.find_pin(name).expect("profile ties name real pins");
        cx.circuit
            .ports()
            .iter()
            .find(|p| p.owner == Owner::Mcu && p.index == index)
            .map(|p| (p.node, p.pin.clone()))
            .expect("every MCU pin has a port")
    };

    for &(a, b) in profile.required_ties() {
        let (node_a, pin_a) = mcu_node(cx, a);
        let (node_b, pin_b) = mcu_node(cx, b);
        if !shorts.permanently_joined(node_a, node_b) {
            let message = format!("{pin_a} and {pin_b} must be connected to each other");
            cx.report(
                Rule::GroundsNotJoined,
                message,
                [node_a, node_b],
                [pin_a, pin_b],
            );
        }
    }

    let grounds: Vec<Node> = profile
        .pins()
        .iter()
        .filter(|p| p.kind == McuPinKind::Ground)
        .map(|p| mcu_node(cx, &p.name).0)
        .collect();
    for net in 0..cx.board.board().nets.len() {
        let node = Circuit::net_node(net);
        let is_ground_rail = cx.board.board().nets[net].rail_volts == Some(0.0);
        if is_ground_rail && !grounds.iter().any(|&g| shorts.permanently_joined(g, node)) {
            let message = format!(
                "ground rail {} is not connected to a ground pin of {}",
                cx.board.board().nets[net].name,
                cx.board.board().mcu.reference
            );
            cx.report(Rule::GroundsNotJoined, message, [node], []);
        }
    }
}

fn signal_voltages(cx: &mut Context, dc: &[VoltageRange], audio: &[VoltageRange]) {
    let circuit = cx.circuit;
    for port in circuit.ports() {
        let (Some((min, max)), Some(_)) = (port.limits, port.net) else {
            continue;
        };
        let range = match port.role {
            PortRole::AudioIn => &audio[port.node],
            _ => &dc[port.node],
        };
        let detail = |state: &[(usize, f64)]| match (range.estimated, state) {
            (true, _) => " (upper bound; this part of the circuit is too large to search)".into(),
            (false, []) => String::new(),
            (false, _) => format!(" with {}", circuit.describe(state)),
        };

        if range.max > max + TOLERANCE_VOLTS {
            let tolerated = cx.options.allow_five_volt_digital_inputs
                && range.max <= 5.0 + TOLERANCE_VOLTS
                && is_five_volt_digital_input(cx, port);
            let rule = if tolerated {
                Rule::FiveVoltInput
            } else {
                Rule::Overvoltage
            };
            let message = format!(
                "{} can reach {:.2} V, above its {max} V limit{}",
                port.pin,
                range.max,
                detail(&range.max_at)
            );
            cx.report(rule, message, [port.node], [port.pin.clone()]);
        }
        if range.min < min - TOLERANCE_VOLTS {
            let message = format!(
                "{} can reach {:.2} V, below its {min} V limit{}",
                port.pin,
                range.min,
                detail(&range.min_at)
            );
            cx.report(
                Rule::NegativeVoltage,
                message,
                [port.node],
                [port.pin.clone()],
            );
        }
    }
}

fn is_five_volt_digital_input(cx: &Context, port: &Port) -> bool {
    if port.owner != Owner::Mcu {
        return false;
    }
    let config = cx.board.mcu_config(port.index);
    // The internal pulls connect to the 3.3 V supply, which defeats the tolerance.
    let digital = config.is_some_and(|c| {
        matches!(c.mode, PinMode::GpioIn | PinMode::UartRx | PinMode::SpiMiso) && c.pull.is_none()
    });
    let kind = cx.board.profile().pins()[port.index].kind;
    digital
        && matches!(
            kind,
            McuPinKind::Io {
                five_volt_tolerant: true,
                ..
            }
        )
}

fn supplies(cx: &mut Context, dc: &[VoltageRange]) {
    let circuit = cx.circuit;
    for port in circuit.ports() {
        let range = &dc[port.node];
        match port.role {
            PortRole::PowerIn {
                min_volts,
                max_volts,
            } => {
                // An MCU module can run from USB, so its supply pin is optional.
                if port.net.is_none() && port.owner == Owner::Mcu {
                    continue;
                }
                let (rule, problem) = if port.net.is_none() {
                    (Rule::UnpoweredPart, "is not connected".to_owned())
                } else if range.max.abs() < TOLERANCE_VOLTS && range.min.abs() < TOLERANCE_VOLTS {
                    (
                        Rule::UnpoweredPart,
                        "is not connected to a supply".to_owned(),
                    )
                } else if range.max > max_volts + TOLERANCE_VOLTS {
                    (Rule::SupplyOutOfRange, format!("gets {:.2} V", range.max))
                } else if range.max < min_volts - TOLERANCE_VOLTS {
                    (
                        Rule::SupplyOutOfRange,
                        format!("gets only {:.2} V", range.max),
                    )
                } else if range.min < -TOLERANCE_VOLTS {
                    (
                        Rule::SupplyOutOfRange,
                        format!("can get {:.2} V", range.min),
                    )
                } else {
                    continue;
                };
                let message = format!(
                    "{} {problem}; it needs {min_volts} V to {max_volts} V",
                    port.pin
                );
                cx.report(rule, message, [port.node], [port.pin.clone()]);
            }
            PortRole::Ground if port.owner != Owner::Mcu => {
                let grounded = circuit
                    .fixed_volts(port.node)
                    .is_some_and(|v| v.abs() < TOLERANCE_VOLTS);
                if !grounded {
                    let message = format!("{} must be connected to ground", port.pin);
                    cx.report(
                        Rule::UnpoweredPart,
                        message,
                        [port.node],
                        [port.pin.clone()],
                    );
                }
            }
            _ => {}
        }
    }
}

/// Whether a switch with two positions connects a pin to one supply or the other.
fn is_held_by_toggle(cx: &Context, port: &Port) -> bool {
    let parts = cx.board.board().components.iter().enumerate();
    let mut toggles = parts.filter(|(_, part)| match &part.part {
        PartKind::ToggleSwitch(p) => p.positions == 2,
        _ => false,
    });
    toggles.any(|(index, _)| {
        // The pins are `a`, `common` and `b`.
        let net = |pin| cx.board.net_of(Owner::Part(index), pin);
        let is_supply = |pin| {
            let node = net(pin).map(Circuit::net_node);
            node.is_some_and(|node| cx.circuit.fixed_volts(node).is_some())
        };
        port.net.is_some() && net(1) == port.net && is_supply(0) && is_supply(2)
    })
}

fn floating_inputs(cx: &mut Context) {
    let circuit = cx.circuit;
    let idle = circuit.idle_drive();
    let pullup_volts = LOGIC_HIGH_FRACTION * cx.board.profile().logic_volts();
    // One open-drain net with several devices is one missing pull-up.
    let mut open_drain: BTreeMap<Node, Vec<&Port>> = BTreeMap::new();

    for port in circuit.ports() {
        let drive = &idle[port.node];
        // The firmware can make an expander's pin drive the net.
        let mut others = circuit.ports().iter().filter(|p| p.node == port.node);
        if others.any(|p| p.role == PortRole::Bidirectional) || is_held_by_toggle(cx, port) {
            continue;
        }
        match port.role {
            PortRole::OpenDrain => open_drain.entry(port.node).or_default().push(port),
            PortRole::DigitalIn | PortRole::AnalogIn if !drive.is_defined() => {
                let reason = if port.net.is_none() {
                    "is an input but is not connected".to_owned()
                } else if !drive.switches.is_empty() {
                    let mut message = format!(
                        "floats while {} is open; add a pull resistor",
                        drive.switches.join(", ")
                    );
                    if port.owner == Owner::Mcu && port.role == PortRole::DigitalIn {
                        message.push_str(" or enable the internal one");
                    }
                    message
                } else if !drive.capacitors.is_empty() {
                    format!(
                        "is only connected through {}, which blocks DC",
                        drive.capacitors.join(", ")
                    )
                } else {
                    "is an input but nothing drives it".to_owned()
                };
                let message = format!("{} {reason}", port.pin);
                cx.report(
                    Rule::FloatingInput,
                    message,
                    [port.node],
                    [port.pin.clone()],
                );
            }
            _ => {}
        }
    }

    for (node, ports) in open_drain {
        let pulled_up = idle[node].potentials.iter().any(|&v| v >= pullup_volts);
        if !pulled_up {
            let pins: Vec<_> = ports.iter().map(|p| p.pin.clone()).collect();
            let names: Vec<_> = pins.iter().map(ToString::to_string).collect();
            let message = format!(
                "{} can only pull low; add a pull-up resistor (4.7k to 3.3 V is typical)",
                names.join(" and ")
            );
            cx.report(Rule::MissingPullup, message, [node], pins);
        }
    }
}

/// Connections that can have no resistance in some state of the board.
struct ShortPaths {
    edges: Vec<Edge>,
    by_node: HashMap<Node, Vec<usize>>,
}

struct Edge {
    element: usize,
    a: Node,
    b: Node,
    /// Always conducts, rather than only in one state.
    permanent: bool,
    label: String,
}

impl ShortPaths {
    fn new(circuit: &Circuit) -> Self {
        let mut edges = Vec::new();
        let elements = circuit.elements();
        for (index, e) in elements.iter().enumerate() {
            // The two sides of a toggle switch are never closed at the same time, like
            // the halves of a pot.
            let first_side = e
                .label
                .strip_suffix(" (b)")
                .map(|part| format!("{part} (a)"));
            let other = index.checked_sub(1).filter(|_| first_side.is_some());
            let other = other.filter(|&i| Some(&elements[i].label) == first_side.as_ref());
            let element = other.unwrap_or(index);
            let mut edge = |a, b, permanent, label| {
                edges.push(Edge {
                    element,
                    a,
                    b,
                    permanent,
                    label,
                });
            };
            match e.kind {
                ElementKind::Resistor { a, b, ohms } if ohms < SHORT_OHMS => {
                    edge(a, b, true, e.label.clone());
                }
                ElementKind::Switch { a, b, .. } => {
                    edge(a, b, false, format!("{} closed", e.label))
                }
                ElementKind::Pot { a, wiper, b, .. } => {
                    edge(a, wiper, false, format!("{} at 0%", e.label));
                    edge(wiper, b, false, format!("{} at 100%", e.label));
                }
                _ => {}
            }
        }
        let mut by_node: HashMap<Node, Vec<usize>> = HashMap::new();
        for (i, edge) in edges.iter().enumerate() {
            by_node.entry(edge.a).or_default().push(i);
            by_node.entry(edge.b).or_default().push(i);
        }
        Self { edges, by_node }
    }

    /// Nodes that can be shorted to `start`, each with the parts on the way.
    /// The search does not continue past nodes for which `stop` is true.
    ///
    /// The two halves of a pot are never short at the same time. On a simple
    /// path they can only be used back to back, so remembering the element a
    /// node was entered through is enough to rule that out.
    fn from(&self, start: Node, stop: impl Fn(Node) -> bool) -> Vec<(Node, Vec<String>)> {
        type State = (Node, Option<usize>);
        let mut came_from: HashMap<State, (State, usize)> = HashMap::new();
        let mut seen: HashSet<State> = HashSet::from([(start, None)]);
        let mut queue = VecDeque::from([(start, None)]);
        let mut reached = Vec::new();
        let mut reached_nodes = HashSet::from([start]);

        while let Some(state) = queue.pop_front() {
            let (node, entered_through) = state;
            for &i in self.by_node.get(&node).into_iter().flatten() {
                let edge = &self.edges[i];
                let next = if edge.a == node { edge.b } else { edge.a };
                let next_state = (next, Some(edge.element));
                if Some(edge.element) == entered_through || !seen.insert(next_state) {
                    continue;
                }
                came_from.insert(next_state, (state, i));
                if reached_nodes.insert(next) {
                    let mut path = Vec::new();
                    let mut at = next_state;
                    while let Some(&(previous, edge)) = came_from.get(&at) {
                        path.push(self.edges[edge].label.clone());
                        at = previous;
                    }
                    path.reverse();
                    reached.push((next, path));
                }
                if !stop(next) {
                    queue.push_back(next_state);
                }
            }
        }
        reached
    }

    fn permanently_joined(&self, a: Node, b: Node) -> bool {
        let mut seen = HashSet::from([a]);
        let mut queue = vec![a];
        while let Some(node) = queue.pop() {
            if node == b {
                return true;
            }
            for &i in self.by_node.get(&node).into_iter().flatten() {
                let edge = &self.edges[i];
                let next = if edge.a == node { edge.b } else { edge.a };
                if edge.permanent && seen.insert(next) {
                    queue.push(next);
                }
            }
        }
        false
    }
}
