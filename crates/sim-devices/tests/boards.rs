//! Whole boards, seen from the microcontroller's pins.

mod common;

use std::path::Path;
use std::sync::Arc;

use board_core::{Board, ErcOptions, ProfileRegistry, ValidatedBoard, validate};
use common::board;
use mcu_runtime::{LogSource, McuIo};
use serde_json::json;
use sim_devices::{ControlKind, Panel, Workbench};

const A0: u16 = 2 * 16;
const A1: u16 = 3;
const D1: u16 = 2 * 16 + 11;
const D2: u16 = 2 * 16 + 10;
const D7: u16 = 6 * 16 + 10;
const D9: u16 = 16 + 4;

struct Rig {
    io: Arc<McuIo>,
    bench: Workbench,
}

impl Rig {
    fn new(board: Board) -> Self {
        let registry = ProfileRegistry::default();
        let board: ValidatedBoard =
            validate(board, &registry, ErcOptions::default()).unwrap_or_else(|e| panic!("{e:?}"));
        let io = McuIo::new(3.3);
        let bench = Workbench::new(&board, io.clone());
        Self { io, bench }
    }

    fn demo() -> Self {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/bench/board.json");
        Self::new(Board::load(path).unwrap())
    }

    fn panel(&self) -> &Panel {
        self.bench.panel()
    }

    fn set(&self, control: &str, value: f64) {
        self.panel().set(self.panel().find(control).unwrap(), value);
    }

    fn run(&mut self, milliseconds: usize) {
        for _ in 0..milliseconds {
            self.bench.step(1000.0);
        }
    }

    fn volts(&self, gpio: u16) -> f64 {
        self.io.input_volts(gpio).expect("connected")
    }
}

#[test]
fn the_demo_board_has_all_its_controls() {
    let rig = Rig::demo();
    let names: Vec<_> = rig.panel().controls().map(|c| c.name.as_str()).collect();
    assert_eq!(
        names,
        ["EXP1", "RV1", "RV2", "RV3", "SW1", "ENC1", "ENC1.switch"]
    );
    assert!(rig.panel().find("rv1").is_ok());
    let error = rig.panel().find("RV9").unwrap_err().to_string();
    assert!(
        error.contains("RV9") && error.contains("ENC1.switch"),
        "{error}"
    );
    assert_eq!(rig.io.log_since(0), [], "everything is wired up");
}

#[test]
fn knobs_and_pedals_move_their_voltages() {
    let mut rig = Rig::demo();
    assert!((rig.volts(A1) - 1.65).abs() < 0.01, "knobs start centred");
    assert!(rig.volts(A0) < 0.01, "pedals start at the heel");
    for position in [0.0, 0.25, 0.8, 1.0] {
        rig.set("RV1", position);
        rig.set("EXP1", position);
        rig.run(1);
        for pin in [A0, A1] {
            let volts = rig.volts(pin);
            assert!(
                (volts - 3.3 * position).abs() < 0.01,
                "{position}: {volts} V"
            );
        }
    }
    let net = |name| {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/bench/board.json");
        let nets = Board::load(path).unwrap().nets;
        nets.iter().position(|n| n.name == name).unwrap()
    };
    let volts = |name| rig.panel().net_volts(net(name)).unwrap();
    assert!((volts("KNOB_1") - 3.3).abs() < 0.01);
    assert_eq!(volts("3V3A"), 3.3);
    // Audio swings around 0 V, and only its average is simulated here.
    assert!(volts("IN_L").abs() < 1e-9, "{}", volts("IN_L"));
    assert!(volts("OUT_R").abs() < 1e-9, "{}", volts("OUT_R"));
}

#[test]
fn a_button_bounces_and_settles() {
    let mut rig = Rig::demo();
    assert!(rig.volts(D7) > 3.0, "pulled up");
    rig.set("SW1", 1.0);
    rig.run(6);
    for _ in 0..10 {
        rig.run(1);
        assert!(rig.volts(D7) < 0.1, "pressed");
    }
    rig.set("SW1", 0.0);
    rig.run(6);
    assert!(rig.volts(D7) > 3.0);
}

