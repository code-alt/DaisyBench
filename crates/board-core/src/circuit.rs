//! A small resistive model of the board.
//!
//! Parts are lowered to resistors, potentiometers, switches, constant-drop
//! diodes and voltage sources with a series resistance. That is enough to find
//! the voltage at every pin for any knob position. It is deliberately not a
//! circuit simulator: there are no reactive elements and no time steps.

use std::collections::HashMap;

use crate::mcu::{McuPinKind, PinMode};
use crate::parts::{DisplayBus, GenericRole, JackDirection, LedCommon, PartKind, RgbLed};
use crate::resolve::{Owner, ResolvedBoard};
use crate::schema::{PinConfig, PinRef, Pull};

/// Index of a point in the circuit that is at a single voltage.
pub type Node = usize;

/// The 0 V reference every voltage is measured against.
pub const REFERENCE: Node = 0;

/// Stand-in for "zero" resistance, which would make the equations singular.
const MIN_OHMS: f64 = 0.01;
const SWITCH_OHMS: f64 = 0.1;
const DIODE_ON_OHMS: f64 = 1.0;
/// Residual track resistance at the end of a potentiometer's travel.
const POT_END_FRACTION: f64 = 1e-3;
/// Leakage to the reference that gives unconnected nodes a defined voltage.
const LEAK_SIEMENS: f64 = 1e-10;
const MCU_OUTPUT_OHMS: f64 = 50.0;
const AUDIO_OUTPUT_OHMS: f64 = 100.0;
const MUX_OHMS: f64 = 100.0;
/// Combinations of knob, switch and source states tried per isolated section.
const MAX_COMBINATIONS: usize = 4096;

#[derive(Debug, Clone, PartialEq)]
pub struct Element {
    /// How reports refer to it, e.g. `RV1` or `ENC1 (a-c)`.
    pub label: String,
    pub kind: ElementKind,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ElementKind {
    Resistor {
        a: Node,
        b: Node,
        ohms: f64,
    },
    Pot {
        a: Node,
        wiper: Node,
        b: Node,
        ohms: f64,
    },
    Switch {
        a: Node,
        b: Node,
        normally_closed: bool,
    },
    Diode {
        anode: Node,
        cathode: Node,
        forward_volts: f64,
    },
    Capacitor {
        a: Node,
        b: Node,
    },
    Source {
        pos: Node,
        neg: Node,
        min_volts: f64,
        max_volts: f64,
        ohms: f64,
    },
}

impl ElementKind {
    /// Settings, from 0 to 1, tried when searching for the worst case.
    ///
    /// A pot is also tried at mid-travel, because a wiper that is pulled
    /// towards a third voltage can peak there.
    fn settings(self) -> &'static [f64] {
        match self {
            ElementKind::Pot { .. } => &[0.0, 0.5, 1.0],
            ElementKind::Switch { .. } | ElementKind::Source { .. } => &[0.0, 1.0],
            _ => &[0.0],
        }
    }

    fn nodes(self) -> Vec<Node> {
        match self {
            ElementKind::Resistor { a, b, .. }
            | ElementKind::Switch { a, b, .. }
            | ElementKind::Capacitor { a, b } => vec![a, b],
            ElementKind::Pot { a, wiper, b, .. } => vec![a, wiper, b],
            ElementKind::Diode { anode, cathode, .. } => vec![anode, cathode],
            ElementKind::Source { pos, neg, .. } => vec![pos, neg],
        }
    }
}

/// What a pin does electrically.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PortRole {
    PowerIn {
        min_volts: f64,
        max_volts: f64,
    },
    PowerOut,
    Ground,
    /// Always drives its net high or low.
    PushPull,
    /// Drives its net only while selected, like SPI MISO.
    TriState,
    /// Pulls low or lets go; needs a pull-up.
    OpenDrain,
    /// The firmware decides whether it is an input or an output, with a pull-up of
    /// its own.
    Bidirectional,
    DigitalIn,
    AnalogIn,
    AudioIn,
    AudioOut,
    /// An MCU pin the board says nothing about.
    Unconfigured,
    Passive,
}

/// A pin and its place in the circuit.
#[derive(Debug, Clone, PartialEq)]
pub struct Port {
    pub pin: PinRef,
    pub owner: Owner,
    pub index: usize,
    pub node: Node,
    pub net: Option<usize>,
    pub role: PortRole,
    /// Voltages the pin may be exposed to.
    pub limits: Option<(f64, f64)>,
}

/// A node held at a known voltage.
#[derive(Debug, Clone, PartialEq)]
pub struct Potential {
    pub volts: f64,
    pub source: String,
}

/// Whether capacitors block (DC) or pass (audio frequencies) current.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Coupling {
    Dc,
    Audio,
}

/// Extremes of a node's voltage over every knob, switch and source state.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct VoltageRange {
    pub min: f64,
    pub max: f64,
    /// Element settings that produce `min` and `max`.
    pub min_at: Vec<(usize, f64)>,
    pub max_at: Vec<(usize, f64)>,
    /// The section was too large to search, so these are outer bounds.
    pub estimated: bool,
}

/// How a node gets its voltage while every switch is open.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct IdleDrive {
    /// Fixed voltages reachable through resistors.
    pub potentials: Vec<f64>,
    /// An output or external source is attached.
    pub driven: bool,
    /// Switches that would connect the node to something when closed.
    pub switches: Vec<String>,
    pub capacitors: Vec<String>,
}

