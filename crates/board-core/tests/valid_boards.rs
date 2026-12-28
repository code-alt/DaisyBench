//! Loading, validating and round-tripping correct boards.

mod common;

use std::path::PathBuf;
use std::sync::Arc;

use board_core::circuit::{Circuit, Coupling, ElementKind};
use board_core::erc::ValidationError;
use board_core::{
    Board, ErcOptions, LoadError, McuPin, McuPinKind, McuProfile, PinMode, ProfileRegistry,
    StructureError, validate,
};
use common::Bench;
use serde_json::json;

fn repo_file(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path)
}

fn demo() -> Board {
    Board::load(repo_file("boards/expression_delay.json")).unwrap()
}

fn structure_errors(board: Board) -> Vec<StructureError> {
    match validate(board, &ProfileRegistry::default(), ErcOptions::default()) {
        Err(ValidationError::Structure(errors)) => errors,
        other => panic!("expected structural errors, got {other:?}"),
    }
}

#[test]
fn demo_board_passes_without_warnings() {
    let board = validate(demo(), &ProfileRegistry::default(), ErcOptions::default()).unwrap();
    assert!(board.report().violations.is_empty(), "{}", board.report());
}

#[test]
fn demo_board_survives_a_round_trip() {
    let board = demo();
    assert_eq!(Board::from_json(&board.to_json()).unwrap(), board);
}

/// The committed schema is what editors use. To update it, run
/// `cargo run -p board-core --bin board-check -- schema` and save the output.
#[test]
fn committed_schema_is_current() {
    let committed = std::fs::read_to_string(repo_file("schemas/board.schema.json")).unwrap();
    assert_eq!(committed.replace("\r\n", "\n"), Board::json_schema());
}

#[test]
fn empty_module_is_valid() {
    let report = Bench::new().check();
    assert!(report.violations.is_empty(), "{report}");
}

#[test]
fn a_faulty_board_is_not_validated() {
    let board = Bench::new().wire("GND", "U1.3V3D").board;
    let error = validate(board, &ProfileRegistry::default(), ErcOptions::default()).unwrap_err();
    assert!(error.to_string().contains("error[rail_short]"), "{error}");
}

// --- Voltages --------------------------------------------------------------

/// Voltage of `net` with each named element at the given setting.
fn volts(bench: &Bench, net: &str, settings: &[(&str, f64)]) -> f64 {
    let circuit = Circuit::new(&bench.resolve());
    let mut all = circuit.idle_settings();
    for &(label, setting) in settings {
        let index = circuit
            .elements()
            .iter()
            .position(|e| e.label == label)
            .expect(label);
        all[index] = setting;
    }
    let net = bench
        .board
        .nets
        .iter()
        .position(|n| n.name == net)
        .expect(net);
    circuit.voltages(&all, Coupling::Dc)[Circuit::net_node(net)]
}

#[track_caller]
fn assert_near(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-3,
        "{actual} is not {expected}"
    );
}

#[test]
fn pot_position_sets_the_wiper_voltage() {
    let bench = Bench::new()
        .pot("RV1")
        .wire("3V3", "RV1.b")
        .wire("GND", "RV1.a")
        .wire("WIPER", "RV1.wiper U1.A0");
    for position in [0.1, 0.25, 0.5, 0.9] {
        assert_near(volts(&bench, "WIPER", &[("RV1", position)]), 3.3 * position);
    }
}

#[test]
fn a_load_pulls_the_wiper_down() {
    let bench = Bench::new()
        .pot("RV1")
        .resistor("R1", 10e3)
        .wire("3V3", "RV1.b")
        .wire("GND", "RV1.a R1.1")
        .wire("WIPER", "RV1.wiper R1.2");
    // 5k above the wiper, 5k in parallel with 10k below it.
    let lower = 1.0 / (1.0 / 5e3 + 1.0 / 10e3);
    assert_near(
        volts(&bench, "WIPER", &[("RV1", 0.5)]),
        3.3 * lower / (5e3 + lower),
    );
}

