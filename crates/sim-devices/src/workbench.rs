//! Connects controls, circuit and microcontroller.

use std::sync::Arc;
use std::sync::atomic::{
    AtomicBool, AtomicU64,
    Ordering::{Acquire, Relaxed, Release},
};

use board_core::circuit::{Circuit, Coupling, LiveCircuit, Node};
use board_core::parts::{
    DisplayBus, DisplayController, GenericRole, ResistiveKind, RgbLed, SensorModel, Taper,
};
use board_core::resolve::Owner;
use board_core::{PartKind, PinMode, ResolvedBoard, ValidatedBoard};
use mcu_runtime::{I2cDevice, LogSource, McuIo, PinUse, SpiDevice};

use crate::automation::UnknownControl;
use crate::contacts::{Contact, Quadrature};
use crate::lcd::{Lcd, LcdPins};
use crate::lights::{Dotstar, Lights};
use crate::logic::{Expander, InputRegister, Line, Mux, OutputRegister};
use crate::registers::{RegisterFile, SpiRecorder};
use crate::screen::{Pixels, Raster, Screen};
use crate::sensors::{Sensor, inputs};
use crate::ssd1306::Ssd1306;

/// PWM pins that may share the circuit around one LED before its brightness
/// becomes an approximation.
const MAX_MIXED_PWM: usize = 4;
/// How long eyes take to follow a light, roughly.
const EYE_US: f64 = 40_000.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ControlKind {
    /// Position from 0 (fully left, heel down, dark or untouched) to 1.
    Knob,
    /// Position from 0 to 1 within the range of a voltage or of what a sensor measures.
    Range {
        min: f64,
        max: f64,
        unit: &'static str,
    },
    /// Pressed, touched or high when 0.5 or more.
    Button,
    /// 0 for `a` and 1 for `b`. One with 3 positions is off at 0.5.
    Toggle { positions: u8 },
    /// Detents turned clockwise since the start.
    Encoder,
}

/// Something on the board that a person or an external voltage moves.
#[derive(Debug, Clone, PartialEq)]
pub struct Control {
    /// The part's reference, such as `RV1`, or `ENC1.switch` and the like.
    pub name: String,
    pub kind: ControlKind,
    /// Index into the board's components.
    pub component: usize,
}

/// A float that threads can share without locks.
#[derive(Debug)]
pub(crate) struct Shared(AtomicU64);

impl Shared {
    pub(crate) fn new(value: f64) -> Self {
        Self(AtomicU64::new(value.to_bits()))
    }
    pub(crate) fn get(&self) -> f64 {
        f64::from_bits(self.0.load(Relaxed))
    }
    pub(crate) fn set(&self, value: f64) {
        self.0.store(value.to_bits(), Relaxed);
    }
}

#[derive(Default)]
struct PanelState {
    controls: Vec<(Control, Shared)>,
    /// LEDs by reference, with their average current in amperes, and with what an eye
    /// makes of it.
    leds: Vec<(String, Shared, Shared)>,
    displays: Vec<(String, Arc<dyn Screen>)>,
    texts: Vec<(String, Arc<Lcd>)>,
    lights: Vec<(String, Arc<Lights>)>,
    i2c_devices: Vec<(String, Arc<RegisterFile>)>,
    spi_devices: Vec<(String, Arc<SpiRecorder>)>,
    net_volts: Vec<Shared>,
}

/// The outside of a workbench. Clones refer to the same one, and every method
/// may be called from any thread; none of them lock or wait.
#[derive(Clone, Default)]
pub struct Panel(Arc<PanelState>);

impl Panel {
    pub fn controls(&self) -> impl ExactSizeIterator<Item = &Control> {
        self.0.controls.iter().map(|(control, _)| control)
    }

    /// Index of a control, for `set` and `value`.
    pub fn find(&self, name: &str) -> Result<usize, UnknownControl> {
        let found = self
            .controls()
            .position(|c| c.name.eq_ignore_ascii_case(name));
        found.ok_or_else(|| {
            let names: Vec<_> = self.controls().map(|c| c.name.as_str()).collect();
            UnknownControl::Name {
                name: name.to_owned(),
                available: names.join(", "),
            }
        })
    }

    /// # Panics
    ///
    /// Panics if there is no such control.
    pub fn set(&self, control: usize, value: f64) {
        let (control, target) = &self.0.controls[control];
        target.set(match control.kind {
            ControlKind::Encoder => value.round(),
            ControlKind::Toggle { positions } => {
                let steps = f64::from(positions.max(2) - 1);
                (value.clamp(0.0, 1.0) * steps).round() / steps
            }
            _ => value.clamp(0.0, 1.0),
        });
    }

