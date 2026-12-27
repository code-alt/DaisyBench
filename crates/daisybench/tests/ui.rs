//! Uses the window like a person would.

mod common;

use std::time::Duration;

use audio_loopback::NewProject;
use audio_loopback::analysis::strongest_frequency;
use audio_loopback::live::Clip;
use common::{
    SIZE, choose, click, demo, double_click, drag, nets, open, pass, place, repository,
    run_project, wait, wait_for_firmware, wire,
};
use daisybench::canvas::Selection;
use daisybench::{Lower, Options};
use eframe::egui::{Key, Modifiers, PointerButton, Role, vec2};
use egui_kittest::kittest::Queryable;
use mcu_runtime::{BuildState, LogSource};

fn copy(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        std::fs::copy(&path, to.join(path.file_name().unwrap())).unwrap();
    }
}

#[test]
fn the_demo_can_be_played() {
    let mut window = demo();
    let app = window.state();
    assert!(app.document().findings().report.violations.is_empty());
    assert!(
        app.bench()
            .unwrap()
            .pin_mismatches(app.document())
            .is_empty()
    );
    let bench = app.bench().unwrap();
    let panel = bench.panel.clone();
    let volts = |window: &common::Window, net: &str| {
        let bench = window.state().bench().unwrap();
        bench.net_volts(net).unwrap()
    };

    // Knobs turn up and down.
    let knob = place(&window, Role::Slider, "RV2").center();
    assert!((volts(&window, "FEEDBACK") - 1.65).abs() < 0.05);
    drag(&mut window, knob, knob - vec2(0.0, 60.0));
    pass(&mut window, 0.1);
    let turned = panel.value(panel.find("RV2").unwrap());
    assert!(turned > 0.6, "{turned}");
    let expected = 3.3 * turned;
    assert!((volts(&window, "FEEDBACK") - expected).abs() < 0.05);

    // Buttons are pressed as long as the pointer is.
    let button = place(&window, Role::Button, "Press SW1").center();
    window.hover_at(button);
    window.step();
    assert!(volts(&window, "AB_SWITCH") > 3.0);
    window.drag_at(button);
    pass(&mut window, 0.1);
    assert!(volts(&window, "AB_SWITCH") < 0.1);
    window.drop_at(button);
    pass(&mut window, 0.1);
    assert!(volts(&window, "AB_SWITCH") > 3.0);

    // Encoders move from notch to notch.
    let ring = place(&window, Role::Slider, "ENC1");
    let ring = ring.center_top() + vec2(0.0, 3.0);
    drag(&mut window, ring, ring + vec2(40.0, 0.0));
    let steps = panel.value(panel.find("ENC1").unwrap());
    assert!(steps >= 1.0, "{steps}");

    // The display shows what the firmware draws.
    let (_, display) = panel.displays().next().unwrap();
    assert!(display.frame().pixels.iter().any(|&on| on));
    let version = display.version();
    drag(&mut window, knob, knob + vec2(0.0, 60.0));
    pass(&mut window, 0.3);
    assert_ne!(display.version(), version);

    // Sound comes out once some goes in.
    click(&mut window, "Audio and MIDI…");
    choose(&mut window, "Input", "Test tone");
    pass(&mut window, 0.5);
    let bench = window.state().bench().unwrap();
    let heard = bench.telemetry.latest(4800);
    // The last two channels are the output.
    let samples = heard.iter().flat_map(|f| [f[2], f[3]]);
    let loudest = samples.fold(0.0_f32, |a, b| a.max(b.abs()));
    assert!(loudest > 0.05, "{loudest}");
    let meters = &bench.live.audio.meters;
    use std::sync::atomic::Ordering::Relaxed;
    assert_eq!(meters.invalid_samples.load(Relaxed), 0);

    // Every instrument can be opened.
    for lower in [
        Lower::Scope,
        Lower::Spectrum,
        Lower::Pins,
        Lower::Midi,
        Lower::Problems,
        Lower::Log,
    ] {
        window.state_mut().show(lower);
        pass(&mut window, 0.05);
    }
    for side in ["Controls", "Pins", "Buses", "Properties"] {
        window.get_by_role_and_label(Role::Button, side).click();
        pass(&mut window, 0.05);
    }
}

