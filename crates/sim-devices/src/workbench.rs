//! Connects controls, circuit and microcontroller.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use board_core::circuit::{Circuit, Coupling, LiveCircuit, Node};
use board_core::parts::{DisplayBus, GenericRole, RgbLed, Taper};
use board_core::resolve::Owner;
use board_core::{PartKind, PinMode, ResolvedBoard, ValidatedBoard};
use mcu_runtime::{LogSource, McuIo, PinUse};

use crate::automation::UnknownControl;
use crate::contacts::{Contact, Quadrature};
use crate::registers::{RegisterFile, SpiRecorder};
use crate::ssd1306::Ssd1306;

/// PWM pins that may share the circuit around one LED before its brightness
/// becomes an approximation.
const MAX_MIXED_PWM: usize = 4;
/// How long eyes take to follow a light, roughly.
const EYE_US: f64 = 40_000.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ControlKind {
    /// Position from 0 (fully left, or heel down) to 1.
    Knob,
    /// Position within the voltage range, from 0 to 1.
    Cv { min_volts: f64, max_volts: f64 },
    /// Pressed when 0.5 or more.
    Button,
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
struct Shared(AtomicU64);

impl Shared {
    fn new(value: f64) -> Self {
        Self(AtomicU64::new(value.to_bits()))
    }
    fn get(&self) -> f64 {
        f64::from_bits(self.0.load(Relaxed))
    }
    fn set(&self, value: f64) {
        self.0.store(value.to_bits(), Relaxed);
    }
}

#[derive(Default)]
struct PanelState {
    controls: Vec<(Control, Shared)>,
    /// LEDs by reference, with their average current in amperes, and with what an eye
    /// makes of it.
    leds: Vec<(String, Shared, Shared)>,
    displays: Vec<(String, Arc<Ssd1306>)>,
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

    pub fn displays(&self) -> impl Iterator<Item = (&str, &Arc<Ssd1306>)> {
        self.0.displays.iter().map(|(n, d)| (n.as_str(), d))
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

/// Simulates everything on a board except the microcontroller.
pub struct Workbench {
    io: Arc<McuIo>,
    circuit: LiveCircuit,
    panel: Panel,
    /// In the order of the panel's controls.
    mechanisms: Vec<Mechanism>,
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
                Mechanism::Button {
                    element,
                    contact,
                    normally_closed,
                } => {
                    let closed = contact.step((target >= 0.5) != *normally_closed, dt_us);
                    self.circuit.set(*element, f64::from(u8::from(closed)));
                }
                Mechanism::Encoder { a, b, quadrature } => {
                    let (closed_a, closed_b) = quadrature.step(target as i64, dt_us);
                    self.circuit.set(*a, f64::from(u8::from(closed_a)));
                    self.circuit.set(*b, f64::from(u8::from(closed_b)));
                }
            }
        }
        for output in &self.outputs {
            let level = self.io.output(output.gpio);
            let setting = if output.mode == PinMode::GpioOutOpenDrain {
                let in_use = self.io.pin_use(output.gpio).0 != PinUse::Unused;
                f64::from(u8::from(in_use && level < 0.5))
            } else {
                level
            };
            self.circuit.set(output.element, setting);
        }

        self.update_leds(dt_us);
        self.circuit.update();
        for &(gpio, node) in &self.inputs {
            self.io.set_input(gpio, self.circuit.volts(node));
        }
        for (net, volts) in self.panel.0.net_volts.iter().enumerate() {
            volts.set(self.circuit.volts(Circuit::net_node(net)));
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
                    self.circuit.set(element, f64::from(u8::from(on)));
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
                let data_select = (p.bus == DisplayBus::Spi)
                    .then(|| self.mcu_pin_at(component, "dc"))
                    .flatten()
                    .and_then(|pin| self.board.profile().gpio_number(pin));
                let display = Arc::new(Ssd1306::new(p.width, p.height, data_select));
                match p.bus {
                    DisplayBus::I2c => {
                        for bus in self.i2c_buses(component, &name) {
                            self.io.attach_i2c(bus, p.address, display.clone());
                        }
                    }
                    DisplayBus::Spi => {
                        for bus in self.spi_buses(component, &name) {
                            let select = self.chip_select(component);
                            self.io.attach_spi(bus, select, display.clone());
                        }
                    }
                }
                self.state.displays.push((name, display));
            }
            PartKind::I2cDevice(p) => {
                let device = Arc::new(RegisterFile::default());
                for bus in self.i2c_buses(component, &name) {
                    self.io.attach_i2c(bus, p.address, device.clone());
                }
                self.state.i2c_devices.push((name, device));
            }
            PartKind::SpiDevice(_) => {
                let device = Arc::new(SpiRecorder::default());
                for bus in self.spi_buses(component, &name) {
                    let select = self.chip_select(component);
                    self.io.attach_spi(bus, select, device.clone());
                }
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
        let kind = ControlKind::Cv {
            min_volts: min,
            max_volts: max,
        };
        let position = if max > min { -min / (max - min) } else { 0.0 };
        let mechanism = Mechanism::Source { element };
        self.control(component, name, kind, position.clamp(0.0, 1.0), mechanism);
    }

    /// The MCU pin connected to a pin of a part.
    fn mcu_pin_at(&self, component: usize, pin: &str) -> Option<usize> {
        let owner = Owner::Part(component);
        let net = self.board.net_of(owner, self.board.find_pin(owner, pin)?)?;
        let mut pins = self.board.mcu_pins();
        pins.find(|&(index, _, _)| self.board.net_of(Owner::Mcu, index) == Some(net))
            .map(|(index, _, _)| index)
    }

    fn chip_select(&self, component: usize) -> Option<u16> {
        let pin = self.mcu_pin_at(component, "cs")?;
        self.board.profile().gpio_number(pin)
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
