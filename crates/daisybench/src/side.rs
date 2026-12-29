//! The panels beside the board: parts to add, properties of the selection,
//! controls, pins and bus traffic.

use std::collections::{BTreeMap, VecDeque};

use board_core::kicad::parse_quantity;
use board_core::parts::{
    AudioJack, Capacitor, Cd4021, Cd4051, CvSource, DisplayBus, DisplayController, Dotstar,
    ExpressionPedal, GateSource, Generic, GenericPin, Hc595, Hd44780, I2cDevice, I2cSensor,
    JackDirection, Joystick, Led, LedCommon, Mcp23017, PotStyle, Potentiometer, Pushbutton,
    ResistiveKind, ResistiveSensor, Resistor, RgbLed, RotaryEncoder, SensorModel, SpiDevice,
    Ssd1306, Taper, ToggleSwitch,
};
use board_core::resolve::Owner;
use board_core::{McuPinKind, PartKind, PinConfig, PinMode, PinRef, Pull};
use eframe::egui::containers::menu::{MenuButton, MenuConfig};
use eframe::egui::{
    Color32, ComboBox, DragValue, Grid, PopupCloseBehavior, RichText, ScrollArea, Slider, TextEdit,
    Ui, Widget,
};
use mcu_runtime::{MainState, PinUse, Project};
use sim_devices::{ControlKind, Curve, Waveform};

use crate::bench::Bench;
use crate::canvas::{self, Canvas, Selection, engineering, mode_name, pin_uses};
use crate::daisy::{Daisy, Wish};
use crate::document::{Document, PinId, part_title};
use crate::theme;

/// SPI bytes kept for display.
const MAX_TRAFFIC: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Properties,
    Controls,
    Pins,
    Buses,
    /// The real one.
    Daisy,
}

#[derive(Default)]
pub struct Side {
    pub tab: Tab,
    /// What is being typed into a name field: its owner and the text.
    name: Option<(String, String)>,
    all_pins: bool,
    traffic: BTreeMap<String, VecDeque<u8>>,
    register: u8,
}

/// What the rest of the window should do.
#[derive(Default)]
pub struct Outcome {
    pub error: Option<String>,
    pub probe: Option<PinRef>,
    /// A display to show in a window of its own.
    pub preview: Option<String>,
    pub daisy: Option<Wish>,
}

impl Outcome {
    fn check(&mut self, result: Result<(), String>) {
        if let Err(error) = result {
            self.error = Some(error);
        }
    }
}

/// The parts to choose from, by purpose.
fn catalog() -> Vec<(&'static str, Vec<PartKind>)> {
    let spi_display = Ssd1306 {
        bus: DisplayBus::Spi,
        ..Default::default()
    };
    let output = AudioJack {
        direction: JackDirection::Output,
        ..Default::default()
    };
    let pin = |name: &str| GenericPin {
        name: name.to_owned(),
        role: Default::default(),
    };
    let slider = Potentiometer {
        style: PotStyle::Slider,
        ..Default::default()
    };
    let force = ResistiveSensor {
        senses: ResistiveKind::Force,
        ..Default::default()
    };
    let module = |model| {
        PartKind::I2cSensor(I2cSensor {
            model,
            ..Default::default()
        })
    };
    let mut sensors = vec![
        PartKind::ResistiveSensor(ResistiveSensor::default()),
        PartKind::ResistiveSensor(force),
    ];
    sensors.extend(SensorModel::ALL.map(module));
    vec![
        (
            "Controls",
            vec![
                PartKind::Potentiometer(Potentiometer::default()),
                PartKind::Potentiometer(slider),
                PartKind::Pushbutton(Pushbutton::default()),
                PartKind::ToggleSwitch(ToggleSwitch::default()),
                PartKind::RotaryEncoder(RotaryEncoder::default()),
                PartKind::Joystick(Joystick::default()),
                PartKind::ExpressionPedal(ExpressionPedal::default()),
                PartKind::CvSource(CvSource::default()),
                PartKind::GateSource(GateSource::default()),
            ],
        ),
        ("Sensors", sensors),
        (
            "Indicators",
            vec![
                PartKind::Led(Led::default()),
                PartKind::RgbLed(RgbLed::default()),
                PartKind::Dotstar(Dotstar::default()),
                PartKind::Ssd1306(Ssd1306::default()),
                PartKind::Ssd1306(spi_display),
                PartKind::Hd44780(Hd44780::default()),
            ],
        ),
        (
            "More pins",
            vec![
                PartKind::Cd4051(Cd4051::default()),
                PartKind::Cd4021(Cd4021::default()),
                PartKind::Hc595(Hc595::default()),
                PartKind::Mcp23017(Mcp23017::default()),
            ],
        ),
        (
            "Passive",
            vec![
                PartKind::Resistor(Resistor { ohms: 10_000.0 }),
                PartKind::Capacitor(Capacitor { farads: 100e-9 }),
            ],
        ),
        (
            "Connections",
            vec![
                PartKind::AudioJack(AudioJack::default()),
                PartKind::AudioJack(output),
                PartKind::I2cDevice(I2cDevice {
                    address: 0x40,
                    min_supply_volts: 3.0,
                    max_supply_volts: 3.6,
                    onboard_pullup_ohms: None,
                }),
                PartKind::SpiDevice(SpiDevice::default()),
                PartKind::Generic(Generic {
                    description: None,
                    pins: vec![pin("1"), pin("2")],
                }),
            ],
        ),
    ]
}