    /// # Panics
    ///
    /// Panics if there is no such control.
    pub fn value(&self, control: usize) -> f64 {
        self.0.controls[control].1.get()
    }

    /// LEDs and the current through them in amperes, averaged over PWM cycles.
    pub fn leds(&self) -> impl Iterator<Item = (&str, f64)> {
        let leds = self.0.leds.iter();
        leds.map(|(name, amps, _)| (name.as_str(), amps.get()))
    }

    pub fn led(&self, name: &str) -> Option<f64> {
        self.leds().find(|(n, _)| *n == name).map(|(_, amps)| amps)
    }

    /// Like `led`, but averaged over a moment. Firmware often dims LEDs by switching
    /// them on and off, too fast to be seen.
    pub fn led_glow(&self, name: &str) -> Option<f64> {
        let mut leds = self.0.leds.iter();
        leds.find(|(n, ..)| n == name)
            .map(|(_, _, glow)| glow.get())
    }

    pub fn displays(&self) -> impl Iterator<Item = (&str, &Arc<dyn Screen>)> {
        self.0.displays.iter().map(|(n, d)| (n.as_str(), d))
    }

    /// Displays that show characters.
    pub fn texts(&self) -> impl Iterator<Item = (&str, &Arc<Lcd>)> {
        self.0.texts.iter().map(|(n, d)| (n.as_str(), d))
    }

    /// LEDs that get their colours by a bus.
    pub fn lights(&self) -> impl Iterator<Item = (&str, &Arc<Lights>)> {
        self.0.lights.iter().map(|(n, d)| (n.as_str(), d))
    }

    /// Generic I2C parts.
    pub fn i2c_devices(&self) -> impl Iterator<Item = (&str, &Arc<RegisterFile>)> {
        self.0.i2c_devices.iter().map(|(n, d)| (n.as_str(), d))
    }

    /// Generic SPI parts.
    pub fn spi_devices(&self) -> impl Iterator<Item = (&str, &Arc<SpiRecorder>)> {
        self.0.spi_devices.iter().map(|(n, d)| (n.as_str(), d))
    }

    /// Voltage of a net, by its index in the board. PWM outputs count with
    /// their average.
    pub fn net_volts(&self, net: usize) -> Option<f64> {
        self.0.net_volts.get(net).map(Shared::get)
    }
}

/// What a control moves.
enum Mechanism {
    Pot {
        element: usize,
        taper: Taper,
    },
    Source {
        element: usize,
    },
    /// Resistance that falls to a fraction of its highest value.
    Resistance {
        element: usize,
        lowest: f64,
    },
    /// A voltage that is on or off.
    Gate {
        element: usize,
    },
    Toggle {
        sides: [(usize, Contact); 2],
    },
    Sensor {
        sensor: Arc<Sensor>,
        input: usize,
    },
    Button {
        element: usize,
        contact: Contact,
        normally_closed: bool,
    },
    Encoder {
        a: usize,
        b: usize,
        quadrature: Quadrature,
    },
}

/// An MCU pin that drives the circuit.
struct Output {
    element: usize,
    gpio: u16,
    mode: PinMode,
}

/// A chip that the circuit exchanges voltages with. Nodes and elements are those of its
/// pins.
enum Chip {
    Mux {
        chip: Arc<Mux>,
        inputs: [Node; 8],
        lines: [Node; 4],
        common: usize,
    },
    Inputs {
        chip: Arc<InputRegister>,
        inputs: Vec<Node>,
        /// `q8` of each one.
        outputs: Vec<usize>,
    },
    Outputs {
        chip: Arc<OutputRegister>,
        outputs: Vec<usize>,
        clear: Node,
        /// `oe`, which switches the outputs off while it is high.
        disable: Node,
    },
    Expander {
        chip: Arc<Expander>,
        pins: Vec<(Node, [usize; 3])>,
    },
}

/// Simulates everything on a board except the microcontroller.
pub struct Workbench {
    io: Arc<McuIo>,
    circuit: LiveCircuit,
    panel: Panel,
    /// In the order of the panel's controls.
    mechanisms: Vec<Mechanism>,
    chips: Vec<Chip>,
    outputs: Vec<Output>,
    /// GPIO number and node of every connected MCU pin.
    inputs: Vec<(u16, Node)>,
    /// Diode elements, in the order of the panel's LEDs.
    leds: Vec<usize>,
}

impl Workbench {
    /// Sets up a board and applies its idle voltages to `io`, which must not
    /// have any other board attached.
    pub fn new(board: &ValidatedBoard, io: Arc<McuIo>) -> Self {
        let mut builder = Builder {
            board: board.board(),
            circuit: LiveCircuit::new(board.circuit().clone(), Coupling::Dc),
            io,
            state: PanelState::default(),
            mechanisms: Vec::new(),
            chips: Vec::new(),
            data_pins: Vec::new(),
            leds: Vec::new(),
        };
        for component in 0..board.board().board().components.len() {
            builder.add_part(component);
        }
        builder.finish()
    }