#[test]
fn expression_pedal_reads_full_scale_through_its_series_resistor() {
    let bench = Bench::new()
        .part(
            "EXP1",
            "expression_pedal",
            json!({ "tip_series_ohms": 1000.0 }),
        )
        .wire("3V3", "EXP1.ring")
        .wire("GND", "EXP1.sleeve")
        .wire("EXPRESSION", "EXP1.tip U1.A0");
    assert!(volts(&bench, "EXPRESSION", &[("EXP1", 0.0)]) < 0.01);
    assert_near(volts(&bench, "EXPRESSION", &[("EXP1", 0.5)]), 1.65);
    assert!(volts(&bench, "EXPRESSION", &[("EXP1", 1.0)]) > 3.29);
}

#[test]
fn button_with_internal_pull_up() {
    let bench = Bench::new()
        .pin_pull("D7", PinMode::GpioIn, board_core::Pull::Up)
        .part("SW1", "pushbutton", json!({}))
        .wire("BUTTON", "U1.D7 SW1.1")
        .wire("GND", "SW1.2");
    assert_near(volts(&bench, "BUTTON", &[("SW1", 0.0)]), 3.3);
    assert_near(volts(&bench, "BUTTON", &[("SW1", 1.0)]), 0.0);
}

#[test]
fn led_drops_its_forward_voltage() {
    let bench = Bench::new()
        .part("D1", "led", json!({ "forward_volts": 2.0 }))
        .resistor("R1", 1_000.0)
        .wire("3V3", "R1.1")
        .wire("LED", "R1.2 D1.anode")
        .wire("GND", "D1.cathode");
    // The model has 1 ohm in series with the drop.
    assert_near(volts(&bench, "LED", &[]), 2.0 + 1.3 / 1001.0);
}

/// With the common pin on either side, one colour at a time.
#[test]
fn an_rgb_led_is_three_leds_with_resistors() {
    for (common, supply, driven) in [("anode", "3V3", "GND"), ("cathode", "GND", "3V3")] {
        let bench = Bench::new()
            .part(
                "D1",
                "rgb_led",
                json!({ "common": common, "series_ohms": 1000 }),
            )
            .wire(supply, "D1.common")
            .wire(driven, "D1.red")
            .resistor("R1", 1_000.0)
            .wire(driven, "R1.1")
            .wire("GREEN", "R1.2 D1.green");
        let report = bench.check();
        assert!(!report.has_errors(), "{report}");
        // The LED drops 2.8 V, and two equal resistors share the rest.
        let expected = if common == "anode" { 0.25 } else { 3.05 };
        let volts = volts(&bench, "GREEN", &[]);
        assert!((volts - expected).abs() < 0.01, "{common}: {volts}");
    }
}

#[test]
fn reversed_led_does_not_conduct() {
    let bench = Bench::new()
        .part("D1", "led", json!({}))
        .resistor("R1", 1_000.0)
        .wire("3V3", "R1.1")
        .wire("LED", "R1.2 D1.cathode")
        .wire("GND", "D1.anode");
    assert_near(volts(&bench, "LED", &[]), 3.3);
}