/// Buttons for adding parts. Returns the one chosen.
pub fn palette(ui: &mut Ui) -> Option<PartKind> {
    let mut chosen = None;
    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for (title, parts) in catalog() {
                ui.add_space(6.0);
                ui.label(RichText::new(title).small().color(theme::DIM));
                for part in parts {
                    let title = match &part {
                        PartKind::AudioJack(j) if j.direction == JackDirection::Output => {
                            "Audio output"
                        }
                        PartKind::AudioJack(_) => "Audio input",
                        _ => part_title(&part),
                    };
                    let button = eframe::egui::Button::new(title);
                    let size = [ui.available_width(), 22.0];
                    if ui.add_sized(size, button).clicked() {
                        chosen = Some(part);
                    }
                }
            }
            // Room below the last one, at the end of the list.
            ui.add_space(14.0);
        });
    chosen
}

impl Side {
    pub fn ui(
        &mut self,
        ui: &mut Ui,
        document: &mut Document,
        canvas: &mut Canvas,
        bench: Option<&mut Bench>,
        (daisy, project): (&mut Daisy, Option<&Project>),
        locked: bool,
    ) -> Outcome {
        let mut outcome = Outcome::default();
        theme::header(ui, |ui| {
            for (tab, title) in [
                (Tab::Properties, "Properties"),
                (Tab::Controls, "Controls"),
                (Tab::Pins, "Pins"),
                (Tab::Buses, "Buses"),
                (Tab::Daisy, "Daisy"),
            ] {
                ui.selectable_value(&mut self.tab, tab, title);
            }
        });
        ScrollArea::vertical()
            .id_salt(self.tab as u8)
            .auto_shrink([false, false])
            .show(ui, |ui| match (self.tab, bench) {
                (Tab::Properties, bench) => {
                    let bench = bench.as_deref();
                    ui.add_enabled_ui(!locked, |ui| {
                        self.properties(ui, document, canvas, bench, &mut outcome);
                    });
                }
                (Tab::Daisy, _) => outcome.daisy = daisy.ui(ui, project),
                (_, None) => {
                    ui.label("Open a project to run it.");
                }
                (Tab::Controls, Some(bench)) => controls(ui, document, bench),
                (Tab::Pins, Some(bench)) => self.pins(ui, document, bench, &mut outcome),
                (Tab::Buses, Some(bench)) => self.buses(ui, bench),
            });
        outcome
    }

    // --- Properties ----------------------------------------------------------

    /// A text field that takes effect when it is left. Returns the new text.
    fn name_field(&mut self, ui: &mut Ui, title: &str, key: &str, current: &str) -> Option<String> {
        let title = ui.label(title);
        let mut text = match &self.name {
            Some((owner, text)) if owner == key => text.clone(),
            _ => current.to_owned(),
        };
        let field = TextEdit::singleline(&mut text).desired_width(130.0);
        let response = field.ui(ui).labelled_by(title.id);
        if response.lost_focus() {
            self.name = None;
            return (text != current).then_some(text);
        }
        if response.has_focus() {
            self.name = Some((key.to_owned(), text));
        }
        None
    }

    fn properties(
        &mut self,
        ui: &mut Ui,
        document: &mut Document,
        canvas: &mut Canvas,
        bench: Option<&Bench>,
        outcome: &mut Outcome,
    ) {
        match canvas.selection.clone() {
            Selection::Nothing => {
                let name = document.board().name.clone();
                ui.heading(&name);
                ui.horizontal(|ui| {
                    if let Some(new) = self.name_field(ui, "Name", "board name", &name) {
                        document.set_name(new.trim());
                    }
                });
                if let Some(outline) = &document.board().outline {
                    ui.label(format!("On a {}, which is wired up already.", outline.name));
                }
                if let Some(description) = &document.board().description {
                    ui.label(description);
                }
                ui.add_space(8.0);
                for tip in [
                    "Drag from pin to pin to connect them.",
                    "Drag a part to move it, and press R to turn it.",
                    "Click a part, pin or wire to see its properties here. Delete removes it.",
                    "Drag a knob up or down to turn it. Hold Shift for small steps.",
                    "Right-click a button to hold it down.",
                    "The mouse wheel zooms; drag the background to move around.",
                ] {
                    ui.label(RichText::new(format!("• {tip}")).color(theme::DIM));
                }
            }
            Selection::Part(name) => {
                let Some(owner) = document.owner(&name) else {
                    canvas.selection = Selection::Nothing;
                    return;
                };
                self.part(ui, document, canvas, owner, &name, bench, outcome);
            }
            Selection::Pin(name) => {
                let Some(pin) = document.locate(&name) else {
                    canvas.selection = Selection::Nothing;
                    return;
                };
                self.pin(ui, document, pin, &name, bench, outcome);
            }
            Selection::Wire { net, from, to } => {
                let nets = &document.board().nets;
                let Some(index) = nets.iter().position(|n| n.name == net) else {
                    canvas.selection = Selection::Nothing;
                    return;
                };
                ui.heading("Wire");
                ui.label(format!("{from} to {to}"));
                if ui.button("Cut this wire").clicked() {
                    canvas.delete_selection();
                }
                ui.separator();
                if let Some(renamed) = self.net(ui, document, index, bench, outcome) {
                    let net = renamed;
                    canvas.selection = Selection::Wire { net, from, to };
                }
            }
        }
    }