#[test]
fn a_board_can_be_built_and_repaired() {
    let folder = tempfile::tempdir().unwrap();
    let project = folder.path().join("synth");
    NewProject::default().create(&project).unwrap();
    let mut window = run_project(&project, SIZE);
    let before = nets(&window);

    // A new button lands in the middle, selected.
    click(&mut window, "Button");
    assert_eq!(
        window.state().canvas().selection,
        Selection::Part("SW1".to_owned())
    );
    // Move it away from the chip and give it wires.
    let button = place(&window, Role::Button, "SW1.1").center();
    let body = button + vec2(9.0, 0.0);
    let away = place(&window, Role::Button, "J1.tip").center() - vec2(0.0, 100.0);
    drag(&mut window, body, away);
    let turned = |window: &common::Window| {
        let components = &window.state().document().board().components;
        let button = components.iter().find(|c| c.reference == "SW1");
        button.unwrap().placement.unwrap().rotation
    };
    window.key_press(Key::R);
    window.step();
    assert_eq!(turned(&window), 90.0);
    window.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    window.step();
    assert_eq!(turned(&window), 0.0);
    wire(&mut window, "SW1.1", "U1.D3");
    wire(&mut window, "SW1.2", "J1.sleeve");
    let wired = nets(&window);
    let has = |pins: &[&str]| {
        wired
            .iter()
            .any(|(_, all)| pins.iter().all(|p| all.contains(&(*p).to_owned())))
    };
    assert!(has(&["SW1.1", "U1.D3"]), "{wired:?}");
    assert!(has(&["SW1.2", "U1.DGND"]), "{wired:?}");
    assert!(window.state().document().is_dirty());
    let panel = window.state().bench().unwrap().panel.clone();
    pass(&mut window, 0.1);
    let panel = if panel.find("SW1").is_ok() {
        panel
    } else {
        window.state().bench().unwrap().panel.clone()
    };
    assert!(panel.find("SW1").is_ok(), "the new button works right away");

    // 9 V on a logic pin is an error, but the last good board keeps running.
    wire(&mut window, "U1.VIN", "U1.D5");
    assert!(window.state().document().findings().errors() > 0);
    window.state_mut().show(Lower::Problems);
    pass(&mut window, 0.1);
    let title = window.state().document().findings().errors()
        + window.state().document().findings().warnings();
    let title = format!("Problems ({title})");
    assert!(window.query_by_label(&title).is_some());
    assert!(window.state().bench().is_some());
    window.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    window.step();
    window.step();
    assert_eq!(window.state().document().findings().errors(), 0);
    assert_eq!(nets(&window), wired);

    // Deleting the button takes its wires along.
    window.get_by_role_and_label(Role::Button, "J1").click();
    window.step();
    let knob = place(&window, Role::Button, "SW1");
    drag(
        &mut window,
        knob.left_top() + vec2(3.0, 3.0),
        knob.left_top() + vec2(3.0, 3.0),
    );
    assert_eq!(
        window.state().canvas().selection,
        Selection::Part("SW1".to_owned())
    );
    window.key_press(Key::Delete);
    window.step();
    window.step();
    assert!(window.query_by_label("SW1.1").is_none());
    let mut after = nets(&window);
    after.retain(|(_, pins)| pins.len() > 1 || before.iter().any(|(_, p)| p == pins));
    assert_eq!(after, before);

    // Saving writes the file and clears the mark.
    click(&mut window, "Resistor");
    assert!(window.state().document().is_dirty());
    window.key_press_modifiers(Modifiers::COMMAND, Key::S);
    window.step();
    assert!(!window.state().document().is_dirty());
    let saved = std::fs::read_to_string(project.join("board.json")).unwrap();
    assert!(saved.contains("\"R1\""));

    // Changes by a text editor show up.
    std::thread::sleep(Duration::from_millis(50));
    let edited = saved.replace("\"synth\"", "\"edited elsewhere\"");
    assert_ne!(edited, saved);
    std::fs::write(project.join("board.json"), edited).unwrap();
    wait(&mut window, "the changed board", |app| {
        app.document().board().name == "edited elsewhere"
    });
}

#[test]
fn a_locked_board_can_only_be_played() {
    let mut window = demo();
    let before = nets(&window);
    click(&mut window, "View");
    click(&mut window, "Lock the board");
    window.key_press(Key::Escape);
    window.step();
    let part = place(&window, Role::Button, "RV2");
    let corner = part.left_top() + vec2(3.0, 3.0);
    drag(&mut window, corner, corner + vec2(80.0, 40.0));
    window.key_press(Key::Delete);
    wire(&mut window, "U1.D5", "U1.D6");
    assert_eq!(nets(&window), before);
    assert!(!window.state().document().is_dirty());
    let knob = place(&window, Role::Slider, "RV2").center();
    drag(&mut window, knob, knob - vec2(0.0, 40.0));
    let panel = &window.state().bench().unwrap().panel;
    assert!(panel.value(panel.find("RV2").unwrap()) > 0.55);
}