#[test]
fn an_encoder_turns_one_cycle_per_detent() {
    let mut rig = Rig::demo();
    rig.set("ENC1", 3.0);
    let mut falls = 0;
    let mut previous = true;
    for _ in 0..100 {
        rig.run(1);
        let level = rig.volts(D1) > 1.65;
        falls += usize::from(previous && !level && rig.volts(D2) < 1.65);
        previous = level;
    }
    assert!(
        (3..=4).contains(&falls),
        "3, or one more from bounce: {falls}"
    );
    assert!(
        rig.volts(D1) > 3.0 && rig.volts(D2) > 3.0,
        "at rest in a detent"
    );
}

#[test]
fn cv_sources_cover_their_range() {
    let board = board(
        json!({"A0": {"mode": "adc"}}),
        json!([
            {"ref": "CV1", "type": "cv_source", "params": {"min_volts": -1.0, "max_volts": 3.0}},
            {"ref": "R1", "type": "resistor", "params": {"ohms": 1000}},
            {"ref": "R2", "type": "resistor", "params": {"ohms": 1000}},
            {"ref": "R3", "type": "resistor", "params": {"ohms": 1000}},
        ]),
        json!([
            {"name": "CV", "pins": ["CV1.tip", "R1.1"]},
            {"name": "IN", "pins": ["R1.2", "R2.1", "R3.1", "U1.A0"]},
            {"name": "3V3A", "pins": ["U1.3V3A", "R3.2"]},
            {"name": "GND", "pins": ["CV1.sleeve", "R2.2"]},
        ]),
    );
    let mut rig = Rig::new(board);
    let control = rig.panel().controls().next().unwrap().clone();
    assert_eq!(
        control.kind,
        ControlKind::Range {
            min: -1.0,
            max: 3.0,
            unit: "V",
        }
    );
    assert_eq!(rig.panel().value(0), 0.25, "starts at 0 V");
    // CV through 2k, 3.3 V through 1k and ground through 1k: (cv/2 + 3.3) / 2.5.
    for (position, cv) in [(0.0, -1.0), (0.25, 0.0), (1.0, 3.0)] {
        rig.set("CV1", position);
        rig.run(1);
        let expected = (cv / 2.0 + 3.3) / 2.5;
        assert!((rig.volts(A0) - expected).abs() < 1e-3, "{}", rig.volts(A0));
    }
}

#[test]
fn an_unknown_display_wiring_is_mentioned() {
    let board = board(
        json!({"D0": {"mode": "gpio_out"}, "D7": {"mode": "gpio_out"}}),
        json!([{"ref": "U2", "type": "spi_device"}]),
        json!([
            {"name": "3V3D", "pins": ["U1.3V3D", "U2.vcc"]},
            {"name": "GND", "pins": ["U2.gnd", "U2.cs"]},
            {"name": "SCK", "pins": ["U2.sck", "U1.D0"]},
            {"name": "MOSI", "pins": ["U2.mosi", "U1.D7"]},
        ]),
    );
    let rig = Rig::new(board);
    let log = rig.io.log_since(0);
    assert_eq!(log.len(), 1);
    assert_eq!(log[0].source, LogSource::Info);
    assert!(log[0].text.contains("U2 is not wired to any SPI bus"));
}

#[test]
fn an_unlit_led_draws_nothing() {
    let mut rig = Rig::demo();
    rig.run(1);
    assert_eq!(rig.panel().led("D1"), Some(0.0));
    assert_eq!(rig.panel().led("D2"), None);
    assert!(rig.volts(D9) < 0.01);
}