impl IdleDrive {
    pub fn is_defined(&self) -> bool {
        self.driven || !self.potentials.is_empty()
    }
}

#[derive(Debug, Clone)]
pub struct Circuit {
    node_count: usize,
    elements: Vec<Element>,
    ports: Vec<Port>,
    potentials: Vec<Vec<Potential>>,
}

impl Circuit {
    pub fn new(board: &ResolvedBoard) -> Self {
        Builder::new(board).build()
    }

    pub fn elements(&self) -> &[Element] {
        &self.elements
    }

    pub fn ports(&self) -> &[Port] {
        &self.ports
    }

    pub fn node_count(&self) -> usize {
        self.node_count
    }

    /// Node of a net in `board.nets`.
    pub fn net_node(net: usize) -> Node {
        net + 1
    }

    /// Every fixed voltage tied to a node. More than one distinct value is a short.
    pub fn potentials(&self, node: Node) -> &[Potential] {
        &self.potentials[node]
    }

    /// The voltage a node is held at. For a shorted node this is the value
    /// furthest from zero, so that damage is over- rather than under-reported.
    pub fn fixed_volts(&self, node: Node) -> Option<f64> {
        self.potentials[node]
            .iter()
            .map(|p| p.volts)
            .max_by(|a, b| a.abs().total_cmp(&b.abs()))
    }

    /// One setting per element: pots centred, switches released, sources at
    /// the bottom of their range.
    pub fn idle_settings(&self) -> Vec<f64> {
        self.elements
            .iter()
            .map(|e| match e.kind {
                ElementKind::Pot { .. } => 0.5,
                ElementKind::Switch {
                    normally_closed, ..
                } => f64::from(u8::from(normally_closed)),
                // As close to 0 V as it gets: audio swings both ways.
                ElementKind::Source {
                    min_volts,
                    max_volts,
                    ..
                } if max_volts > min_volts => {
                    (-min_volts / (max_volts - min_volts)).clamp(0.0, 1.0)
                }
                _ => 0.0,
            })
            .collect()
    }

    /// Voltage at every node for one set of element settings.
    ///
    /// `settings` has one entry per element, from 0 to 1: pot position (0 puts
    /// the wiper at `a`), switch open/closed, or position within a source's
    /// voltage range. Entries for other elements are ignored.
    ///
    /// # Panics
    ///
    /// Panics if `settings` does not have one entry per element.
    pub fn voltages(&self, settings: &[f64], coupling: Coupling) -> Vec<f64> {
        assert_eq!(settings.len(), self.elements.len());
        let mut volts = self.fixed_voltages();
        for section in self.sections(coupling) {
            self.solve(&section, settings, coupling, &mut volts);
        }
        volts
    }

    /// Voltage extremes of every node.
    pub fn voltage_ranges(&self, coupling: Coupling) -> Vec<VoltageRange> {
        let mut volts = self.fixed_voltages();
        let mut ranges: Vec<_> = volts
            .iter()
            .map(|&v| VoltageRange {
                min: v,
                max: v,
                ..Default::default()
            })
            .collect();

        for section in self.sections(coupling) {
            let variable: Vec<usize> = section
                .elements
                .iter()
                .copied()
                .filter(|&e| self.elements[e].kind.settings().len() > 1)
                .collect();
            let combinations = variable.iter().try_fold(1usize, |n, &e| {
                n.checked_mul(self.elements[e].kind.settings().len())
                    .filter(|&n| n <= MAX_COMBINATIONS)
            });
            let Some(combinations) = combinations else {
                let (min, max) = self.outer_bounds(&section);
                for &node in &section.nodes {
                    ranges[node] = VoltageRange {
                        min,
                        max,
                        estimated: true,
                        ..Default::default()
                    };
                }
                continue;
            };

            let mut settings = self.idle_settings();
            for combination in 0..combinations {
                let mut rest = combination;
                for &e in &variable {
                    let options = self.elements[e].kind.settings();
                    settings[e] = options[rest % options.len()];
                    rest /= options.len();
                }
                self.solve(&section, &settings, coupling, &mut volts);
                let state = || variable.iter().map(|&e| (e, settings[e])).collect();
                for &node in &section.nodes {
                    let range = &mut ranges[node];
                    if combination == 0 || volts[node] < range.min {
                        range.min = volts[node];
                        range.min_at = state();
                    }
                    if combination == 0 || volts[node] > range.max {
                        range.max = volts[node];
                        range.max_at = state();
                    }
                }
            }
        }
        ranges
    }

    /// Describes element settings, e.g. `RV1 at 100%, SW1 closed`.
    pub fn describe(&self, state: &[(usize, f64)]) -> String {
        let parts: Vec<_> = state
            .iter()
            .map(|&(e, setting)| {
                let Element { label, kind } = &self.elements[e];
                match *kind {
                    ElementKind::Pot { .. } => format!("{label} at {:.0}%", setting * 100.0),
                    ElementKind::Switch { .. } if setting > 0.5 => format!("{label} closed"),
                    ElementKind::Switch { .. } => format!("{label} open"),
                    ElementKind::Source {
                        min_volts,
                        max_volts,
                        ..
                    } => {
                        let volts = min_volts + setting * (max_volts - min_volts);
                        format!("{label} at {volts:.2} V")
                    }
                    _ => label.clone(),
                }
            })
            .collect();
        parts.join(", ")
    }