    #[expect(clippy::too_many_arguments, reason = "borrowed separately")]
    fn part(
        &mut self,
        ui: &mut Ui,
        document: &mut Document,
        canvas: &mut Canvas,
        owner: Owner,
        name: &str,
        bench: Option<&Bench>,
        outcome: &mut Outcome,
    ) {
        ui.heading(canvas::describe(document, owner));
        ui.horizontal(|ui| {
            if let Some(new) = self.name_field(ui, "Name", name, name) {
                let result = document.rename(name, &new);
                if result.is_ok() {
                    canvas.selection = Selection::Part(new.trim().to_owned());
                }
                outcome.check(result);
            }
        });
        if let Owner::Part(index) = owner {
            let mut part = document.board().components[index].part.clone();
            Grid::new("parameters").num_columns(2).show(ui, |ui| {
                parameters(ui, &mut part);
            });
            if part != document.board().components[index].part {
                document.set_part(name, part);
            }
            // A drag that has ended can be undone on its own.
            if ui.input(|i| i.pointer.any_released()) {
                document.end_change();
            }
            ui.horizontal(|ui| {
                if matches!(
                    document.board().components[index].part,
                    PartKind::Ssd1306(_)
                ) && ui.button("Show in a window").clicked()
                {
                    outcome.preview = Some(name.to_owned());
                }
                if ui.button("Delete").clicked() {
                    canvas.delete_selection();
                }
            });
        }
        ui.separator();
        ui.label(RichText::new("Connections").color(theme::DIM));
        let wiring = document.wiring();
        let count = document.footprint(owner).pins.len();
        Grid::new("connections")
            .num_columns(3)
            .striped(true)
            .show(ui, |ui| {
                for index in 0..count {
                    let pin = (owner, index);
                    let net = wiring.iter().position(|pins| pins.contains(&pin));
                    if owner == Owner::Mcu && net.is_none() {
                        continue;
                    }
                    let name = document.pin_ref(pin);
                    if ui.link(&name.pin).clicked() {
                        canvas.selection = Selection::Pin(name.clone());
                    }
                    match net {
                        Some(net) => ui.label(&document.board().nets[net].name),
                        None => ui.label(RichText::new("not connected").color(theme::DIM)),
                    };
                    volts(ui, bench.and_then(|b| b.pin_volts(document, &name)));
                    ui.end_row();
                }
            });
    }

    fn pin(
        &mut self,
        ui: &mut Ui,
        document: &mut Document,
        pin: PinId,
        name: &PinRef,
        bench: Option<&Bench>,
        outcome: &mut Outcome,
    ) {
        ui.heading(format!("Pin {name}"));
        volts(ui, bench.and_then(|b| b.pin_volts(document, name)));
        if ui.button("Show on pin scope").clicked() {
            outcome.probe = Some(name.clone());
        }
        let io = pin.0 == Owner::Mcu
            && document
                .profile()
                .is_some_and(|p| matches!(p.pins()[pin.1].kind, McuPinKind::Io { .. }));
        if io {
            ui.separator();
            self.pin_use(ui, document, pin.1);
        }
        ui.separator();
        match document.net_of(pin) {
            Some(net) => {
                self.net(ui, document, net, bench, outcome);
                if ui.button("Disconnect this pin").clicked() {
                    document.disconnect(pin);
                }
            }
            None => {
                ui.label("Not connected. Drag from it to another pin.");
            }
        }
    }

    /// How the firmware uses a pin of the MCU, according to the board.
    fn pin_use(&mut self, ui: &mut Ui, document: &mut Document, pin: usize) {
        let current = document.pin_config(pin).cloned();
        let uses = pin_uses(document, pin);
        let same = |config: &Option<PinConfig>| match (config, &current) {
            (None, None) => true,
            (Some(a), Some(b)) => a.mode == b.mode && a.pull == b.pull,
            _ => false,
        };
        let title = uses.iter().find(|(_, c)| same(c)).map(|(t, _)| t.clone());
        ui.horizontal(|ui| {
            let label = ui.label("Used as").id;
            ComboBox::from_id_salt("use")
                .selected_text(title.unwrap_or_default())
                .width(180.0)
                .show_ui(ui, |ui| {
                    for (title, config) in uses {
                        if ui.selectable_label(same(&config), title).clicked() {
                            let label = current.as_ref().and_then(|c| c.label.clone());
                            let config = config.map(|c| PinConfig { label, ..c });
                            document.set_pin_config(pin, config);
                            document.end_change();
                        }
                    }
                })
                .response
                .labelled_by(label);
        });
        if let Some(config) = current {
            ui.horizontal(|ui| {
                let label = config.label.clone().unwrap_or_default();
                let key = format!("label {pin}");
                if let Some(new) = self.name_field(ui, "Label", &key, &label) {
                    let label = Some(new.trim().to_owned()).filter(|l| !l.is_empty());
                    document.set_pin_config(pin, Some(PinConfig { label, ..config }));
                    document.end_change();
                }
            });
        }
    }