/// Sixteen buttons on one line exceed the exhaustive search.
#[test]
fn large_sections_fall_back_to_safe_bounds() {
    let mut bench = Bench::new()
        .pin("A0", PinMode::Adc)
        .resistor("R0", 1e3)
        .rail("5V", 5.0)
        .wire("5V", "R0.1")
        .wire("LINE", "R0.2 U1.A0");
    for i in 1..=16 {
        let (button, resistor) = (format!("SW{i}"), format!("R{i}"));
        bench = bench
            .part(&button, "pushbutton", json!({}))
            .resistor(&resistor, 1e3)
            .wire("LINE", &format!("{button}.1"))
            .wire(&format!("N{i}"), &format!("{button}.2 {resistor}.1"))
            .wire("GND", &format!("{resistor}.2"));
    }
    let circuit = Circuit::new(&bench.resolve());
    let switches = circuit
        .elements()
        .iter()
        .filter(|e| matches!(e.kind, ElementKind::Switch { .. }));
    assert_eq!(switches.count(), 16);
    let line = bench
        .board
        .nets
        .iter()
        .position(|n| n.name == "LINE")
        .unwrap();
    let range = &circuit.voltage_ranges(Coupling::Dc)[Circuit::net_node(line)];
    assert!(range.estimated);
    assert_eq!((range.min, range.max), (0.0, 5.0));
    let report = bench.check();
    assert!(
        report.to_string().contains("too large to search"),
        "{report}"
    );
}

// --- Structural errors -----------------------------------------------------

#[test]
fn names_that_do_not_exist() {
    let mut board = Bench::new().wire("X", "R9.1 U1.D99 U1.A0").board;
    board
        .mcu
        .pins
        .insert("D77".into(), board_core::PinConfig::new(PinMode::GpioIn));
    let errors = structure_errors(board);
    assert_eq!(errors.len(), 3, "{errors:#?}");
    assert!(matches!(&errors[0], StructureError::UnknownMcuPin { pin, .. } if pin == "D77"));
    assert!(
        matches!(&errors[1], StructureError::UnknownComponent { component, .. } if component == "R9")
    );
    assert!(matches!(&errors[2], StructureError::UnknownPin { pin, .. } if pin == "D99"));
}

#[test]
fn unknown_profile_lists_the_known_ones() {
    let mut board = Bench::new().board;
    board.mcu.profile = "teensy".into();
    let message = structure_errors(board)[0].to_string();
    assert!(
        message.contains("teensy") && message.contains("daisy_seed"),
        "{message}"
    );
}

#[test]
fn duplicate_names() {
    let bench = Bench::new()
        .resistor("R1", 1e3)
        .resistor("R1", 1e3)
        .resistor("U1", 1e3);
    let mut board = bench.board;
    board.nets.push(board_core::Net {
        name: "GND".into(),
        rail_volts: None,
        pins: vec![],
    });
    let errors = structure_errors(board);
    assert_eq!(
        errors,
        [
            StructureError::DuplicateReference("R1".into()),
            StructureError::DuplicateReference("U1".into()),
            StructureError::DuplicateNet("GND".into()),
        ]
    );
}

/// `A0`, `D15`, `PC0` and `22` are one pad, so aliases must not hide a clash.
#[test]
fn one_pad_under_two_names() {
    let board = Bench::new().wire("X", "U1.A0").wire("Y", "U1.D15").board;
    let errors = structure_errors(board);
    assert!(
        matches!(&errors[..], [StructureError::PinOnTwoNets { first, second, .. }] if first == "X" && second == "Y"),
        "{errors:?}"
    );

    let board = Bench::new()
        .pin("A0", PinMode::Adc)
        .pin("PC0", PinMode::GpioIn)
        .board;
    let errors = structure_errors(board);
    assert!(
        matches!(&errors[..], [StructureError::McuPinConfiguredTwice { .. }]),
        "{errors:?}"
    );
}

#[test]
fn listing_a_pin_twice_on_the_same_net_is_harmless() {
    let report = Bench::new().wire("GND", "U1.40 U1.GND").check();
    assert!(report.violations.is_empty(), "{report}");
}