    /// What defines each node's voltage when no switch is closed.
    pub fn idle_drive(&self) -> Vec<IdleDrive> {
        let mut groups = Groups::new(self.node_count);
        let is_fixed = |n: Node| self.fixed_volts(n).is_some();
        for element in &self.elements {
            if matches!(
                element.kind,
                ElementKind::Resistor { .. } | ElementKind::Pot { .. }
            ) {
                let nodes = element.kind.nodes();
                let mut free = nodes.into_iter().filter(|&n| !is_fixed(n));
                if let Some(first) = free.next() {
                    free.for_each(|n| groups.join(first, n));
                }
            }
        }

        let mut drives: Vec<_> = (0..self.node_count)
            .map(|node| IdleDrive {
                potentials: self.fixed_volts(node).into_iter().collect(),
                ..Default::default()
            })
            .collect();
        for element in &self.elements {
            let nodes = element.kind.nodes();
            for &node in nodes.iter().filter(|&&n| !is_fixed(n)) {
                let drive = &mut drives[groups.find(node)];
                match element.kind {
                    ElementKind::Resistor { .. } | ElementKind::Pot { .. } => drive
                        .potentials
                        .extend(nodes.iter().filter_map(|&n| self.fixed_volts(n))),
                    ElementKind::Source { pos, .. } => drive.driven |= node == pos,
                    ElementKind::Switch { .. } => drive.switches.push(element.label.clone()),
                    ElementKind::Capacitor { .. } => drive.capacitors.push(element.label.clone()),
                    ElementKind::Diode { .. } => {}
                }
            }
        }
        (0..self.node_count)
            .map(|node| drives[groups.find(node)].clone())
            .collect()
    }

    fn fixed_voltages(&self) -> Vec<f64> {
        (0..self.node_count)
            .map(|n| self.fixed_volts(n).unwrap_or(0.0))
            .collect()
    }

    /// Groups of free nodes that can influence each other. Splitting at fixed
    /// nodes keeps both the matrices and the number of combinations small.
    fn sections(&self, coupling: Coupling) -> Vec<Section> {
        let mut groups = Groups::new(self.node_count);
        let free_nodes = |element: &Element| -> Vec<Node> {
            if matches!(element.kind, ElementKind::Capacitor { .. }) && coupling == Coupling::Dc {
                return Vec::new();
            }
            let mut nodes = element.kind.nodes();
            nodes.retain(|&n| self.fixed_volts(n).is_none());
            nodes
        };
        for element in &self.elements {
            for pair in free_nodes(element).windows(2) {
                groups.join(pair[0], pair[1]);
            }
        }

        let mut sections: HashMap<Node, Section> = HashMap::new();
        for node in (0..self.node_count).filter(|&n| self.fixed_volts(n).is_none()) {
            let root = groups.find(node);
            sections.entry(root).or_default().nodes.push(node);
        }
        for (i, element) in self.elements.iter().enumerate() {
            if let Some(&node) = free_nodes(element).first() {
                let root = groups.find(node);
                sections.entry(root).or_default().elements.push(i);
            }
        }
        sections.into_values().collect()
    }

    /// No passive network can exceed the voltages feeding it.
    fn outer_bounds(&self, section: &Section) -> (f64, f64) {
        let mut min = 0.0_f64;
        let mut max = 0.0_f64;
        for &e in &section.elements {
            let kind = self.elements[e].kind;
            for volts in kind.nodes().into_iter().filter_map(|n| self.fixed_volts(n)) {
                min = min.min(volts);
                max = max.max(volts);
            }
            if let ElementKind::Source {
                min_volts,
                max_volts,
                ..
            } = kind
            {
                min = min.min(min_volts);
                max = max.max(max_volts);
            }
        }
        (min, max)
    }

    /// Solves one section, writing its node voltages into `volts`.
    fn solve(&self, section: &Section, settings: &[f64], coupling: Coupling, volts: &mut [f64]) {
        let diodes: Vec<_> = section
            .elements
            .iter()
            .filter_map(|&e| match self.elements[e].kind {
                ElementKind::Diode {
                    anode,
                    cathode,
                    forward_volts,
                } => Some((anode, cathode, forward_volts)),
                _ => None,
            })
            .collect();
        let branches: Vec<_> = section
            .elements
            .iter()
            .flat_map(|&e| self.branches(e, settings[e], coupling))
            .collect();

        // Guess which diodes conduct, solve, and correct the guess until it holds.
        let mut conducting = vec![false; diodes.len()];
        for _ in 0..=2 * diodes.len() {
            let on = diodes.iter().zip(&conducting).filter(|(_, on)| **on);
            let diode_branches = on.map(|(&(anode, cathode, emf), _)| Branch {
                from: anode,
                to: cathode,
                ohms: DIODE_ON_OHMS,
                emf,
            });
            let all: Vec<_> = branches.iter().copied().chain(diode_branches).collect();
            solve_linear(&section.nodes, &all, volts);

            let next: Vec<_> = diodes
                .iter()
                .map(|&(anode, cathode, forward)| volts[anode] - volts[cathode] > forward)
                .collect();
            if next == conducting {
                break;
            }
            conducting = next;
        }
    }