    /// Returns the new name if it was changed.
    fn net(
        &mut self,
        ui: &mut Ui,
        document: &mut Document,
        index: usize,
        bench: Option<&Bench>,
        outcome: &mut Outcome,
    ) -> Option<String> {
        let net = document.board().nets[index].clone();
        let mut renamed = None;
        ui.horizontal(|ui| {
            let key = format!("net {}", net.name);
            if let Some(new) = self.name_field(ui, "Net", &key, &net.name) {
                let result = document.rename_net(index, &new);
                if result.is_ok() {
                    renamed = Some(new.trim().to_owned());
                }
                outcome.check(result);
            }
            volts(ui, bench.and_then(|b| b.net_volts(&net.name)));
        });
        ui.horizontal(|ui| {
            let mut supply = net.rail_volts.is_some();
            let hint = "Fed from outside: a battery, a power supply, or ground at 0 V";
            if ui
                .checkbox(&mut supply, "Supply")
                .on_hover_text(hint)
                .changed()
            {
                document.set_rail(index, supply.then_some(0.0));
                document.end_change();
            }
            if let Some(mut volts) = net.rail_volts {
                let drag = DragValue::new(&mut volts).speed(0.1).suffix(" V");
                if ui.add(drag).changed() {
                    document.set_rail(index, Some(volts));
                }
            }
        });
        let pins: Vec<_> = net.pins.iter().map(ToString::to_string).collect();
        ui.label(RichText::new(pins.join(", ")).color(theme::DIM));
        renamed
    }

    // --- Pins ----------------------------------------------------------------

    fn pins(&mut self, ui: &mut Ui, document: &mut Document, bench: &Bench, outcome: &mut Outcome) {
        let status = bench.live.firmware.status();
        if let Some(format) = status.format {
            let state = match status.main_state {
                Some(MainState::Running) => "running",
                Some(MainState::Returned) => "main has returned",
                Some(MainState::Crashed) => "crashed",
                Some(MainState::Stopped | MainState::Killed) | None => "stopped",
            };
            let audio = match format.running {
                true => format!(
                    "Audio at {:.0} Hz in blocks of {}.",
                    format.sample_rate, format.block_size
                ),
                false => "No audio.".to_owned(),
            };
            ui.label(format!("{audio} Main loop: {state}."));
        }
        let mismatches = bench.pin_mismatches(document);
        if !mismatches.is_empty() {
            ui.colored_label(
                theme::WARNING,
                format!(
                    "The board and the firmware disagree about {} pins.",
                    mismatches.len()
                ),
            );
            let hint = "Changes the board's notes on how the firmware uses its pins";
            if ui
                .button("Take over from the firmware")
                .on_hover_text(hint)
                .clicked()
            {
                document.adopt_pins(&mismatches);
            }
        }
        ui.checkbox(&mut self.all_pins, "Show unused pins");
        ui.separator();

        let Some(profile) = document.profile() else {
            return;
        };
        let logic_volts = profile.logic_volts();
        let io = bench.live.io();
        Grid::new("pins")
            .num_columns(4)
            .striped(true)
            .show(ui, |ui| {
                for title in ["Pin", "Used as", "Volts", "Register"] {
                    ui.label(RichText::new(title).color(theme::DIM));
                }
                ui.end_row();
                for (index, pad) in profile.pins().iter().enumerate() {
                    let Some(gpio) = profile.gpio_number(index) else {
                        continue;
                    };
                    let (use_, pull) = io.pin_use(gpio);
                    if use_ == PinUse::Unused && !self.all_pins {
                        continue;
                    }
                    let label = document.pin_config(index).and_then(|c| c.label.clone());
                    let name = document.pin_ref((Owner::Mcu, index));
                    let text = match &label {
                        Some(label) => format!("{}  {label}", pad.name),
                        None => pad.name.clone(),
                    };
                    let hint = "Click to show this pin on the scope";
                    if ui.link(text).on_hover_text(hint).clicked() {
                        outcome.probe = Some(name.clone());
                    }
                    let wrong = mismatches.iter().find(|m| m.pin == pad.name);
                    let (text, register) = describe_pin(
                        use_,
                        pull,
                        bench.pin_volts(document, &name),
                        io.output(gpio),
                        logic_volts,
                    );
                    match wrong {
                        Some(wrong) => ui
                            .colored_label(theme::WARNING, text)
                            .on_hover_text(wrong.to_string()),
                        None => ui.label(text),
                    };
                    volts(ui, bench.pin_volts(document, &name));
                    ui.monospace(register);
                    ui.end_row();
                }
            });
    }

    // --- Buses ---------------------------------------------------------------