    pub fn panel(&self) -> &Panel {
        &self.panel
    }

    /// Advances the simulation. Steps of about a millisecond let contacts
    /// bounce and encoders turn realistically.
    pub fn step(&mut self, dt_us: f64) {
        let controls = &self.panel.0.controls;
        for (mechanism, (_, target)) in self.mechanisms.iter_mut().zip(controls) {
            let target = target.get();
            match mechanism {
                Mechanism::Pot { element, taper } => {
                    self.circuit
                        .set(*element, resistance_fraction(*taper, target));
                }
                Mechanism::Source { element } => self.circuit.set(*element, target),
                Mechanism::Resistance { element, lowest } => {
                    let share = (lowest.powf(target) - *lowest) / (1.0 - *lowest);
                    self.circuit.set(*element, share);
                }
                Mechanism::Gate { element } => {
                    self.circuit.set(*element, switched(target >= 0.5));
                }
                Mechanism::Toggle { sides } => {
                    for ((element, contact), end) in sides.iter_mut().zip([0.0, 1.0]) {
                        let closed = contact.step(target == end, dt_us);
                        self.circuit.set(*element, switched(closed));
                    }
                }
                Mechanism::Sensor { sensor, input } => sensor.set(*input, target),
                Mechanism::Button {
                    element,
                    contact,
                    normally_closed,
                } => {
                    let closed = contact.step((target >= 0.5) != *normally_closed, dt_us);
                    self.circuit.set(*element, switched(closed));
                }
                Mechanism::Encoder { a, b, quadrature } => {
                    let (closed_a, closed_b) = quadrature.step(target as i64, dt_us);
                    self.circuit.set(*a, switched(closed_a));
                    self.circuit.set(*b, switched(closed_b));
                }
            }
        }
        for output in &self.outputs {
            let level = self.io.output(output.gpio);
            let setting = if output.mode == PinMode::GpioOutOpenDrain {
                let in_use = self.io.pin_use(output.gpio).0 != PinUse::Unused;
                switched(in_use && level < 0.5)
            } else {
                level
            };
            self.circuit.set(output.element, setting);
        }

        self.drive_from_chips();
        self.update_leds(dt_us);
        self.circuit.update();
        self.tell_chips();
        for &(gpio, node) in &self.inputs {
            self.io.set_input(gpio, self.circuit.volts(node));
        }
        for (net, volts) in self.panel.0.net_volts.iter().enumerate() {
            volts.set(self.circuit.volts(Circuit::net_node(net)));
        }
    }

    fn is_high(&self, node: Node) -> bool {
        self.circuit.volts(node) >= self.io.logic_volts() / 2.0
    }

    /// Puts what the firmware has told the chips onto their pins.
    fn drive_from_chips(&mut self) {
        for chip in &self.chips {
            match chip {
                Chip::Mux { chip, common, .. } => {
                    let volts = mcu_runtime::VoltageSource::volts(&**chip, &self.io);
                    self.circuit.set(*common, volts / self.io.logic_volts());
                }
                Chip::Inputs { chip, outputs, .. } => {
                    let state = chip.state.load(Acquire);
                    for (index, &element) in outputs.iter().enumerate() {
                        let is_high = state >> (8 * index) & 1 == 1;
                        self.circuit.set(element, switched(is_high));
                    }
                }
                Chip::Outputs {
                    chip,
                    outputs,
                    disable,
                    ..
                } => {
                    let state = chip.outputs.load(Acquire);
                    let is_on = !self.is_high(*disable);
                    for (index, &element) in outputs.iter().enumerate() {
                        let is_high = is_on && state >> index & 1 == 1;
                        self.circuit.set(element, switched(is_high));
                    }
                }
                Chip::Expander { chip, pins } => {
                    for (pin, (_, elements)) in pins.iter().enumerate() {
                        for (&element, on) in elements.iter().zip(chip.drive(pin)) {
                            self.circuit.set(element, switched(on));
                        }
                    }
                }
            }
        }
    }

