//! Static electrical rule checker.
//!
//! Rules live in two groups: [`electrical`] looks at voltages and current paths,
//! [`pins`] at how the MCU is configured and how buses are wired.

mod electrical;
mod pins;

use std::fmt;

use serde::Serialize;

use crate::circuit::{Circuit, Node, Port};
use crate::mcu::ProfileRegistry;
use crate::resolve::{ResolvedBoard, StructureError};
use crate::schema::{Board, PinRef};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// The circuit is wrong or could be damaged; simulation is refused.
    Error,
    /// Probably unintended, but harmless.
    Warning,
}

macro_rules! rules {
    ($($(#[doc = $doc:literal])+ $name:ident = $code:literal, $severity:ident;)*) => {
        /// Everything the checker looks for.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
        #[serde(rename_all = "snake_case")]
        pub enum Rule {
            $($(#[doc = $doc])+ $name,)*
        }

        impl Rule {
            pub const ALL: &'static [Rule] = &[$(Rule::$name,)*];

            /// Stable identifier used in reports.
            pub fn code(self) -> &'static str {
                match self { $(Rule::$name => $code,)* }
            }

            pub fn severity(self) -> Severity {
                match self { $(Rule::$name => Severity::$severity,)* }
            }
        }
    };
}

rules! {
    /// Two different supply voltages are joined, permanently or by a switch or pot.
    RailShort = "rail_short", Error;
    /// A signal pin can be driven above its limit.
    Overvoltage = "overvoltage", Error;
    /// A signal pin can be driven below its limit.
    NegativeVoltage = "negative_voltage", Error;
    /// Two outputs, or an output and a supply, fight over a net.
    OutputConflict = "output_conflict", Error;
    /// An input has no defined voltage.
    FloatingInput = "floating_input", Error;
    /// An open-drain line, such as I2C, has nothing to pull it high.
    MissingPullup = "missing_pullup", Error;
    /// A supply pin gets a voltage outside its range.
    SupplyOutOfRange = "supply_out_of_range", Error;
    /// A part's supply or ground pin is not connected to one.
    UnpoweredPart = "unpowered_part", Error;
    /// Grounds that must be joined are separate.
    GroundsNotJoined = "grounds_not_joined", Error;
    /// An LED can be connected across a supply with nothing limiting its current.
    LedWithoutResistor = "led_without_resistor", Error;
    /// The MCU pin cannot do what it is configured to do.
    UnsupportedPinMode = "unsupported_pin_mode", Error;
    /// One peripheral signal is assigned to two pins.
    PeripheralConflict = "peripheral_conflict", Error;
    /// Bus lines are swapped or belong to different peripherals.
    BusMiswired = "bus_miswired", Error;
    /// Two devices on one I2C bus share an address.
    I2cAddressConflict = "i2c_address_conflict", Error;
    /// A 5 V tolerant digital input sees more than 3.3 V, and the board allows it.
    FiveVoltInput = "five_volt_input", Warning;
    /// An MCU pin is wired up but not configured.
    UnconfiguredPin = "unconfigured_pin", Warning;
    /// A net does not connect anything.
    DanglingNet = "dangling_net", Warning;
}

impl fmt::Display for Rule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

/// One finding, with the pins and nets an editor should highlight.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Violation {
    pub rule: Rule,
    pub severity: Severity,
    pub message: String,
    pub nets: Vec<String>,
    pub pins: Vec<PinRef>,
}

/// All findings for a board, errors first.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Report {
    pub violations: Vec<Violation>,
}

impl Report {
    pub fn errors(&self) -> impl Iterator<Item = &Violation> {
        self.with_severity(Severity::Error)
    }

    pub fn warnings(&self) -> impl Iterator<Item = &Violation> {
        self.with_severity(Severity::Warning)
    }

    pub fn has_errors(&self) -> bool {
        self.errors().next().is_some()
    }

    pub fn find(&self, rule: Rule) -> impl Iterator<Item = &Violation> {
        self.violations.iter().filter(move |v| v.rule == rule)
    }

    fn with_severity(&self, severity: Severity) -> impl Iterator<Item = &Violation> {
        self.violations
            .iter()
            .filter(move |v| v.severity == severity)
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for v in &self.violations {
            let severity = match v.severity {
                Severity::Error => "error",
                Severity::Warning => "warning",
            };
            writeln!(f, "{severity}[{}]: {}", v.rule, v.message)?;
        }
        write!(
            f,
            "{} error(s), {} warning(s)",
            self.errors().count(),
            self.warnings().count()
        )
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ErcOptions {
    /// Report up to 5 V on a 5 V tolerant pin in a digital input mode as a
    /// warning. Off by default: every Daisy pin is specified for 0 to 3.3 V.
    pub allow_five_volt_digital_inputs: bool,
}

/// Shared state for the rules.
struct Context<'a> {
    board: &'a ResolvedBoard,
    circuit: &'a Circuit,
    options: ErcOptions,
    violations: Vec<Violation>,
}

impl Context<'_> {
    fn report(
        &mut self,
        rule: Rule,
        message: String,
        nodes: impl IntoIterator<Item = Node>,
        pins: impl IntoIterator<Item = PinRef>,
    ) {
        let nets = nodes.into_iter().filter_map(|n| self.net_name(n)).collect();
        self.violations.push(Violation {
            rule,
            severity: rule.severity(),
            message,
            nets,
            pins: pins.into_iter().collect(),
        });
    }

    fn net_name(&self, node: Node) -> Option<String> {
        let net = node.checked_sub(1)?;
        self.board.board().nets.get(net).map(|n| n.name.clone())
    }

    /// Net name for messages.
    fn describe_node(&self, node: Node) -> String {
        self.net_name(node)
            .map_or_else(|| "an unconnected pin".to_owned(), |n| format!("net {n}"))
    }

    fn ports_on(&self, node: Node) -> impl Iterator<Item = &Port> {
        self.circuit.ports().iter().filter(move |p| p.node == node)
    }
}

/// Checks a board whose names have already been resolved.
pub fn check(board: &ResolvedBoard, circuit: &Circuit, options: ErcOptions) -> Report {
    let mut context = Context {
        board,
        circuit,
        options,
        violations: Vec::new(),
    };
    electrical::check(&mut context);
    pins::check(&mut context);
    let mut violations = context.violations;
    violations.sort_by_key(|v| (v.severity, v.rule));
    Report { violations }
}

/// Why a board cannot be simulated.
#[derive(Debug, Clone, thiserror::Error)]
pub enum ValidationError {
    #[error("the board has structural errors:\n{}", join_lines(.0))]
    Structure(Vec<StructureError>),
    #[error("the board fails electrical checks:\n{0}")]
    Electrical(Report),
}

fn join_lines(errors: &[StructureError]) -> String {
    let lines: Vec<_> = errors.iter().map(|e| format!("error: {e}")).collect();
    lines.join("\n")
}

/// A board that passed every check. Only [`validate`] creates one.
#[derive(Debug, Clone)]
pub struct ValidatedBoard {
    board: ResolvedBoard,
    circuit: Circuit,
    report: Report,
}

impl ValidatedBoard {
    pub fn board(&self) -> &ResolvedBoard {
        &self.board
    }

    pub fn circuit(&self) -> &Circuit {
        &self.circuit
    }

    /// The report, which contains warnings at most.
    pub fn report(&self) -> &Report {
        &self.report
    }
}

/// Resolves and checks a board, refusing it if there is any error.
pub fn validate(
    board: Board,
    registry: &ProfileRegistry,
    options: ErcOptions,
) -> Result<ValidatedBoard, ValidationError> {
    let board = ResolvedBoard::new(board, registry).map_err(ValidationError::Structure)?;
    let circuit = Circuit::new(&board);
    let report = check(&board, &circuit, options);
    if report.has_errors() {
        return Err(ValidationError::Electrical(report));
    }
    Ok(ValidatedBoard {
        board,
        circuit,
        report,
    })
}