    fn buses(&mut self, ui: &mut Ui, bench: &Bench) {
        let mut empty = true;
        for (name, device) in bench.panel.i2c_devices() {
            empty = false;
            ui.heading(name);
            ui.horizontal(|ui| {
                ui.label("Register");
                ui.add(DragValue::new(&mut self.register).hexadecimal(2, false, false));
                let mut value = device.get(self.register);
                ui.label("Value");
                if ui
                    .add(DragValue::new(&mut value).hexadecimal(2, false, false))
                    .changed()
                {
                    device.set(self.register, value);
                }
            });
            let mut dump = String::from("     0  1  2  3  4  5  6  7  8  9  a  b  c  d  e  f\n");
            for row in 0..16_u8 {
                let bytes = (0..16).map(|column| format!("{:02x}", device.get(16 * row + column)));
                dump += &format!(
                    "{:02x}  {}\n",
                    16 * row,
                    bytes.collect::<Vec<_>>().join(" ")
                );
            }
            ui.add(
                eframe::egui::Label::new(RichText::new(dump).monospace().size(10.5))
                    .wrap_mode(eframe::egui::TextWrapMode::Extend),
            );
        }
        for (name, device) in bench.panel.spi_devices() {
            empty = false;
            let traffic = self.traffic.entry(name.to_owned()).or_default();
            traffic.extend(device.take_received());
            let excess = traffic.len().saturating_sub(MAX_TRAFFIC);
            traffic.drain(..excess);
            ui.heading(name);
            ui.label("Received from the firmware");
            let bytes: Vec<String> = traffic.iter().map(|b| format!("{b:02x}")).collect();
            let rows: Vec<String> = bytes.chunks(16).map(|row| row.join(" ")).collect();
            ui.label(RichText::new(rows.join("\n")).monospace().size(10.5));
        }
        if empty {
            ui.label("Registers of I2C devices and bytes sent to SPI devices appear here.");
            ui.label("Displays are shown on the board.");
        }
    }
}

/// How a pin is used, and what the firmware sees or sets.
fn describe_pin(
    use_: PinUse,
    pull: Pull,
    volts: Option<f64>,
    output: f64,
    logic_volts: f64,
) -> (String, String) {
    let mode = match use_ {
        PinUse::Unused => return ("nothing".to_owned(), String::new()),
        PinUse::SdCard => return ("SD card".to_owned(), String::new()),
        PinUse::Mode(mode) => mode,
    };
    let mut text = mode_name(mode).to_owned();
    match pull {
        Pull::None => {}
        Pull::Up => text += ", pull-up",
        Pull::Down => text += ", pull-down",
    }
    let share = volts.map(|v| (v / logic_volts).clamp(0.0, 1.0));
    let register = match mode {
        PinMode::Adc => {
            let raw = (share.unwrap_or(0.0) * 65_535.0).round();
            format!("{:#06x} {raw:5}", raw as u32)
        }
        PinMode::Pwm => format!("{:.1} %", 100.0 * output),
        PinMode::Dac => format!("{:.0}", 4095.0 * output),
        PinMode::GpioIn => match share {
            Some(share) => (if share > 0.5 { "1" } else { "0" }).to_owned(),
            None => (if pull == Pull::Up { "1" } else { "0" }).to_owned(),
        },
        PinMode::GpioOut | PinMode::GpioOutOpenDrain => {
            (if output > 0.5 { "1" } else { "0" }).to_owned()
        }
        _ => String::new(),
    };
    (text, register)
}

fn volts(ui: &mut Ui, volts: Option<f64>) {
    let text = volts.map_or_else(String::new, |v| format!("{v:.2} V"));
    ui.label(RichText::new(text).monospace());
}

// --- Controls ----------------------------------------------------------------

fn controls(ui: &mut Ui, document: &Document, bench: &mut Bench) {
    let panel = bench.panel.clone();
    let mut changes = Vec::new();
    for (index, control) in panel.controls().enumerate() {
        let lane = bench.lane(&control.name).cloned();
        let label = control_label(document, control.component, &control.name);
        ui.horizontal(|ui| {
            ui.strong(&control.name);
            ui.label(RichText::new(label).color(theme::DIM));
        });
        ui.horizontal(|ui| {
            let mut value = panel.value(index);
            match control.kind {
                ControlKind::Knob | ControlKind::Range { .. } => {
                    let mut slider = Slider::new(&mut value, 0.0..=1.0)
                        .custom_formatter(|v, _| format!("{:.0} %", 100.0 * v))
                        .custom_parser(|text| {
                            let percent: f64 = text.trim_end_matches(['%', ' ']).parse().ok()?;
                            Some(percent / 100.0)
                        });
                    if let ControlKind::Range { min, max, unit } = control.kind {
                        let span = max - min;
                        slider = slider
                            .custom_formatter(move |v, _| {
                                theme::reading(min + v * span, span, unit)
                            })
                            .custom_parser(move |text| {
                                let number = text.trim().trim_end_matches(unit).trim();
                                Some((number.parse::<f64>().ok()? - min) / span)
                            });
                    }
                    if ui.add_enabled(lane.is_none(), slider).changed() {
                        panel.set(index, value);
                    }
                }
                ControlKind::Button => {
                    let mut pressed = value >= 0.5;
                    if ui.toggle_value(&mut pressed, "Pressed").changed() {
                        panel.set(index, f64::from(u8::from(pressed)));
                    }
                }
                ControlKind::Toggle { positions } => {
                    for (end, title) in [(0.0, "a"), (0.5, "Off"), (1.0, "b")] {
                        if positions < 3 && end == 0.5 {
                            continue;
                        }
                        if ui.selectable_label(value == end, title).clicked() {
                            panel.set(index, end);
                        }
                    }
                }
                ControlKind::Encoder => {
                    if ui.button("−").clicked() {
                        panel.set(index, value - 1.0);
                    }
                    ui.monospace(format!("{value:4.0}"));
                    if ui.button("+").clicked() {
                        panel.set(index, value + 1.0);
                    }
                }
            }
            if let Some(change) = lane_menu(ui, &control.name, lane) {
                changes.push((control.name.clone(), change));
            }
        });
        ui.add_space(4.0);
    }
    if panel.controls().len() == 0 {
        ui.label("This board has no controls yet. Add some from the list on the left.");
    }
    for (name, curve) in changes {
        bench.set_lane(&name, curve);
    }
}