#[test]
fn impossible_parameters() {
    let bench = Bench::new()
        .resistor("R1", -5.0)
        .part("C1", "capacitor", json!({ "farads": 0.0 }))
        .part(
            "CV1",
            "cv_source",
            json!({ "min_volts": 5.0, "max_volts": 1.0 }),
        )
        .part("U2", "i2c_device", json!({ "address": 200 }))
        .part("SW1", "pushbutton", json!({ "bounce_ms": -1.0 }));
    let errors = structure_errors(bench.board);
    let owners: Vec<_> = errors
        .iter()
        .map(|e| match e {
            StructureError::InvalidParameter { component, .. } => component.as_str(),
            other => panic!("{other}"),
        })
        .collect();
    assert_eq!(owners, ["R1", "C1", "CV1", "U2", "SW1"]);
}

#[test]
fn params_may_be_left_out_if_every_one_has_a_default() {
    let parse = |kind: &str| {
        let json = json!({ "ref": "X1", "type": kind });
        serde_json::from_value::<board_core::Component>(json)
    };
    assert!(parse("pushbutton").is_ok());
    assert!(parse("resistor").unwrap_err().to_string().contains("ohms"));
}

#[test]
fn unreadable_documents() {
    let edit = |from: &str, to: &str| {
        let json = Bench::new().resistor("R1", 1e3).board.to_json();
        assert!(json.contains(from), "{from} not in {json}");
        Board::from_json(&json.replace(from, to))
            .unwrap_err()
            .to_string()
    };
    assert!(edit("\"nets\"", "\"netz\"").contains("netz"));
    assert!(edit("\"ohms\"", "\"ohmz\"").contains("R1"));
    assert!(edit("\"params\"", "\"parms\"").contains("parms"));
    assert!(edit("\"resistor\"", "\"flux_capacitor\"").contains("flux_capacitor"));
    assert!(edit("\"U1.DGND\"", "\"U1\"").contains("expected REF.PIN"));

    let newer = Board::from_json(r#"{ "schema_version": 2, "novel": true }"#).unwrap_err();
    assert!(matches!(newer, LoadError::Version { found: 2 }));
}

// --- Other MCUs ------------------------------------------------------------

/// A stand-in for a future RP2040 or ESP32 profile.
#[derive(Debug)]
struct TinyMcu(Vec<McuPin>);

impl TinyMcu {
    fn new() -> Self {
        let pin = |pad: &str, name: &str, kind| McuPin {
            pad: pad.into(),
            name: name.into(),
            aliases: vec![],
            kind,
            functions: vec![],
        };
        Self(vec![
            pin(
                "1",
                "GP0",
                McuPinKind::Io {
                    max_volts: 1.8,
                    five_volt_tolerant: false,
                },
            ),
            pin("2", "GND", McuPinKind::Ground),
        ])
    }
}

impl McuProfile for TinyMcu {
    fn gpio_number(&self, pin: usize) -> Option<u16> {
        u16::try_from(pin).ok()
    }
    fn id(&self) -> &str {
        "tiny"
    }
    fn display_name(&self) -> &str {
        "Tiny MCU"
    }
    fn pins(&self) -> &[McuPin] {
        &self.0
    }
    fn logic_volts(&self) -> f64 {
        1.8
    }
}

#[test]
fn a_new_mcu_needs_only_a_profile() {
    let mut registry = ProfileRegistry::default();
    registry.register(Arc::new(TinyMcu::new()));

    let mut bench = Bench::bare()
        .pin("GP0", PinMode::GpioIn)
        .resistor("R1", 1e3)
        .rail("SUPPLY", 1.8)
        .wire("SUPPLY", "R1.1")
        .wire("IN", "R1.2 U1.GP0")
        .rail("GND", 0.0)
        .wire("GND", "U1.GND");
    bench.board.mcu.profile = "tiny".into();
    validate(bench.board.clone(), &registry, ErcOptions::default()).unwrap();

    // 3.3 V is fine for a Daisy but not for this part.
    let bench = bench.rail("SUPPLY", 3.3);
    let error = validate(bench.board, &registry, ErcOptions::default()).unwrap_err();
    assert!(
        error.to_string().contains("above its 1.8 V limit"),
        "{error}"
    );
}