#[test]
fn firmware_is_replaced_when_it_is_saved() {
    let folder = tempfile::tempdir().unwrap();
    let project = folder.path().join("synth");
    NewProject::default().create(&project).unwrap();
    let mut window = run_project(&project, SIZE);
    let source = project.join("main.cpp");
    let code = std::fs::read_to_string(&source).unwrap();

    std::fs::write(&source, code.replace("hw.Init();", "hw.Init(")).unwrap();
    wait(&mut window, "the build to fail", |app| {
        app.bench().unwrap().live.firmware.status().build == BuildState::Failed
    });
    window.state_mut().show(Lower::Problems);
    pass(&mut window, 0.1);
    // Clang finds it at the beginning of the next line.
    let mut lines = [27, 28]
        .map(|line| format!("main.cpp({line}): error"))
        .into_iter();
    assert!(lines.any(|error| window.query_by_label_contains(&error).is_some()));
    assert!(
        window
            .query_by_label_contains("the last version keeps running")
            .is_some()
    );

    let greeting = "hw.Init();\n    hw.StartLog();\n    hw.PrintLine(\"version two\");";
    std::fs::write(&source, code.replace("hw.Init();", greeting)).unwrap();
    wait(&mut window, "the new version", |app| {
        app.bench().unwrap().live.firmware.status().swaps == 2
    });
    wait_for_firmware(&mut window);
    window.state_mut().show(Lower::Log);
    let found = |window: &common::Window| window.query_by_label_contains("version two").is_some();
    for _ in 0..50 {
        if found(&window) {
            break;
        }
        pass(&mut window, 0.02);
    }
    assert!(found(&window));
}

#[test]
fn notes_reach_the_firmware() {
    let folder = tempfile::tempdir().unwrap();
    let project = folder.path().join("synth");
    copy(
        &repository().join("crates/daisybench/tests/midi_echo"),
        &project,
    );
    let mut window = run_project(&project, SIZE);
    window.state_mut().show(Lower::Midi);
    pass(&mut window, 0.1);
    let key = place(&window, Role::Button, "Key C4").center();
    window.hover_at(key);
    window.step();
    window.drag_at(key);
    pass(&mut window, 0.2);
    window.drop_at(key);
    pass(&mut window, 0.2);
    let log = window.state().bench().unwrap().live.io().log_since(0);
    let lines: Vec<&str> = log
        .iter()
        .filter(|l| l.source == LogSource::Firmware)
        .map(|l| l.text.trim())
        .collect();
    assert!(lines.ends_with(&["on 60", "off 60"]), "{lines:?}");
}

#[test]
fn a_pin_can_be_put_on_the_scope() {
    let mut window = demo();
    let pin = place(&window, Role::Button, "U1.A2").center();
    window.hover_at(pin);
    window.step();
    window
        .get_by_role_and_label(Role::Button, "U1.A2")
        .click_button(PointerButton::Secondary);
    window.step();
    window.step();
    click(&mut window, "Show on pin scope");
    pass(&mut window, 0.5);
    let live = &window.state().bench().unwrap().live;
    let samples = live.probe_samples(0.2);
    assert!(!samples.is_empty());
    let last = samples.last().unwrap().volts[0];
    assert!((last - 1.65).abs() < 0.05, "{last}");
}

#[test]
fn a_display_can_have_its_own_window() {
    let mut window = demo();
    assert!(window.query_by_label("Display DS1").is_none());
    let display = place(&window, Role::Button, "DS1").center();
    double_click(&mut window, display);
    pass(&mut window, 0.1);
    assert!(window.query_by_label("Display DS1").is_some());
    // It is in the properties, too.
    assert!(window.query_by_label("Show in a window").is_some());
}

#[test]
fn a_knob_turns_back_to_the_middle() {
    let mut window = demo();
    let panel = window.state().bench().unwrap().panel.clone();
    let knob = panel.find("RV3").unwrap();
    panel.set(knob, 0.2);
    let at = place(&window, Role::Slider, "RV3").center();
    double_click(&mut window, at);
    assert_eq!(panel.value(knob), 0.5);
}