    fn branches(&self, element: usize, setting: f64, coupling: Coupling) -> Vec<Branch> {
        let resistor = |from, to, ohms: f64| Branch {
            from,
            to,
            ohms: ohms.max(MIN_OHMS),
            emf: 0.0,
        };
        match self.elements[element].kind {
            ElementKind::Resistor { a, b, ohms } => vec![resistor(a, b, ohms)],
            ElementKind::Pot { a, wiper, b, ohms } => {
                let position = setting.clamp(POT_END_FRACTION, 1.0 - POT_END_FRACTION);
                vec![
                    resistor(a, wiper, ohms * position),
                    resistor(wiper, b, ohms * (1.0 - position)),
                ]
            }
            ElementKind::Switch { a, b, .. } if setting > 0.5 => vec![resistor(a, b, SWITCH_OHMS)],
            ElementKind::Capacitor { a, b } if coupling == Coupling::Audio => {
                vec![resistor(a, b, MIN_OHMS)]
            }
            ElementKind::Source {
                pos,
                neg,
                min_volts,
                max_volts,
                ohms,
            } => vec![Branch {
                emf: min_volts + setting.clamp(0.0, 1.0) * (max_volts - min_volts),
                ..resistor(pos, neg, ohms)
            }],
            ElementKind::Switch { .. } | ElementKind::Capacitor { .. } => Vec::new(),
            // Handled by the caller, since whether it conducts depends on the result.
            ElementKind::Diode { .. } => Vec::new(),
        }
    }
}

/// A circuit whose settings change over time. Only the parts of it that a change
/// can affect are solved again.
#[derive(Debug, Clone)]
pub struct LiveCircuit {
    circuit: Circuit,
    coupling: Coupling,
    sections: Vec<Section>,
    /// Section of each element, if it touches any node without a fixed voltage.
    section_of: Vec<Option<usize>>,
    stale: Vec<bool>,
    settings: Vec<f64>,
    volts: Vec<f64>,
}

impl LiveCircuit {
    /// Starts out with [`Circuit::idle_settings`].
    ///
    /// Every open-drain pin gets a switch to ground, labelled like the pin and
    /// open for now. The rule checker has rules of its own for such pins. A
    /// bidirectional pin gets switches labelled `high`, `low` and `pull-up`.
    pub fn new(mut circuit: Circuit, coupling: Coupling) -> Self {
        let open_drains = circuit
            .ports
            .iter()
            .filter(|p| p.role == PortRole::OpenDrain);
        circuit.elements.extend(open_drains.map(|port| Element {
            label: port.pin.to_string(),
            kind: ElementKind::Switch {
                a: port.node,
                b: REFERENCE,
                normally_closed: false,
            },
        }));

        circuit.add_expander_drivers();

        let sections = circuit.sections(coupling);
        let mut section_of = vec![None; circuit.elements.len()];
        for (index, section) in sections.iter().enumerate() {
            for &element in &section.elements {
                section_of[element] = Some(index);
            }
        }
        let mut live = Self {
            coupling,
            section_of,
            stale: vec![true; sections.len()],
            sections,
            settings: circuit.idle_settings(),
            volts: circuit.fixed_voltages(),
            circuit,
        };
        live.update();
        live
    }

    pub fn circuit(&self) -> &Circuit {
        &self.circuit
    }

    /// Changes one element. See [`Circuit::voltages`] for the meaning of settings.
    pub fn set(&mut self, element: usize, setting: f64) {
        if self.settings[element] != setting {
            self.settings[element] = setting;
            if let Some(section) = self.section_of[element] {
                self.stale[section] = true;
            }
        }
    }

    pub fn setting(&self, element: usize) -> f64 {
        self.settings[element]
    }

    /// Brings the voltages up to date.
    pub fn update(&mut self) {
        for (section, stale) in self.sections.iter().zip(&mut self.stale) {
            if std::mem::take(stale) {
                let volts = &mut self.volts;
                self.circuit
                    .solve(section, &self.settings, self.coupling, volts);
            }
        }
    }

    /// Voltage of a node as of the last [`update`](Self::update).
    pub fn volts(&self, node: Node) -> f64 {
        self.volts[node]
    }

    /// Current through a diode in amperes, or 0 for any other element.
    pub fn diode_current(&self, element: usize) -> f64 {
        match self.circuit.elements[element].kind {
            ElementKind::Diode {
                anode,
                cathode,
                forward_volts,
            } => {
                let excess = self.volts[anode] - self.volts[cathode] - forward_volts;
                (excess / DIODE_ON_OHMS).max(0.0)
            }
            _ => 0.0,
        }
    }

    /// Elements whose settings can influence `element`, including itself.
    pub fn related(&self, element: usize) -> &[usize] {
        self.section_of[element].map_or(&[], |s| &self.sections[s].elements)
    }
}

impl Circuit {
    fn add_expander_drivers(&mut self) {
        /// The internal pull-ups of an MCP23017.
        const PULL_UP_OHMS: f64 = 100_000.0;
        let ports = self.ports.clone();
        for port in ports.iter().filter(|p| p.role == PortRole::Bidirectional) {
            let is_supply =
                |p: &&Port| p.owner == port.owner && matches!(p.role, PortRole::PowerIn { .. });
            let supply = ports.iter().find(is_supply).map_or(REFERENCE, |p| p.node);
            let inside = self.node_count;
            self.node_count += 1;
            self.potentials.push(Vec::new());
            let switch = |name: &str, a, b| Element {
                label: format!("{} {name}", port.pin),
                kind: ElementKind::Switch {
                    a,
                    b,
                    normally_closed: false,
                },
            };
            self.elements.extend([
                switch("high", supply, port.node),
                switch("low", port.node, REFERENCE),
                switch("pull-up", supply, inside),
                Element {
                    label: format!("{} resistor", port.pin),
                    kind: ElementKind::Resistor {
                        a: inside,
                        b: port.node,
                        ohms: PULL_UP_OHMS,
                    },
                },
            ]);
        }
    }
}

