//! Importing KiCad netlists.

use board_core::kicad::{Import, ImportError, import_netlist};
use board_core::parts::{DisplayBus, GenericRole, PartKind, Taper};
use board_core::{Board, ErcOptions, PinMode, ProfileRegistry, validate};

const FIXTURE: &str = include_str!("fixtures/knob_and_display.net");

fn import(text: &str) -> Result<Import, ImportError> {
    import_netlist(text, &ProfileRegistry::default())
}

/// The fixture with one passage replaced.
#[track_caller]
fn edited(from: &str, to: &str) -> String {
    assert!(FIXTURE.contains(from), "fixture lacks {from}");
    FIXTURE.replace(from, to)
}

fn part<'a>(board: &'a Board, reference: &str) -> &'a PartKind {
    &board
        .components
        .iter()
        .find(|c| c.reference == reference)
        .expect(reference)
        .part
}

fn pins(board: &Board, net: &str) -> Vec<String> {
    let net = board.nets.iter().find(|n| n.name == net).expect(net);
    let mut pins: Vec<_> = net.pins.iter().map(ToString::to_string).collect();
    pins.sort();
    pins
}

#[test]
fn imported_schematic_passes_the_checker() {
    let import = import(FIXTURE).unwrap();
    assert_eq!(import.board.name, "knob_and_display");
    assert_eq!(import.board.mcu.reference, "U1");
    assert_eq!(import.board.mcu.pins["A0"].mode, PinMode::Adc);
    assert_eq!(import.board.components.len(), 9);
    validate(
        import.board,
        &ProfileRegistry::default(),
        ErcOptions::default(),
    )
    .unwrap_or_else(|e| panic!("{e}"));
}

#[test]
fn standard_symbols_become_modelled_parts() {
    let board = import(FIXTURE).unwrap().board;
    let PartKind::Potentiometer(pot) = part(&board, "RV1") else {
        panic!()
    };
    assert_eq!((pot.ohms, pot.taper), (10e3, Taper::Linear));
    let PartKind::Resistor(resistor) = part(&board, "R2") else {
        panic!()
    };
    assert_eq!(resistor.ohms, 4.7e3);
    let PartKind::Capacitor(capacitor) = part(&board, "C1") else {
        panic!()
    };
    assert!((capacitor.farads - 100e-9).abs() < 1e-15);
    let PartKind::Ssd1306(display) = part(&board, "DS1") else {
        panic!()
    };
    assert_eq!(display.bus, DisplayBus::I2c);
    assert!(matches!(part(&board, "SW1"), PartKind::Pushbutton(_)));
    assert!(matches!(part(&board, "D1"), PartKind::Led(_)));
}

#[test]
fn pads_map_to_named_pins() {
    let board = import(FIXTURE).unwrap().board;
    assert_eq!(pins(&board, "KNOB"), ["RV1.wiper", "U1.A0"]);
    assert_eq!(pins(&board, "Net-(D1-A)"), ["D1.anode", "R1.2"]);
    // The display's pads are numbered; its function names identify the pins.
    assert_eq!(pins(&board, "SDA"), ["DS1.sda", "R3.2", "U1.D12"]);
    assert!(
        board
            .nets
            .iter()
            .all(|n| !n.name.starts_with("unconnected"))
    );
}

#[test]
fn power_nets_become_rails_and_are_mentioned() {
    let import = import(FIXTURE).unwrap();
    let rail = |name: &str| {
        import
            .board
            .nets
            .iter()
            .find(|n| n.name == name)
            .unwrap()
            .rail_volts
    };
    assert_eq!(rail("GND"), Some(0.0));
    assert_eq!(rail("+3V3"), Some(3.3));
    assert_eq!(rail("KNOB"), None);
    assert!(
        import.notes.iter().any(|n| n.contains("+3V3")),
        "{:?}",
        import.notes
    );
}

#[test]
fn fields_override_the_part_type() {
    let board = import(FIXTURE).unwrap().board;
    let PartKind::ExpressionPedal(pedal) = part(&board, "J1") else {
        panic!()
    };
    assert_eq!((pedal.ohms, pedal.tip_series_ohms), (25e3, 1e3));

    let error = import(&edited("expression_pedal", "warp_drive")).unwrap_err();
    assert!(
        error.to_string().starts_with("J1: field DaisyBench.Type"),
        "{error}"
    );
    let error = import(&edited("tip_series_ohms", "tip_ohms")).unwrap_err();
    assert!(error.to_string().contains("tip_ohms"), "{error}");
}

/// The imported board is wired to a rail the schematic got wrong.
#[test]
fn schematic_faults_are_found_after_import() {
    let text = edited("(name \"+3V3A\")", "(name \"+5V\")");
    let board = import(&text).unwrap().board;
    let error = validate(board, &ProfileRegistry::default(), ErcOptions::default()).unwrap_err();
    assert!(error.to_string().contains("rail_short"), "{error}");
}

#[test]
fn unknown_parts_are_kept_as_generic() {
    let text = edited("(part \"SW_Push\")", "(part \"TL072\")").replace(
        "(node (ref \"SW1\") (pin \"1\") (pinfunction \"A\") (pintype \"passive\"))",
        "(node (ref \"SW1\") (pin \"1\") (pinfunction \"A\") (pintype \"output\"))",
    );
    let import = import(&text).unwrap();
    let PartKind::Generic(generic) = part(&import.board, "SW1") else {
        panic!()
    };
    assert_eq!(generic.pins.len(), 2);
    assert!(
        generic
            .pins
            .iter()
            .any(|p| matches!(p.role, GenericRole::Output { .. }))
    );
    assert!(
        import
            .notes
            .iter()
            .any(|n| n.contains("SW1") && n.contains("generic"))
    );
    assert!(
        import
            .notes
            .iter()
            .any(|n| n.contains("SW1.1 is assumed to output"))
    );
}

#[test]
fn unreadable_values_are_reported_not_guessed() {
    let import = import(&edited("(value \"330\")", "(value \"see note\")")).unwrap();
    assert!(matches!(part(&import.board, "R1"), PartKind::Generic(_)));
    assert!(
        import
            .notes
            .iter()
            .any(|n| n.contains("R1") && n.contains("see note"))
    );
}

#[test]
fn missing_pin_modes_are_mentioned() {
    let import = import(&edited("DaisyBench.Pins", "Other")).unwrap();
    assert!(import.board.mcu.pins.is_empty());
    assert!(import.notes.iter().any(|n| n.contains("mcu.pins")));
}

#[test]
fn unusable_files() {
    assert!(matches!(
        import("(export").unwrap_err(),
        ImportError::Syntax(_)
    ));
    assert_eq!(
        import("(kicad_sch (version 1))").unwrap_err(),
        ImportError::NotANetlist("kicad_sch".into())
    );
    let error = import(&FIXTURE.replace("Daisy_Seed", "ATmega328P")).unwrap_err();
    assert!(
        matches!(&error, ImportError::NoMcu(known) if known.contains("Daisy Seed")),
        "{error}"
    );
    let error = import(&edited("(part \"SW_Push\")", "(part \"Daisy_Seed\")")).unwrap_err();
    assert_eq!(error, ImportError::MultipleMcus("U1, SW1".into()));
    let error = import(&edited(
        "(pin \"22\") (pinfunction \"A0/D15\")",
        "(pin \"99\")",
    ))
    .unwrap_err();
    assert!(
        matches!(&error, ImportError::UnknownMcuPad { pin, .. } if pin == "99"),
        "{error}"
    );
}