    /// Tells the chips what is on their pins.
    fn tell_chips(&self) {
        let levels = |nodes: &mut dyn Iterator<Item = Node>| {
            nodes.enumerate().fold(0_u64, |bits, (index, node)| {
                bits | u64::from(self.is_high(node)) << index
            })
        };
        for chip in &self.chips {
            match chip {
                Chip::Mux {
                    chip,
                    inputs,
                    lines,
                    ..
                } => {
                    for (input, &node) in chip.inputs.iter().zip(inputs) {
                        input.set(self.circuit.volts(node));
                    }
                    for (line, &node) in chip.lines.iter().zip(lines) {
                        line.high.store(self.is_high(node), Relaxed);
                    }
                }
                Chip::Inputs { chip, inputs, .. } => {
                    let bits = levels(&mut inputs.iter().copied());
                    chip.inputs.store(bits, Release);
                    chip.refresh(&self.io);
                }
                Chip::Outputs { chip, clear, .. } => {
                    let is_high = self.is_high(*clear);
                    chip.clear.high.store(is_high, Relaxed);
                    if !is_high {
                        chip.state.store(0, Release);
                    }
                }
                Chip::Expander { chip, pins } => {
                    let bits = levels(&mut pins.iter().map(|(node, _)| *node));
                    chip.levels.store(bits as u16, Relaxed);
                }
            }
        }
    }

    /// An LED lights only while its PWM pin is high, so its current has to be
    /// averaged over the on and off states and not worked out from the average
    /// voltage.
    fn update_leds(&mut self, dt_us: f64) {
        let share_of_new = 1.0 - (-dt_us / EYE_US).exp();
        for (&led, (_, average, glow)) in self.leds.iter().zip(&self.panel.0.leds) {
            let related = self.circuit.related(led);
            let mixed: Vec<(usize, f64)> = self
                .outputs
                .iter()
                .filter(|o| o.mode == PinMode::Pwm && related.contains(&o.element))
                .map(|o| (o.element, self.io.output(o.gpio)))
                .filter(|&(_, duty)| duty > 0.0 && duty < 1.0)
                .take(MAX_MIXED_PWM)
                .collect();
            let mut amps = 0.0;
            for state in 0..1_u32 << mixed.len() {
                let mut share = 1.0;
                for (bit, &(element, duty)) in mixed.iter().enumerate() {
                    let on = state >> bit & 1 == 1;
                    share *= if on { duty } else { 1.0 - duty };
                    self.circuit.set(element, switched(on));
                }
                self.circuit.update();
                amps += share * self.circuit.diode_current(led);
            }
            for (element, duty) in mixed {
                self.circuit.set(element, duty);
            }
            average.set(amps);
            glow.set(glow.get() + share_of_new * (amps - glow.get()));
        }
    }
}

/// The setting of a switch, or of a source that is either on or off.
fn switched(on: bool) -> f64 {
    f64::from(u8::from(on))
}

/// Fraction of the track between the first end and the wiper.
fn resistance_fraction(taper: Taper, position: f64) -> f64 {
    // The usual approximation of an audio taper: 10 % at half rotation.
    let log = |x: f64| (81_f64.powf(x) - 1.0) / 80.0;
    match taper {
        Taper::Linear => position,
        Taper::Log => log(position),
        Taper::ReverseLog => 1.0 - log(1.0 - position),
    }
}

struct Builder<'a> {
    board: &'a ResolvedBoard,
    circuit: LiveCircuit,
    io: Arc<McuIo>,
    state: PanelState,
    mechanisms: Vec<Mechanism>,
    chips: Vec<Chip>,
    /// Pins of the microcontroller that a chip switches faster than the circuit.
    data_pins: Vec<u16>,
    leds: Vec<usize>,
}