#[derive(Debug, Clone, Default)]
struct Section {
    nodes: Vec<Node>,
    elements: Vec<usize>,
}

/// A resistance in series with a voltage that lifts `from` above `to`.
#[derive(Debug, Clone, Copy)]
struct Branch {
    from: Node,
    to: Node,
    ohms: f64,
    emf: f64,
}

/// Nodal analysis: solves for `unknown` nodes, reading all others from `volts`.
fn solve_linear(unknown: &[Node], branches: &[Branch], volts: &mut [f64]) {
    let n = unknown.len();
    let row_of: HashMap<Node, usize> = unknown.iter().enumerate().map(|(i, &n)| (n, i)).collect();
    // Augmented matrix, one extra column for the right-hand side.
    let mut m = vec![vec![0.0; n + 1]; n];
    for (i, row) in m.iter_mut().enumerate() {
        row[i] = LEAK_SIEMENS;
    }
    for branch in branches {
        let g = 1.0 / branch.ohms;
        for (node, other, emf) in [
            (branch.from, branch.to, branch.emf),
            (branch.to, branch.from, -branch.emf),
        ] {
            let Some(&row) = row_of.get(&node) else {
                continue;
            };
            m[row][row] += g;
            m[row][n] += g * emf;
            match row_of.get(&other) {
                Some(&column) => m[row][column] -= g,
                None => m[row][n] += g * volts[other],
            }
        }
    }

    for column in 0..n {
        let pivot = (column..n)
            .max_by(|&a, &b| m[a][column].abs().total_cmp(&m[b][column].abs()))
            .expect("column is in range");
        m.swap(column, pivot);
        let (upper, lower) = m.split_at_mut(column + 1);
        let pivot_row = &upper[column];
        for row in lower {
            let factor = row[column] / pivot_row[column];
            if factor != 0.0 {
                for (value, above) in row[column..].iter_mut().zip(&pivot_row[column..]) {
                    *value -= factor * above;
                }
            }
        }
    }
    for row in (0..n).rev() {
        let known: f64 = (row + 1..n).map(|c| m[row][c] * volts[unknown[c]]).sum();
        volts[unknown[row]] = (m[row][n] - known) / m[row][row];
    }
}

/// Disjoint sets of nodes.
struct Groups(Vec<Node>);

impl Groups {
    fn new(count: usize) -> Self {
        Self((0..count).collect())
    }

    fn find(&mut self, node: Node) -> Node {
        let mut node = node;
        while self.0[node] != node {
            self.0[node] = self.0[self.0[node]];
            node = self.0[node];
        }
        node
    }

    fn join(&mut self, a: Node, b: Node) {
        let (a, b) = (self.find(a), self.find(b));
        self.0[a] = b;
    }
}

struct Builder<'a> {
    board: &'a ResolvedBoard,
    circuit: Circuit,
    unconnected: HashMap<(Owner, usize), Node>,
}

impl<'a> Builder<'a> {
    fn new(board: &'a ResolvedBoard) -> Self {
        let nets = &board.board().nets;
        let mut circuit = Circuit {
            node_count: 0,
            elements: Vec::new(),
            ports: Vec::new(),
            potentials: Vec::new(),
        };
        let mut builder = {
            circuit.potentials.push(vec![Potential {
                volts: 0.0,
                source: "0 V reference".to_owned(),
            }]);
            circuit.node_count = 1;
            Self {
                board,
                circuit,
                unconnected: HashMap::new(),
            }
        };
        for net in nets {
            let node = builder.new_node();
            if let Some(volts) = net.rail_volts {
                builder.circuit.potentials[node].push(Potential {
                    volts,
                    source: format!("rail {}", net.name),
                });
            }
        }
        builder
    }

    fn build(mut self) -> Circuit {
        self.add_mcu();
        for i in 0..self.board.board().components.len() {
            self.add_part(i);
        }
        self.circuit
    }

    fn new_node(&mut self) -> Node {
        self.circuit.potentials.push(Vec::new());
        self.circuit.node_count += 1;
        self.circuit.node_count - 1
    }

    fn node(&mut self, owner: Owner, pin: usize) -> Node {
        if let Some(net) = self.board.net_of(owner, pin) {
            return Circuit::net_node(net);
        }
        if let Some(&node) = self.unconnected.get(&(owner, pin)) {
            return node;
        }
        let node = self.new_node();
        self.unconnected.insert((owner, pin), node);
        node
    }

    fn port(&mut self, owner: Owner, index: usize, role: PortRole, limits: Option<(f64, f64)>) {
        let node = self.node(owner, index);
        self.circuit.ports.push(Port {
            pin: self.board.pin_ref(owner, index),
            owner,
            index,
            node,
            net: self.board.net_of(owner, index),
            role,
            limits,
        });
    }

    fn element(&mut self, label: impl Into<String>, kind: ElementKind) {
        self.circuit.elements.push(Element {
            label: label.into(),
            kind,
        });
    }

    fn source(&mut self, label: String, pos: Node, neg: Node, range: (f64, f64), ohms: f64) {
        self.element(
            label,
            ElementKind::Source {
                pos,
                neg,
                min_volts: range.0,
                max_volts: range.1,
                ohms,
            },
        );
    }