/// Firmware dims the LEDs of a Pod by switching them quickly. An eye sees the average.
#[test]
fn an_rgb_led_glows_steadily() {
    const D20: u16 = 2 * 16 + 1;
    let board = board(
        json!({"D20": {"mode": "gpio_out"}, "D19": {"mode": "gpio_out"}}),
        json!([{"ref": "LED1", "type": "rgb_led", "params": {"series_ohms": 1000}}]),
        json!([
            {"name": "3V3D", "pins": ["U1.3V3D", "LED1.common"]},
            {"name": "R", "pins": ["LED1.red", "U1.D20"]},
            {"name": "G", "pins": ["LED1.green", "U1.D19"]},
        ]),
    );
    let number = board_core::DaisySeed;
    let pin = |name| {
        use board_core::McuProfile;
        number.gpio_number(number.find_pin(name).unwrap()).unwrap()
    };
    assert_eq!(pin("D20"), D20);
    let mut rig = Rig::new(board);
    rig.io.write_output(pin("D19"), 1.0);
    let mut seen = Vec::new();
    for millisecond in 0..400 {
        rig.io
            .write_output(D20, f32::from(u8::from(millisecond % 8 >= 4)));
        rig.run(1);
        if millisecond >= 300 {
            seen.push(rig.panel().led_glow("LED1.red").unwrap());
        }
    }
    let full = 1.3 / 1051.0;
    let (low, high) = seen
        .iter()
        .fold((1.0, 0.0), |(l, h), &a| (f64::min(l, a), f64::max(h, a)));
    assert!(
        low > 0.4 * full && high < 0.6 * full,
        "{low} to {high} of {full}"
    );
    assert!(
        rig.panel().led("LED1.green").unwrap() < 1e-6,
        "high means off"
    );
    assert_eq!(rig.panel().led("LED1"), None);
}

#[test]
fn a_step_is_fast_enough_for_real_time() {
    let mut rig = Rig::demo();
    let started = std::time::Instant::now();
    for i in 0..1000 {
        rig.set("RV1", f64::from(i % 100) / 100.0);
        rig.set("ENC1", f64::from(i / 10));
        rig.run(1);
    }
    let per_step = started.elapsed() / 1000;
    println!("{per_step:?} per step");
    assert!(per_step.as_micros() < 500, "{per_step:?}");
}

#[test]
fn switches_gates_and_sensors_move_their_voltages() {
    let board = board(
        json!({"A0": {"mode": "adc"}, "A1": {"mode": "adc"}, "D7": {"mode": "gpio_in"},
               "D9": {"mode": "gpio_in", "pull": "up"}}),
        json!([
            {"ref": "J1", "type": "joystick", "params": {"bounce_ms": 0}},
            {"ref": "LDR1", "type": "resistive_sensor"},
            {"ref": "R1", "type": "resistor", "params": {"ohms": 10000}},
            {"ref": "SW1", "type": "toggle_switch", "params": {"positions": 3, "bounce_ms": 0}},
            {"ref": "G1", "type": "gate_source", "params": {"high_volts": 3.0}},
        ]),
        json!([
            {"name": "3V3A", "pins": ["U1.3V3A", "J1.vcc", "LDR1.1"]},
            {"name": "GND", "pins": ["J1.gnd", "R1.2", "SW1.a", "G1.sleeve"]},
            {"name": "X", "pins": ["J1.x", "U1.A0"]},
            {"name": "LIGHT", "pins": ["LDR1.2", "R1.1", "U1.A1"]},
            {"name": "GATE", "pins": ["G1.tip", "U1.D7"]},
            {"name": "PRESS", "pins": ["SW1.common", "U1.D9"]},
        ]),
    );
    let mut rig = Rig::new(board);
    let names: Vec<_> = rig.panel().controls().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["J1.x", "J1.y", "J1.switch", "LDR1", "SW1", "G1"]);

    rig.set("J1.x", 0.25);
    rig.set("G1", 1.0);
    rig.set("LDR1", 1.0);
    rig.run(1);
    assert!((rig.volts(A0) - 0.825).abs() < 0.01);
    assert!((rig.volts(D7) - 3.0).abs() < 0.01);
    assert!((rig.volts(A1) - 3.0).abs() < 0.01, "1k in bright light");
    assert!(rig.volts(D9) < 0.01, "a side of the switch");
    rig.set("LDR1", 0.0);
    rig.set("SW1", 0.6);
    rig.set("G1", 0.0);
    rig.run(1);
    assert_eq!(
        rig.panel().value(4),
        0.5,
        "switches snap to their positions"
    );
    assert!(
        (rig.volts(A1) - 3.3 / 51.0).abs() < 0.01,
        "500k in the dark"
    );
    assert!(rig.volts(D9) > 3.0, "off in the middle");
    assert!(rig.volts(D7) < 0.01);
}