#[test]
fn controls_can_move_by_themselves() {
    let mut window = demo();
    let side = window.get_by_role_and_label(Role::Button, "Controls");
    side.click();
    pass(&mut window, 0.1);
    // The first one is the expression pedal's.
    let first = window.get_all_by_label("Automate").next().unwrap();
    first.click();
    pass(&mut window, 0.1);
    click(&mut window, "Start");
    let panel = window.state().bench().unwrap().panel.clone();
    let pedal = panel.find("EXP1").unwrap();
    let (mut low, mut high) = (1.0_f64, 0.0_f64);
    for _ in 0..110 {
        pass(&mut window, 0.02);
        low = low.min(panel.value(pedal));
        high = high.max(panel.value(pedal));
    }
    assert!(low < 0.05 && high > 0.95, "{low} to {high}");
    click(&mut window, "Stop");
    pass(&mut window, 0.1);
    let stopped = panel.value(pedal);
    pass(&mut window, 0.2);
    assert_eq!(panel.value(pedal), stopped);
}

#[test]
fn the_output_can_be_recorded() {
    let mut window = demo();
    click(&mut window, "Audio and MIDI…");
    choose(&mut window, "Input", "Test tone");
    pass(&mut window, 0.3);
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("take.wav");
    let telemetry = |window: &common::Window, start: bool| {
        let telemetry = &window.state().bench().unwrap().telemetry;
        if start {
            telemetry.start_recording(&path).unwrap();
        } else {
            let message = telemetry.stop_recording().unwrap().unwrap();
            assert!(message.contains("take.wav"), "{message}");
        }
    };
    telemetry(&window, true);
    pass(&mut window, 0.5);
    assert!(window.query_by_label_contains("Stop ").is_some());
    telemetry(&window, false);
    let clip = Clip::from_wav(&path).unwrap();
    assert_eq!(clip.rate, 48_000.0);
    let left: Vec<f32> = clip.frames.iter().map(|f| f[0]).collect();
    assert!((20_000..40_000).contains(&left.len()), "{}", left.len());
    let hz = strongest_frequency(&left, clip.rate);
    assert!((hz - 440.0).abs() < 1.0, "{hz}");
}

#[test]
fn a_board_from_kicad_replaces_this_one() {
    let mut window = demo();
    let before = nets(&window);
    let path = repository().join("crates/board-core/tests/fixtures/knob_and_display.net");
    window.state_mut().import(&path);
    pass(&mut window, 0.2);
    assert_ne!(nets(&window), before);
    assert!(window.state().document().is_dirty());
    assert!(window.query_by_label_contains("Imported").is_some());
    window.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    window.step();
    window.step();
    assert_eq!(nets(&window), before);
    assert!(!window.state().document().is_dirty());
}

#[test]
fn nothing_is_lost_without_asking() {
    let folder = tempfile::tempdir().unwrap();
    let project = folder.path().join("synth");
    NewProject::default().create(&project).unwrap();
    let mut window = run_project(&project, SIZE);
    click(&mut window, "Capacitor");
    click(&mut window, "File");
    click(&mut window, "Exit");
    assert!(window.query_by_label("Save your changes?").is_some());
    click(&mut window, "Cancel");
    assert!(window.query_by_label("Save your changes?").is_none());
    assert!(window.state().document().is_dirty());
    click(&mut window, "File");
    click(&mut window, "Exit");
    click(&mut window, "Save");
    assert!(!window.state().document().is_dirty());
    let saved = std::fs::read_to_string(project.join("board.json")).unwrap();
    assert!(saved.contains("\"C1\""));
}

#[test]
fn it_opens_without_a_project_or_with_a_wrong_one() {
    let mut window = open(Options::default(), SIZE);
    pass(&mut window, 0.1);
    assert!(window.state().bench().is_none());
    assert!(
        window
            .query_by_label_contains("Open or create a project")
            .is_some()
    );

    let options = Options {
        project: Some("no/such/folder".into()),
        ..Default::default()
    };
    let mut window = open(options, SIZE);
    pass(&mut window, 0.1);
    assert!(window.query_by_label("Dismiss").is_some());

    // A tiny window and one without a board.
    let mut window = open(Options::default(), vec2(500.0, 300.0));
    pass(&mut window, 0.1);
    window.set_size(vec2(2500.0, 1400.0));
    pass(&mut window, 0.1);
}