    fn add_mcu(&mut self) {
        let board = self.board;
        let logic_volts = board.profile().logic_volts();
        let logic_rail = self.new_node();
        self.circuit.potentials[logic_rail].push(Potential {
            volts: logic_volts,
            source: "MCU internal supply".to_owned(),
        });

        for (index, pin, config) in board.mcu_pins() {
            let node = self.node(Owner::Mcu, index);
            let label = board.pin_ref(Owner::Mcu, index).to_string();
            let potential = |volts| Potential {
                volts,
                source: label.clone(),
            };
            let (role, limits) = match pin.kind {
                McuPinKind::Ground => {
                    self.circuit.potentials[node].push(potential(0.0));
                    (PortRole::Ground, None)
                }
                McuPinKind::PowerOut { volts } => {
                    self.circuit.potentials[node].push(potential(volts));
                    (PortRole::PowerOut, None)
                }
                McuPinKind::PowerIn {
                    min_volts,
                    max_volts,
                } => (
                    PortRole::PowerIn {
                        min_volts,
                        max_volts,
                    },
                    None,
                ),
                McuPinKind::AudioIn { max_abs_volts } => {
                    (PortRole::AudioIn, Some((-max_abs_volts, max_abs_volts)))
                }
                McuPinKind::AudioOut { peak_volts } => {
                    let range = (-peak_volts, peak_volts);
                    self.source(label.clone(), node, REFERENCE, range, AUDIO_OUTPUT_OHMS);
                    (PortRole::AudioOut, None)
                }
                McuPinKind::Io { max_volts, .. } => {
                    let role = mcu_role(config);
                    if role == PortRole::PushPull {
                        let range = (0.0, logic_volts);
                        self.source(label.clone(), node, REFERENCE, range, MCU_OUTPUT_OHMS);
                    }
                    let pull_to = match config {
                        Some(c) if !c.mode.allows_internal_pull() => None,
                        Some(PinConfig { pull: Pull::Up, .. }) => Some(logic_rail),
                        Some(PinConfig {
                            pull: Pull::Down, ..
                        }) => Some(REFERENCE),
                        _ => None,
                    };
                    if let Some(rail) = pull_to {
                        let ohms = board.profile().internal_pull_ohms();
                        self.element(
                            format!("{label} internal pull"),
                            ElementKind::Resistor {
                                a: rail,
                                b: node,
                                ohms,
                            },
                        );
                    }
                    (role, Some((0.0, max_volts)))
                }
            };
            self.port(Owner::Mcu, index, role, limits);
        }
    }