/// Label of the MCU pin that a control leads to.
fn control_label(document: &Document, component: usize, name: &str) -> String {
    let board = document.board();
    let Some(part) = board.components.get(component) else {
        return String::new();
    };
    if name.ends_with(".switch") {
        return "press".to_owned();
    }
    if name.contains('.') {
        return part_title(&part.part).to_owned();
    }
    let caption = canvas::caption(document, Owner::Part(component));
    if caption.is_empty() {
        part_title(&part.part).to_owned()
    } else {
        caption
    }
}

/// Lets a control move by itself. Returns the change, if there is one.
fn lane_menu(ui: &mut Ui, name: &str, lane: Option<Curve>) -> Option<Option<Curve>> {
    let color = if lane.is_some() {
        theme::ACCENT
    } else {
        theme::DIM
    };
    let mut change = None;
    let title = RichText::new("Automate").color(color).small();
    ui.push_id(name, |ui| {
        // Stays open while it is used.
        let config = MenuConfig::new().close_behavior(PopupCloseBehavior::CloseOnClickOutside);
        MenuButton::new(title).config(config).ui(ui, |ui| {
            let (mut waveform, mut hz, mut from, mut to) = match &lane {
                Some(Curve::Lfo {
                    waveform,
                    hz,
                    from,
                    to,
                    ..
                }) => (*waveform, *hz, *from, *to),
                _ => (Waveform::Sine, 0.5, 0.0, 1.0),
            };
            let mut start = false;
            ui.horizontal(|ui| {
                for (kind, title) in [
                    (Waveform::Sine, "Sine"),
                    (Waveform::Triangle, "Triangle"),
                    (Waveform::Saw, "Saw"),
                    (Waveform::Square, "Square"),
                ] {
                    start |= ui.selectable_value(&mut waveform, kind, title).clicked();
                }
            });
            let rate = Slider::new(&mut hz, 0.02..=20.0).logarithmic(true);
            start |= ui.add(rate.suffix(" Hz").text("Rate")).changed();
            start |= ui
                .add(Slider::new(&mut from, 0.0..=1.0).text("From"))
                .changed();
            start |= ui.add(Slider::new(&mut to, 0.0..=1.0).text("To")).changed();
            ui.horizontal(|ui| {
                if lane.is_none() {
                    start |= ui.button("Start").clicked();
                } else if ui.button("Stop").clicked() {
                    change = Some(None);
                }
            });
            if start {
                change = Some(Some(Curve::Lfo {
                    waveform,
                    hz,
                    from,
                    to,
                    phase: 0.0,
                }));
            }
        });
    });
    change
}

// --- Parameters --------------------------------------------------------------

fn quantity(ui: &mut Ui, title: &str, value: &mut f64, unit: &str) {
    ui.label(title);
    let speed = 0.01 * value.abs().max(1e-15);
    let hint = "Drag, or click to type, e.g. 4k7 or 100n";
    ui.add(
        DragValue::new(value)
            .speed(speed)
            .range(0.0..=1e12)
            .suffix(unit)
            .custom_formatter(|value, _| engineering(value))
            .custom_parser(parse_quantity),
    )
    .on_hover_text(hint);
    ui.end_row();
}

fn number(ui: &mut Ui, title: &str, value: &mut f64, speed: f64, suffix: &str) {
    ui.label(title);
    ui.add(DragValue::new(value).speed(speed).suffix(suffix));
    ui.end_row();
}