impl Builder<'_> {
    fn element(&self, label: &str) -> Option<usize> {
        let mut elements = self.circuit.circuit().elements().iter();
        elements.position(|e| e.label == label)
    }

    fn control(
        &mut self,
        component: usize,
        name: String,
        kind: ControlKind,
        value: f64,
        mechanism: Mechanism,
    ) {
        let control = Control {
            name,
            kind,
            component,
        };
        self.state.controls.push((control, Shared::new(value)));
        self.mechanisms.push(mechanism);
    }

    fn add_part(&mut self, component: usize) {
        let part = &self.board.board().components[component];
        let name = part.reference.clone();
        // Different parts bounce differently, but always in the same way.
        let seed = component as u32 * 2;
        let expect = "the circuit has an element for each part";
        match &part.part {
            PartKind::Potentiometer(p) => {
                let mechanism = Mechanism::Pot {
                    element: self.element(&name).expect(expect),
                    taper: p.taper,
                };
                self.control(component, name, ControlKind::Knob, 0.5, mechanism);
            }
            PartKind::ExpressionPedal(_) => {
                let mechanism = Mechanism::Pot {
                    element: self.element(&name).expect(expect),
                    taper: Taper::Linear,
                };
                self.control(component, name, ControlKind::Knob, 0.0, mechanism);
            }
            PartKind::CvSource(p) => {
                let element = self.element(&name).expect(expect);
                self.add_voltage(component, name, element, p.min_volts, p.max_volts);
            }
            PartKind::GateSource(_) => {
                let element = self.element(&name).expect(expect);
                let mechanism = Mechanism::Gate { element };
                self.control(component, name, ControlKind::Button, 0.0, mechanism);
            }
            PartKind::ResistiveSensor(p) => {
                let mechanism = Mechanism::Resistance {
                    element: self.element(&name).expect(expect),
                    lowest: p.min_ohms / p.max_ohms,
                };
                let start = match p.senses {
                    ResistiveKind::Light => 0.5,
                    ResistiveKind::Force => 0.0,
                };
                self.control(component, name, ControlKind::Knob, start, mechanism);
            }
            PartKind::Joystick(p) => {
                let [x, y, switch] = ["x", "y", "switch"].map(|part| format!("{name}.{part}"));
                for name in [x, y] {
                    let mechanism = Mechanism::Pot {
                        element: self.element(&name).expect(expect),
                        taper: Taper::Linear,
                    };
                    self.control(component, name, ControlKind::Knob, 0.5, mechanism);
                }
                let mechanism = Mechanism::Button {
                    element: self.element(&switch).expect(expect),
                    contact: Contact::new(p.bounce_ms, seed),
                    normally_closed: false,
                };
                self.control(component, switch, ControlKind::Button, 0.0, mechanism);
            }
            PartKind::ToggleSwitch(p) => {
                let side = |side| {
                    let element = self.element(&format!("{name} ({side})")).expect(expect);
                    (element, Contact::new(p.bounce_ms, seed))
                };
                let mechanism = Mechanism::Toggle {
                    sides: ["a", "b"].map(side),
                };
                let kind = ControlKind::Toggle {
                    positions: p.positions,
                };
                self.control(component, name, kind, 0.0, mechanism);
            }
            PartKind::Pushbutton(p) => {
                let mechanism = Mechanism::Button {
                    element: self.element(&name).expect(expect),
                    contact: Contact::new(p.bounce_ms, seed),
                    normally_closed: p.normally_closed,
                };
                self.control(component, name, ControlKind::Button, 0.0, mechanism);
            }
            PartKind::RotaryEncoder(p) => {
                let contact = |which| self.element(&format!("{name} ({which})")).expect(expect);
                let turn = Mechanism::Encoder {
                    a: contact("a-c"),
                    b: contact("b-c"),
                    quadrature: Quadrature::new(p.bounce_ms, seed),
                };
                let press = Mechanism::Button {
                    element: contact("switch"),
                    contact: Contact::new(p.bounce_ms, seed),
                    normally_closed: false,
                };
                let switch = format!("{name}.switch");
                self.control(component, name, ControlKind::Encoder, 0.0, turn);
                self.control(component, switch, ControlKind::Button, 0.0, press);
            }
            PartKind::Led(_) => {
                self.leds.push(self.element(&name).expect(expect));
                self.state
                    .leds
                    .push((name, Shared::new(0.0), Shared::new(0.0)));
            }
            PartKind::RgbLed(_) => {
                for (color, ..) in RgbLed::COLORS {
                    let name = format!("{name}.{color}");
                    self.leds.push(self.element(&name).expect(expect));
                    self.state
                        .leds
                        .push((name, Shared::new(0.0), Shared::new(0.0)));
                }
            }
            PartKind::Ssd1306(p) => {
                let data_select = self.gpio_at(component, "dc");
                let pixels = match p.controller {
                    DisplayController::Ssd1327 => Some(Pixels::Grey),
                    DisplayController::Ssd1351 => Some(Pixels::Color),
                    DisplayController::Ssd1306 | DisplayController::Sh1106 => None,
                };
                let display: Arc<dyn Screen> = if let Some(pixels) = pixels {
                    let display = Arc::new(Raster::new(p.width, p.height, pixels, data_select));
                    self.attach_spi(component, &name, display.clone());
                    display
                } else {
                    let is_sh1106 = p.controller == DisplayController::Sh1106;
                    let display = Ssd1306::new(p.width, p.height, data_select, is_sh1106);
                    let display = Arc::new(display);
                    match p.bus {
                        DisplayBus::I2c => {
                            self.attach_i2c(component, &name, p.address, display.clone());
                        }
                        DisplayBus::Spi => self.attach_spi(component, &name, display.clone()),
                    }
                    display
                };
                self.state.displays.push((name, display));
            }
            PartKind::Dotstar(p) => {
                let strip = Arc::new(Dotstar::new(usize::from(p.count)));
                self.attach_spi(component, &name, strip.clone());
                self.state.lights.push((name, strip.lights.clone()));
            }
            PartKind::Hd44780(_) => {
                let names = ["rs", "en", "d4", "d5", "d6", "d7"];
                let Some(pins) = self.direct_pins(component, &name, names) else {
                    return;
                };
                let [register_select, enable, data @ ..] = pins;
                let lcd = Arc::new(Lcd::new(LcdPins {
                    register_select,
                    enable,
                    data,
                }));
                self.io.attach_watcher(&[enable], lcd.clone());
                self.state.texts.push((name, lcd));
            }
            PartKind::I2cSensor(p) => {
                let sensor = Arc::new(Sensor::new(p.model));
                self.attach_i2c(component, &name, p.address(), sensor.clone());
                for (input, (ending, kind, start)) in inputs(p.model).into_iter().enumerate() {
                    let mechanism = Mechanism::Sensor {
                        sensor: sensor.clone(),
                        input,
                    };
                    let name = format!("{name}.{ending}");
                    self.control(component, name, kind, start, mechanism);
                }
                if p.model == SensorModel::Neotrellis {
                    self.state.lights.push((name, sensor.lights.clone()));
                }
            }
            PartKind::Cd4051(_) => self.add_mux(component, &name),
            PartKind::Cd4021(_) => self.add_input_register(component, &name),
            PartKind::Hc595(_) => self.add_output_register(component, &name),
            PartKind::Mcp23017(p) => {
                let chip = Arc::new(Expander::default());
                self.attach_i2c(component, &name, p.address, chip.clone());
                // The pins follow `gnd`, `vcc`, `scl` and `sda`.
                let names = part.part.pins().into_iter().skip(4);
                let pins = names.map(|pin| {
                    let element = |which| {
                        let label = format!("{name}.{} {which}", pin.name);
                        self.element(&label).expect(expect)
                    };
                    let elements = ["high", "low", "pull-up"].map(element);
                    (self.node_at(component, &pin.name), elements)
                });
                let pins = pins.collect();
                self.chips.push(Chip::Expander { chip, pins });
            }
            PartKind::I2cDevice(p) => {
                let device = Arc::new(RegisterFile::default());
                self.attach_i2c(component, &name, p.address, device.clone());
                self.state.i2c_devices.push((name, device));
            }
            PartKind::SpiDevice(_) => {
                let device = Arc::new(SpiRecorder::default());
                self.attach_spi(component, &name, device.clone());
                self.state.spi_devices.push((name, device));
            }
            PartKind::Generic(p) => {
                for pin in &p.pins {
                    if let GenericRole::Output {
                        min_volts,
                        max_volts,
                    } = pin.role
                    {
                        let name = format!("{name}.{}", pin.name);
                        let element = self.element(&name).expect(expect);
                        self.add_voltage(component, name, element, min_volts, max_volts);
                    }
                }
            }
            PartKind::Resistor(_) | PartKind::Capacitor(_) | PartKind::AudioJack(_) => {}
        }
    }

    /// Adds an external voltage, set to 0 V or as close as it gets.
    fn add_voltage(&mut self, component: usize, name: String, element: usize, min: f64, max: f64) {
        let kind = ControlKind::Range {
            min,
            max,
            unit: "V",
        };
        let position = if max > min { -min / (max - min) } else { 0.0 };
        let mechanism = Mechanism::Source { element };
        self.control(component, name, kind, position.clamp(0.0, 1.0), mechanism);
    }

    fn add_mux(&mut self, component: usize, name: &str) {
        let line = |pin| Line {
            gpio: self.gpio_at(component, pin),
            high: AtomicBool::new(false),
        };
        let chip = Arc::new(Mux {
            inputs: std::array::from_fn(|_| Shared::new(0.0)),
            lines: ["a", "b", "c", "inh"].map(line),
        });
        if let Some(pin) = self.gpio_at(component, "common") {
            self.io.attach_source(pin, chip.clone());
        }
        let common = self.element(&format!("{name}.common"));
        self.chips.push(Chip::Mux {
            chip,
            inputs: std::array::from_fn(|i| self.node_at(component, &format!("x{i}"))),
            lines: ["a", "b", "c", "inh"].map(|pin| self.node_at(component, pin)),
            common: common.expect("a multiplexer has an output"),
        });
    }

    /// A CD4021 with those that are chained to it. Nothing happens for the others.
    fn add_input_register(&mut self, component: usize, name: &str) {
        let is_input = |part: &PartKind| matches!(part, PartKind::Cd4021(_));
        if self.follows_another(component, "q8", "ser", is_input) {
            return;
        }
        let Some([clock, latch, data]) = self.direct_pins(component, name, ["clk", "latch", "q8"])
        else {
            return;
        };
        let chain = self.chain(component, "ser", "q8", is_input);
        let pins = chain.iter().flat_map(|&chip| {
            let pins = (1..=8).rev();
            pins.map(move |pin| (chip, format!("p{pin}")))
        });
        let inputs = pins.map(|(chip, pin)| self.node_at(chip, &pin)).collect();
        let outputs = self.elements_of(&chain, &["q8"]);
        let chip = Arc::new(InputRegister {
            clock,
            latch,
            data,
            inputs: AtomicU64::new(0),
            state: AtomicU64::new(0),
        });
        self.io.attach_watcher(&[clock, latch], chip.clone());
        self.data_pins.push(data);
        self.chips.push(Chip::Inputs {
            chip,
            inputs,
            outputs,
        });
    }

    fn add_output_register(&mut self, component: usize, name: &str) {
        let is_output = |part: &PartKind| matches!(part, PartKind::Hc595(_));
        if self.follows_another(component, "ser", "qh2", is_output) {
            return;
        }
        let Some([data, clock, latch]) =
            self.direct_pins(component, name, ["ser", "srclk", "rclk"])
        else {
            return;
        };
        let chain = self.chain(component, "qh2", "ser", is_output);
        let outputs = self.elements_of(&chain, &["qa", "qb", "qc", "qd", "qe", "qf", "qg", "qh"]);
        let clear = Line {
            gpio: self.gpio_at(component, "clr"),
            high: AtomicBool::new(true),
        };
        let mut watched = vec![clock, latch];
        watched.extend(clear.gpio);
        let chip = Arc::new(OutputRegister {
            data,
            clock,
            latch,
            clear,
            state: AtomicU64::new(0),
            outputs: AtomicU64::new(0),
        });
        self.io.attach_watcher(&watched, chip.clone());
        self.chips.push(Chip::Outputs {
            chip,
            outputs,
            clear: self.node_at(component, "clr"),
            disable: self.node_at(component, "oe"),
        });
    }

    fn elements_of(&self, chips: &[usize], pins: &[&str]) -> Vec<usize> {
        let parts = &self.board.board().components;
        let labels = chips.iter().flat_map(|&chip| {
            let name = &parts[chip].reference;
            pins.iter().map(move |pin| format!("{name}.{pin}"))
        });
        labels
            .map(|label| {
                self.element(&label)
                    .expect("chips have an element per output")
            })
            .collect()
    }

    fn net_at(&self, component: usize, pin: &str) -> Option<usize> {
        let owner = Owner::Part(component);
        self.board.net_of(owner, self.board.find_pin(owner, pin)?)
    }

    /// Where a pin is in the circuit, connected or not.
    fn node_at(&self, component: usize, pin: &str) -> Node {
        let owner = Owner::Part(component);
        let index = self.board.find_pin(owner, pin).unwrap_or_default();
        let mut ports = self.circuit.circuit().ports().iter();
        let port = ports.find(|p| p.owner == owner && p.index == index);
        port.map_or(board_core::circuit::REFERENCE, |p| p.node)
    }

    /// The other chip of a kind whose pin `theirs` is wired to `mine`.
    fn neighbour(
        &self,
        component: usize,
        mine: &str,
        theirs: &str,
        is_kind: fn(&PartKind) -> bool,
    ) -> Option<usize> {
        let net = self.net_at(component, mine)?;
        let mut parts = self.board.board().components.iter().enumerate();
        let (index, _) = parts.find(|&(index, part)| {
            index != component && is_kind(&part.part) && self.net_at(index, theirs) == Some(net)
        })?;
        Some(index)
    }

    fn follows_another(
        &self,
        component: usize,
        mine: &str,
        theirs: &str,
        is_kind: fn(&PartKind) -> bool,
    ) -> bool {
        self.neighbour(component, mine, theirs, is_kind).is_some()
    }

    /// Up to 8 chips, starting with the one at the microcontroller.
    fn chain(
        &self,
        first: usize,
        mine: &str,
        theirs: &str,
        is_kind: fn(&PartKind) -> bool,
    ) -> Vec<usize> {
        let mut chain = vec![first];
        while let Some(next) = self.neighbour(chain[chain.len() - 1], mine, theirs, is_kind)
            && chain.len() < 8
            && !chain.contains(&next)
        {
            chain.push(next);
        }
        chain
    }

    fn gpio_at(&self, component: usize, pin: &str) -> Option<u16> {
        let pin = self.mcu_pin_at(component, pin)?;
        self.board.profile().gpio_number(pin)
    }

    /// GPIO numbers of pins that must be wired straight to the microcontroller.
    fn direct_pins<const N: usize>(
        &self,
        component: usize,
        name: &str,
        pins: [&str; N],
    ) -> Option<[u16; N]> {
        let found = pins.map(|pin| self.gpio_at(component, pin));
        let missing = pins.iter().zip(&found).find(|(_, gpio)| gpio.is_none());
        if let Some((pin, _)) = missing {
            let text =
                format!("{name}.{pin} is not wired to the Daisy, so {name} will not respond");
            self.io.log(LogSource::Info, text);
            return None;
        }
        Some(found.map(Option::unwrap_or_default))
    }

    fn attach_i2c(&self, component: usize, name: &str, address: u8, device: Arc<dyn I2cDevice>) {
        for bus in self.i2c_buses(component, name) {
            self.io.attach_i2c(bus, address, device.clone());
        }
    }

    fn attach_spi(&self, component: usize, name: &str, device: Arc<dyn SpiDevice>) {
        for bus in self.spi_buses(component, name) {
            let select = self.gpio_at(component, "cs");
            self.io.attach_spi(bus, select, device.clone());
        }
    }

    /// The MCU pin connected to a pin of a part.
    fn mcu_pin_at(&self, component: usize, pin: &str) -> Option<usize> {
        let net = self.net_at(component, pin)?;
        let mut pins = self.board.mcu_pins();
        pins.find(|&(index, _, _)| self.board.net_of(Owner::Mcu, index) == Some(net))
            .map(|(index, _, _)| index)
    }

    fn i2c_buses(&self, component: usize, name: &str) -> Vec<u8> {
        let lines = [("scl", PinMode::I2cScl), ("sda", PinMode::I2cSda)];
        self.buses(component, name, "I2C", &lines)
    }

    fn spi_buses(&self, component: usize, name: &str) -> Vec<u8> {
        let lines = [("sck", PinMode::SpiSck), ("mosi", PinMode::SpiMosi)];
        self.buses(component, name, "SPI", &lines)
    }

    /// Indices of all bus peripherals that can reach a part. A part answers
    /// whichever of them the firmware chooses to use.
    fn buses(&self, component: usize, name: &str, bus: &str, lines: &[(&str, PinMode)]) -> Vec<u8> {
        let profile = self.board.profile();
        let peripherals_on = |&(pin, mode): &(&str, PinMode)| -> Vec<String> {
            let Some(index) = self.mcu_pin_at(component, pin) else {
                return Vec::new();
            };
            let functions = profile.pins()[index].functions.iter();
            functions
                .filter(|f| f.mode == mode)
                .map(|f| f.peripheral.clone())
                .collect()
        };
        let mut common = peripherals_on(&lines[0]);
        for line in &lines[1..] {
            let others = peripherals_on(line);
            common.retain(|p| others.contains(p));
        }
        if common.is_empty() {
            let text = format!("{name} is not wired to any {bus} bus and will not respond");
            self.io.log(LogSource::Info, text);
        }
        let indices = common.iter().filter_map(|p| profile.bus_index(p));
        indices.collect()
    }

    fn finish(mut self) -> Workbench {
        let board = self.board;
        let mut outputs = Vec::new();
        let mut inputs = Vec::new();
        for (pin, _, config) in board.mcu_pins() {
            let Some(gpio) = board.profile().gpio_number(pin) else {
                continue;
            };
            let label = board.pin_ref(Owner::Mcu, pin).to_string();
            if let (Some(config), Some(element)) = (config, self.element(&label)) {
                outputs.push(Output {
                    element,
                    gpio,
                    mode: config.mode,
                });
            }
            // A net with nothing else on it leaves the pin unconnected.
            if let Some(net) = board.net_of(Owner::Mcu, pin)
                && board.pins_on_net(net) > 1
                && !self.data_pins.contains(&gpio)
            {
                inputs.push((gpio, Circuit::net_node(net)));
            }
        }
        let nets = board.board().nets.len();
        self.state.net_volts = (0..nets).map(|_| Shared::new(0.0)).collect();
        let mut workbench = Workbench {
            io: self.io,
            circuit: self.circuit,
            panel: Panel(Arc::new(self.state)),
            mechanisms: self.mechanisms,
            chips: self.chips,
            outputs,
            inputs,
            leds: self.leds,
        };
        workbench.step(0.0);
        workbench
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tapers_meet_at_the_ends() {
        for taper in [Taper::Linear, Taper::Log, Taper::ReverseLog] {
            assert!(resistance_fraction(taper, 0.0).abs() < 1e-12);
            assert!((resistance_fraction(taper, 1.0) - 1.0).abs() < 1e-12);
        }
        assert!((resistance_fraction(Taper::Log, 0.5) - 0.1).abs() < 1e-12);
        assert!((resistance_fraction(Taper::ReverseLog, 0.5) - 0.9).abs() < 1e-12);
    }
}