    fn add_part(&mut self, part: usize) {
        let component = &self.board.board().components[part];
        let label = component.reference.clone();
        let owner = Owner::Part(part);
        let nodes: Vec<Node> = (0..component.part.pins().len())
            .map(|pin| self.node(owner, pin))
            .collect();
        let ports = |builder: &mut Self, roles: &[PortRole]| {
            for (pin, &role) in roles.iter().enumerate() {
                builder.port(owner, pin, role, None);
            }
        };
        use PortRole::{
            Bidirectional, DigitalIn, Ground, OpenDrain, Passive, PowerIn, PushPull, TriState,
        };
        let supply = |min_volts, max_volts| PowerIn {
            min_volts,
            max_volts,
        };

        match &component.part {
            PartKind::Resistor(p) => {
                ports(self, &[Passive; 2]);
                let [a, b] = [nodes[0], nodes[1]];
                self.element(label, ElementKind::Resistor { a, b, ohms: p.ohms });
            }
            PartKind::Capacitor(_) => {
                ports(self, &[Passive; 2]);
                let [a, b] = [nodes[0], nodes[1]];
                self.element(label, ElementKind::Capacitor { a, b });
            }
            PartKind::Potentiometer(p) => {
                ports(self, &[Passive; 3]);
                let [a, wiper, b] = [nodes[0], nodes[1], nodes[2]];
                self.element(
                    label,
                    ElementKind::Pot {
                        a,
                        wiper,
                        b,
                        ohms: p.ohms,
                    },
                );
            }
            PartKind::ExpressionPedal(p) => {
                ports(self, &[Passive, Passive, Ground]);
                let [tip, ring, sleeve] = [nodes[0], nodes[1], nodes[2]];
                let wiper = if p.tip_series_ohms > 0.0 {
                    let wiper = self.new_node();
                    self.element(
                        format!("{label} tip resistor"),
                        ElementKind::Resistor {
                            a: wiper,
                            b: tip,
                            ohms: p.tip_series_ohms,
                        },
                    );
                    wiper
                } else {
                    tip
                };
                // Heel down is 0, toe down is 1.
                self.element(
                    label,
                    ElementKind::Pot {
                        a: sleeve,
                        wiper,
                        b: ring,
                        ohms: p.ohms,
                    },
                );
            }
            PartKind::CvSource(p) => {
                ports(self, &[Passive, Ground]);
                let range = (p.min_volts, p.max_volts);
                self.source(label, nodes[0], nodes[1], range, p.output_ohms);
            }
            PartKind::GateSource(p) => {
                ports(self, &[Passive, Ground]);
                let range = (0.0, p.high_volts);
                self.source(label, nodes[0], nodes[1], range, p.output_ohms);
            }
            PartKind::ResistiveSensor(p) => {
                ports(self, &[Passive; 2]);
                let inside = self.new_node();
                let ohms = p.max_ohms - p.min_ohms;
                // The end of the track has a resistance of its own.
                let fixed = (p.min_ohms - POT_END_FRACTION * ohms).max(1.0);
                self.element(
                    format!("{label} minimum"),
                    ElementKind::Resistor {
                        a: nodes[0],
                        b: inside,
                        ohms: fixed,
                    },
                );
                // The part of the track that is left over goes nowhere.
                let b = self.new_node();
                self.element(
                    label,
                    ElementKind::Pot {
                        a: inside,
                        wiper: nodes[1],
                        b,
                        ohms,
                    },
                );
            }
            PartKind::Joystick(p) => {
                ports(self, &[Ground, Passive, Passive, Passive, Passive]);
                for (name, wiper) in [("x", nodes[2]), ("y", nodes[3])] {
                    self.element(
                        format!("{label}.{name}"),
                        ElementKind::Pot {
                            a: nodes[0],
                            wiper,
                            b: nodes[1],
                            ohms: p.ohms,
                        },
                    );
                }
                self.element(
                    format!("{label}.switch"),
                    ElementKind::Switch {
                        a: nodes[4],
                        b: nodes[0],
                        normally_closed: false,
                    },
                );
            }
            PartKind::ToggleSwitch(_) => {
                ports(self, &[Passive; 3]);
                for (name, side) in [("a", nodes[0]), ("b", nodes[2])] {
                    self.element(
                        format!("{label} ({name})"),
                        ElementKind::Switch {
                            a: side,
                            b: nodes[1],
                            normally_closed: name == "a",
                        },
                    );
                }
            }
            PartKind::Dotstar(_) => {
                ports(self, &[Ground, supply(3.0, 5.5), DigitalIn, DigitalIn]);
            }
            PartKind::Hd44780(_) => {
                let mut roles = [DigitalIn; 10];
                roles[..3].copy_from_slice(&[Ground, supply(3.0, 5.5), Passive]);
                ports(self, &roles);
            }
            PartKind::I2cSensor(p) => {
                ports(self, &[Ground, supply(3.0, 5.0), OpenDrain, OpenDrain]);
                self.add_pullups(&label, &nodes, p.onboard_pullup_ohms);
            }
            PartKind::Cd4051(_) => {
                let mut roles = [Passive; 16];
                roles[9..13].fill(DigitalIn);
                roles[13..].copy_from_slice(&[supply(3.0, 10.0), Ground, Ground]);
                ports(self, &roles);
                // What comes out depends on the firmware. The inputs must not be higher
                // than the Daisy's own supply, which the ports see to.
                let volts = self.board.profile().logic_volts();
                for port in self.circuit.ports.iter_mut().rev().take(16) {
                    if port.index < 8 {
                        port.limits = Some((0.0, volts));
                    }
                }
                let output = format!("{label}.common");
                self.source(output, nodes[8], REFERENCE, (0.0, volts), MUX_OHMS);
            }
            PartKind::Cd4021(_) => {
                let mut roles = [DigitalIn; 14];
                roles[11..].copy_from_slice(&[PushPull, supply(3.0, 15.0), Ground]);
                for (pin, role) in roles.iter_mut().enumerate().take(9) {
                    if self.board.net_of(owner, pin).is_none() {
                        *role = Passive; // left out on purpose
                    }
                }
                ports(self, &roles);
                self.logic_output(format!("{label}.q8"), nodes[11], nodes[12]);
            }
            PartKind::Hc595(_) => {
                let mut roles = [PushPull; 16];
                roles[8..13].fill(DigitalIn);
                roles[14..].copy_from_slice(&[supply(2.0, 6.0), Ground]);
                ports(self, &roles);
                for (pin, name) in component.part.pins().iter().enumerate() {
                    if roles[pin] == PushPull {
                        let label = format!("{label}.{}", name.name);
                        self.logic_output(label, nodes[pin], nodes[14]);
                    }
                }
            }
            PartKind::Mcp23017(p) => {
                let mut roles = [Bidirectional; 20];
                roles[..4].copy_from_slice(&[Ground, supply(1.8, 5.5), OpenDrain, OpenDrain]);
                ports(self, &roles);
                self.add_pullups(&label, &nodes, p.onboard_pullup_ohms);
            }
            PartKind::Pushbutton(p) => {
                ports(self, &[Passive; 2]);
                let [a, b] = [nodes[0], nodes[1]];
                let normally_closed = p.normally_closed;
                self.element(
                    label,
                    ElementKind::Switch {
                        a,
                        b,
                        normally_closed,
                    },
                );
            }
            PartKind::RotaryEncoder(_) => {
                ports(self, &[Passive; 5]);
                let contacts = [("a-c", 0, 2), ("b-c", 1, 2), ("switch", 3, 4)];
                for (name, a, b) in contacts {
                    self.element(
                        format!("{label} ({name})"),
                        ElementKind::Switch {
                            a: nodes[a],
                            b: nodes[b],
                            normally_closed: false,
                        },
                    );
                }
            }
            PartKind::Led(p) => {
                ports(self, &[Passive; 2]);
                self.element(
                    label,
                    ElementKind::Diode {
                        anode: nodes[1],
                        cathode: nodes[0],
                        forward_volts: p.forward_volts,
                    },
                );
            }
            PartKind::RgbLed(p) => {
                ports(self, &[Passive; 4]);
                for (color, pin, forward_volts) in RgbLed::COLORS {
                    let label = format!("{label}.{color}");
                    let mut node = nodes[pin];
                    if p.series_ohms > 0.0 {
                        let inside = self.new_node();
                        self.element(
                            format!("{label} resistor"),
                            ElementKind::Resistor {
                                a: node,
                                b: inside,
                                ohms: p.series_ohms,
                            },
                        );
                        node = inside;
                    }
                    let (anode, cathode) = match p.common {
                        LedCommon::Anode => (nodes[1], node),
                        LedCommon::Cathode => (node, nodes[1]),
                    };
                    self.element(
                        label,
                        ElementKind::Diode {
                            anode,
                            cathode,
                            forward_volts,
                        },
                    );
                }
            }
            PartKind::Ssd1306(p) => {
                let supply = PowerIn {
                    min_volts: p.min_supply_volts,
                    max_volts: p.max_supply_volts,
                };
                if p.bus == DisplayBus::Spi {
                    ports(
                        self,
                        &[
                            Ground, supply, DigitalIn, DigitalIn, DigitalIn, DigitalIn, DigitalIn,
                        ],
                    );
                } else {
                    ports(self, &[Ground, supply, OpenDrain, OpenDrain]);
                    self.add_pullups(&label, &nodes, p.onboard_pullup_ohms);
                }
            }
            PartKind::I2cDevice(p) => {
                let supply = PowerIn {
                    min_volts: p.min_supply_volts,
                    max_volts: p.max_supply_volts,
                };
                ports(self, &[Ground, supply, OpenDrain, OpenDrain]);
                self.add_pullups(&label, &nodes, p.onboard_pullup_ohms);
            }
            PartKind::SpiDevice(p) => {
                let supply = PowerIn {
                    min_volts: p.min_supply_volts,
                    max_volts: p.max_supply_volts,
                };
                ports(
                    self,
                    &[supply, Ground, DigitalIn, DigitalIn, TriState, DigitalIn],
                );
                let miso = format!("{label}.miso");
                self.source(
                    miso,
                    nodes[4],
                    nodes[1],
                    (0.0, p.logic_volts),
                    MCU_OUTPUT_OHMS,
                );
            }
            PartKind::AudioJack(p) => {
                ports(self, &[Passive, Passive, Ground]);
                if p.direction == JackDirection::Input {
                    for (name, pin) in [("tip", 0), ("ring", 1)] {
                        let range = (-p.peak_volts, p.peak_volts);
                        let label = format!("{label}.{name}");
                        self.source(label, nodes[pin], nodes[2], range, p.source_ohms);
                    }
                }
            }
            PartKind::Generic(p) => {
                for (index, pin) in p.pins.iter().enumerate() {
                    self.add_generic_pin(owner, index, nodes[index], pin.role, &pin.name, &label);
                }
            }
        }
    }