fn choice<T: PartialEq + Copy>(
    ui: &mut Ui,
    title: &str,
    value: &mut T,
    options: &[(T, &'static str)],
) {
    let label = ui.label(title).id;
    let current = options.iter().find(|(v, _)| v == value).map_or("", |o| o.1);
    ComboBox::from_id_salt(title)
        .selected_text(current)
        .show_ui(ui, |ui| {
            for (option, name) in options {
                ui.selectable_value(value, *option, *name);
            }
        })
        .response
        .labelled_by(label);
    ui.end_row();
}

fn address(ui: &mut Ui, value: &mut u8) {
    ui.label("I2C address");
    ui.add(
        DragValue::new(value)
            .range(0..=0x7f)
            .hexadecimal(2, false, false)
            .prefix("0x"),
    );
    ui.end_row();
}

fn pullups(ui: &mut Ui, ohms: &mut Option<f64>) {
    ui.label("Pull-ups fitted");
    ui.horizontal(|ui| {
        let mut fitted = ohms.is_some();
        if ui.checkbox(&mut fitted, "").changed() {
            *ohms = fitted.then_some(4_700.0);
        }
        if let Some(ohms) = ohms {
            let speed = 0.01 * *ohms;
            ui.add(
                DragValue::new(ohms)
                    .speed(speed)
                    .range(1.0..=1e6)
                    .suffix("Ω")
                    .custom_formatter(|value, _| engineering(value))
                    .custom_parser(parse_quantity),
            );
        }
    });
    ui.end_row();
}

fn parameters(ui: &mut Ui, part: &mut PartKind) {
    match part {
        PartKind::Resistor(p) => quantity(ui, "Resistance", &mut p.ohms, "Ω"),
        PartKind::Capacitor(p) => quantity(ui, "Capacitance", &mut p.farads, "F"),
        PartKind::Potentiometer(p) => {
            let styles = [(PotStyle::Rotary, "Knob"), (PotStyle::Slider, "Slider")];
            choice(ui, "Looks like", &mut p.style, &styles);
            quantity(ui, "Resistance", &mut p.ohms, "Ω");
            let tapers = [
                (Taper::Linear, "Linear"),
                (Taper::Log, "Logarithmic"),
                (Taper::ReverseLog, "Reverse log"),
            ];
            choice(ui, "Taper", &mut p.taper, &tapers);
        }
        PartKind::ExpressionPedal(p) => {
            quantity(ui, "Resistance", &mut p.ohms, "Ω");
            quantity(ui, "In series with tip", &mut p.tip_series_ohms, "Ω");
        }
        PartKind::CvSource(p) => {
            number(ui, "Lowest", &mut p.min_volts, 0.05, " V");
            number(ui, "Highest", &mut p.max_volts, 0.05, " V");
            quantity(ui, "Output resistance", &mut p.output_ohms, "Ω");
        }
        PartKind::GateSource(p) => {
            number(ui, "High level", &mut p.high_volts, 0.05, " V");
            quantity(ui, "Output resistance", &mut p.output_ohms, "Ω");
        }
        PartKind::ResistiveSensor(p) => {
            let kinds = [
                (ResistiveKind::Light, "Light"),
                (ResistiveKind::Force, "Force"),
            ];
            choice(ui, "Reacts to", &mut p.senses, &kinds);
            let (dark, bright) = match p.senses {
                ResistiveKind::Light => ("In the dark", "In bright light"),
                ResistiveKind::Force => ("Untouched", "Pressed hard"),
            };
            quantity(ui, dark, &mut p.max_ohms, "Ω");
            quantity(ui, bright, &mut p.min_ohms, "Ω");
        }
        PartKind::Joystick(p) => {
            quantity(ui, "Resistance", &mut p.ohms, "Ω");
            number(ui, "Bounces for", &mut p.bounce_ms, 0.1, " ms");
        }
        PartKind::ToggleSwitch(p) => {
            let kinds = [(2, "On – on"), (3, "On – off – on")];
            choice(ui, "Positions", &mut p.positions, &kinds);
            number(ui, "Bounces for", &mut p.bounce_ms, 0.1, " ms");
        }
        PartKind::Dotstar(p) => {
            ui.label("LEDs");
            ui.add(DragValue::new(&mut p.count).range(1..=64));
            ui.end_row();
        }
        PartKind::I2cSensor(p) => {
            let models = SensorModel::ALL.map(|model| (model, model.title()));
            let before = p.model;
            choice(ui, "Module", &mut p.model, &models);
            if p.model != before {
                p.address = None;
            }
            let mut chosen = p.address();
            address(ui, &mut chosen);
            p.address = (chosen != p.model.default_address()).then_some(chosen);
            pullups(ui, &mut p.onboard_pullup_ohms);
        }
        PartKind::Mcp23017(p) => {
            address(ui, &mut p.address);
            pullups(ui, &mut p.onboard_pullup_ohms);
        }
        PartKind::Hd44780(_) | PartKind::Cd4051(_) | PartKind::Cd4021(_) | PartKind::Hc595(_) => {}
        PartKind::Pushbutton(p) => {
            ui.label("Normally closed");
            ui.checkbox(&mut p.normally_closed, "");
            ui.end_row();
            number(ui, "Bounces for", &mut p.bounce_ms, 0.1, " ms");
        }
        PartKind::RotaryEncoder(p) => {
            ui.label("Steps per turn");
            ui.add(DragValue::new(&mut p.detents).range(1..=200));
            ui.end_row();
            number(ui, "Bounces for", &mut p.bounce_ms, 0.1, " ms");
        }
        PartKind::Led(p) => {
            number(ui, "Forward voltage", &mut p.forward_volts, 0.02, " V");
            ui.label("Colour");
            let color = theme::parse_color(&p.color).unwrap_or(Color32::RED);
            let mut rgb = [color.r(), color.g(), color.b()];
            if ui.color_edit_button_srgb(&mut rgb).changed() {
                let [r, g, b] = rgb;
                p.color = format!("#{r:02x}{g:02x}{b:02x}");
            }
            ui.end_row();
        }
        PartKind::RgbLed(p) => {
            let sides = [
                (LedCommon::Anode, "Anode (+)"),
                (LedCommon::Cathode, "Cathode (−)"),
            ];
            choice(ui, "Common pin", &mut p.common, &sides);
            quantity(ui, "Built-in resistors", &mut p.series_ohms, "Ω");
        }
        PartKind::Ssd1306(p) => {
            let chips = [
                (DisplayController::Ssd1306, "SSD1306, SSD1309"),
                (DisplayController::Sh1106, "SH1106"),
                (DisplayController::Ssd1327, "SSD1327 (grey)"),
                (DisplayController::Ssd1351, "SSD1351 (colour)"),
            ];
            choice(ui, "Controller", &mut p.controller, &chips);
            let is_square = matches!(
                p.controller,
                DisplayController::Ssd1327 | DisplayController::Ssd1351
            );
            let mut size = (p.width, p.height);
            if is_square {
                p.bus = DisplayBus::Spi;
                let sizes = [((128, 128), "128 × 128"), ((128, 96), "128 × 96")];
                if !sizes.iter().any(|(known, _)| *known == size) {
                    size = (128, 128);
                }
                choice(ui, "Size", &mut size, &sizes);
            } else {
                let buses = [(DisplayBus::I2c, "I2C"), (DisplayBus::Spi, "SPI")];
                choice(ui, "Bus", &mut p.bus, &buses);
                let sizes = [((128, 64), "128 × 64"), ((128, 32), "128 × 32")];
                size.1 = size.1.min(64);
                choice(ui, "Size", &mut size, &sizes);
            }
            (p.width, p.height) = size;
            if p.bus == DisplayBus::I2c {
                address(ui, &mut p.address);
                pullups(ui, &mut p.onboard_pullup_ohms);
            }
        }
        PartKind::I2cDevice(p) => {
            address(ui, &mut p.address);
            pullups(ui, &mut p.onboard_pullup_ohms);
            number(ui, "Lowest supply", &mut p.min_supply_volts, 0.05, " V");
            number(ui, "Highest supply", &mut p.max_supply_volts, 0.05, " V");
        }
        PartKind::SpiDevice(p) => {
            number(ui, "Lowest supply", &mut p.min_supply_volts, 0.05, " V");
            number(ui, "Highest supply", &mut p.max_supply_volts, 0.05, " V");
            number(ui, "Output level", &mut p.logic_volts, 0.05, " V");
        }
        PartKind::AudioJack(p) => {
            let directions = [
                (JackDirection::Input, "Input"),
                (JackDirection::Output, "Output"),
            ];
            choice(ui, "Direction", &mut p.direction, &directions);
            number(ui, "Largest signal", &mut p.peak_volts, 0.05, " V");
            quantity(ui, "Source resistance", &mut p.source_ohms, "Ω");
        }
        PartKind::Generic(p) => {
            let label = ui.label("Description").id;
            let mut text = p.description.clone().unwrap_or_default();
            let field = TextEdit::singleline(&mut text).ui(ui).labelled_by(label);
            if field.changed() {
                p.description = Some(text).filter(|t| !t.is_empty());
            }
            ui.end_row();
            ui.label("Pins");
            let mut count = p.pins.len();
            if ui.add(DragValue::new(&mut count).range(1..=64)).changed() {
                p.pins.truncate(count);
                while p.pins.len() < count {
                    let name = (p.pins.len() + 1).to_string();
                    let role = Default::default();
                    p.pins.push(GenericPin { name, role });
                }
            }
            ui.end_row();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::at;

    #[test]
    fn everything_in_the_list_can_be_added() {
        let mut document = Document::default();
        let mut kinds = std::collections::HashSet::new();
        for (_, parts) in catalog() {
            for part in parts {
                kinds.insert(part.type_name());
                document.add(part, at(0.0, 0.0));
            }
        }
        assert_eq!(kinds.len(), 25, "all kinds of parts are offered");
        assert_eq!(document.findings().structure, []);
    }

    #[test]
    fn registers_show_what_the_firmware_sees() {
        let adc = PinUse::Mode(PinMode::Adc);
        let (text, register) = describe_pin(adc, Pull::None, Some(1.65), 0.0, 3.3);
        assert_eq!(
            (text.as_str(), register.as_str()),
            ("Analog input", "0x8000 32768")
        );
        let input = PinUse::Mode(PinMode::GpioIn);
        let (text, register) = describe_pin(input, Pull::Up, None, 0.0, 3.3);
        assert_eq!((text.as_str(), register.as_str()), ("Input, pull-up", "1"));
        assert_eq!(describe_pin(input, Pull::Up, Some(0.0), 0.0, 3.3).1, "0");
        let pwm = PinUse::Mode(PinMode::Pwm);
        assert_eq!(describe_pin(pwm, Pull::None, None, 0.25, 3.3).1, "25.0 %");
    }
}
