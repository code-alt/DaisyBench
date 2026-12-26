//! Properties that must hold for any input.

mod common;

use board_core::circuit::{Circuit, Coupling, LiveCircuit};
use board_core::{Board, PinMode, ProfileRegistry, Rule, kicad};
use common::Bench;
use proptest::prelude::*;
use serde_json::json;

fn divider(volts: f64, top: f64, bottom: f64) -> Bench {
    Bench::new()
        .pin("A0", PinMode::Adc)
        .resistor("R1", top)
        .resistor("R2", bottom)
        .rail("SUPPLY", volts)
        .wire("SUPPLY", "R1.1")
        .wire("OUT", "R1.2 R2.1 U1.A0")
        .wire("GND", "R2.2")
}

proptest! {
    #[test]
    fn dividers_match_the_formula(
        volts in -12.0..24.0f64,
        top in 10.0..1e6f64,
        bottom in 10.0..1e6f64,
    ) {
        let bench = divider(volts, top, bottom);
        let circuit = Circuit::new(&bench.resolve());
        let out = bench.board.nets.iter().position(|n| n.name == "OUT").unwrap();
        let actual = circuit.voltages(&circuit.idle_settings(), Coupling::Dc)[Circuit::net_node(out)];
        let expected = volts * bottom / (top + bottom);
        prop_assert!((actual - expected).abs() < 2e-3, "{actual} is not {expected}");

        // The checker must agree, away from the threshold itself.
        let report = bench.check();
        if (expected - 3.3).abs() > 0.02 {
            prop_assert_eq!(report.find(Rule::Overvoltage).count() > 0, expected > 3.3);
        }
        if expected.abs() > 0.02 {
            prop_assert_eq!(report.find(Rule::NegativeVoltage).count() > 0, expected < 0.0);
        }
    }

    /// No position of a loaded pot may fall outside the range the checker found.
    #[test]
    fn pot_sweeps_stay_within_the_reported_range(
        position in 0.0..=1.0f64,
        pot in 1e3..1e6f64,
        load in 1e3..1e6f64,
    ) {
        let bench = Bench::new()
            .part("RV1", "potentiometer", json!({ "ohms": pot }))
            .resistor("R1", load)
            .wire("3V3", "RV1.b")
            .wire("GND", "RV1.a R1.1")
            .wire("OUT", "RV1.wiper R1.2");
        let circuit = Circuit::new(&bench.resolve());
        let out = bench.board.nets.iter().position(|n| n.name == "OUT").unwrap();
        let node = Circuit::net_node(out);
        let mut settings = circuit.idle_settings();
        let rv1 = circuit.elements().iter().position(|e| e.label == "RV1").unwrap();
        settings[rv1] = position;
        let actual = circuit.voltages(&settings, Coupling::Dc)[node];
        let range = &circuit.voltage_ranges(Coupling::Dc)[node];
        prop_assert!(range.min - 1e-9 <= actual && actual <= range.max + 1e-9);
    }

    /// Solving only what changed gives the same voltages as solving everything.
    #[test]
    fn live_circuits_agree_with_a_full_solution(
        changes in prop::collection::vec((0usize..64, 0.0..=1.0f64), 1..40),
    ) {
        let board = include_str!("../../../boards/expression_delay.json");
        let board = Board::from_json(board).unwrap();
        let resolved = board_core::ResolvedBoard::new(board, &ProfileRegistry::default()).unwrap();
        let mut live = LiveCircuit::new(Circuit::new(&resolved), Coupling::Dc);
        let circuit = live.circuit().clone();
        let mut settings = circuit.idle_settings();
        for (element, setting) in changes {
            let element = element % settings.len();
            settings[element] = setting;
            live.set(element, setting);
            live.update();
            let expected = circuit.voltages(&settings, Coupling::Dc);
            for (node, volts) in expected.iter().enumerate() {
                prop_assert!((live.volts(node) - volts).abs() < 1e-9);
            }
        }
    }

    #[test]
    fn arbitrary_text_never_panics(text in ".{0,200}") {
        let _ = Board::from_json(&text);
        let _ = kicad::import_netlist(&text, &ProfileRegistry::default());
    }

    #[test]
    fn damaged_netlists_never_panic(cut in 0usize..6000, insert in "[()\"a-z ]{0,4}") {
        let text = include_str!("fixtures/knob_and_display.net");
        let cut = cut.min(text.len());
        prop_assume!(text.is_char_boundary(cut));
        let damaged = format!("{}{insert}{}", &text[..cut], &text[cut..]);
        let _ = kicad::import_netlist(&damaged, &ProfileRegistry::default());
        let _ = kicad::import_netlist(&text[..cut], &ProfileRegistry::default());
    }

    /// Any wiring of real pins is either rejected or checked, never a crash.
    #[test]
    fn random_wiring_never_panics(
        nets in prop::collection::vec(prop::collection::vec(0usize..24, 0..6), 1..8),
        volts in prop::option::of(-12.0..12.0f64),
    ) {
        const PINS: [&str; 24] = [
            "U1.A0", "U1.D7", "U1.D8", "U1.D11", "U1.3V3D", "U1.DGND", "U1.VIN", "U1.AUDIO_IN_L",
            "RV1.a", "RV1.wiper", "RV1.b", "SW1.1", "SW1.2", "D1.anode", "D1.cathode",
            "ENC1.a", "ENC1.b", "ENC1.c", "DS1.vcc", "DS1.scl", "CV1.tip", "CV1.sleeve",
            "R1.1", "R1.2",
        ];
        let mut bench = Bench::bare()
            .pin("A0", PinMode::Adc)
            .pin("D7", PinMode::GpioOut)
            .pin("D11", PinMode::I2cScl)
            .pot("RV1")
            .resistor("R1", 0.0)
            .part("SW1", "pushbutton", json!({}))
            .part("D1", "led", json!({}))
            .part("ENC1", "rotary_encoder", json!({}))
            .part("DS1", "ssd1306", json!({ "onboard_pullup_ohms": 1e4 }))
            .part("CV1", "cv_source", json!({ "min_volts": -5.0 }));
        let mut used = std::collections::HashSet::new();
        for (i, pins) in nets.iter().enumerate() {
            let name = format!("N{i}");
            bench = bench.wire(&name, "");
            for &pin in pins {
                if used.insert(pin) {
                    bench = bench.wire(&name, PINS[pin]);
                }
            }
        }
        if let Some(volts) = volts {
            bench = bench.rail("N0", volts);
        }
        let report = bench.check();
        for violation in &report.violations {
            prop_assert!(!violation.message.contains("NaN"), "{}", violation.message);
        }
    }
}