    /// A pin that is either at 0 V or at the supply of its chip.
    fn logic_output(&mut self, label: String, node: Node, supply: Node) {
        let volts = self.circuit.fixed_volts(supply);
        let volts = volts.unwrap_or(self.board.profile().logic_volts());
        self.source(label, node, REFERENCE, (0.0, volts), MCU_OUTPUT_OHMS);
    }

    /// Pins are ordered `gnd`, `vcc`, `scl`, `sda`.
    fn add_pullups(&mut self, label: &str, nodes: &[Node], ohms: Option<f64>) {
        let Some(ohms) = ohms else { return };
        for line in [nodes[2], nodes[3]] {
            self.element(
                format!("{label} pull-up"),
                ElementKind::Resistor {
                    a: nodes[1],
                    b: line,
                    ohms,
                },
            );
        }
    }

    fn add_generic_pin(
        &mut self,
        owner: Owner,
        index: usize,
        node: Node,
        role: GenericRole,
        name: &str,
        part: &str,
    ) {
        let label = format!("{part}.{name}");
        let (role, limits) = match role {
            GenericRole::Passive | GenericRole::NoConnect => (PortRole::Passive, None),
            GenericRole::Input { max_volts } => (PortRole::DigitalIn, max_volts.map(|v| (0.0, v))),
            GenericRole::Output {
                min_volts,
                max_volts,
            } => {
                self.source(
                    label,
                    node,
                    REFERENCE,
                    (min_volts, max_volts),
                    MCU_OUTPUT_OHMS,
                );
                (PortRole::PushPull, None)
            }
            GenericRole::OpenDrain => (PortRole::OpenDrain, None),
            GenericRole::PowerIn {
                min_volts,
                max_volts,
            } => (
                PortRole::PowerIn {
                    min_volts,
                    max_volts,
                },
                None,
            ),
            GenericRole::PowerOut { volts } => {
                self.circuit.potentials[node].push(Potential {
                    volts,
                    source: label,
                });
                (PortRole::PowerOut, None)
            }
            GenericRole::Ground => (PortRole::Ground, None),
        };
        self.port(owner, index, role, limits);
    }
}

fn mcu_role(config: Option<&PinConfig>) -> PortRole {
    let Some(config) = config else {
        return PortRole::Unconfigured;
    };
    match config.mode {
        PinMode::GpioIn | PinMode::SpiMiso | PinMode::UartRx => PortRole::DigitalIn,
        PinMode::Adc => PortRole::AnalogIn,
        PinMode::GpioOutOpenDrain | PinMode::I2cScl | PinMode::I2cSda => PortRole::OpenDrain,
        PinMode::GpioOut
        | PinMode::Dac
        | PinMode::Pwm
        | PinMode::SpiSck
        | PinMode::SpiMosi
        | PinMode::SpiCs
        | PinMode::UartTx => PortRole::PushPull,
    }
}
