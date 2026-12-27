//! Writes code and puts it on a simulated Daisy, like a person would.

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use audio_loopback::{NewProject, Starter};
use common::{SIZE, Window, click, open, pass, repository, wait, wait_for_firmware};
use daisy_link::simulated::SimulatedDaisy;
use daisy_link::{Board, Kit};
use daisybench::side::Tab;
use daisybench::{Central, Lower, Options};
use eframe::egui::{Event, Key, Modifiers, Role};
use egui_kittest::kittest::Queryable;

/// Without the compiler for the Daisy, there is nothing to send.
fn has_kit() -> bool {
    let has_kit = Kit::find().is_ok();
    if !has_kit {
        eprintln!("skipped: there is no compiler for the Daisy");
    }
    has_kit
}

fn new_project(dir: &Path) -> PathBuf {
    let folder = dir.join("My synth");
    let options = NewProject {
        starter: Starter::Bare,
        ..Default::default()
    };
    options.create(&folder).unwrap();
    folder
}

fn start(project: &Path, daisy: &SimulatedDaisy) -> Window {
    let options = Options {
        project: Some(project.to_owned()),
        hardware: Some(Arc::new(daisy.clone())),
        ..Default::default()
    };
    let mut window = open(options, SIZE);
    wait_for_firmware(&mut window);
    window
}

fn has(window: &Window, label: &str) -> bool {
    window.query_all_by_label_contains(label).next().is_some()
}

fn wait_for(window: &mut Window, label: &str) {
    for _ in 0..1500 {
        if has(window, label) {
            return;
        }
        pass(window, 0.02);
    }
    panic!("{label:?} does not appear");
}

#[test]
fn a_project_gets_onto_the_daisy() {
    if !has_kit() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let project = new_project(dir.path());
    let daisy = SimulatedDaisy::new();
    daisy.set_board(Board::Absent);
    let mut window = start(&project, &daisy);
    click(&mut window, "Send to Daisy");
    wait_for(&mut window, "Hold down the BOOT button");
    assert_eq!(daisy.starts(), 0);

    // Windows sees it for the first time.
    daisy.set_board(Board::NeedsDriver);
    wait_for(&mut window, "Install USB driver");
    click(&mut window, "Install USB driver");
    wait_for(&mut window, "My synth is on the Daisy and running");
    assert_eq!(daisy.starts(), 1);
    let file = std::fs::read(project.join("build/My_synth.bin")).unwrap();
    assert_eq!(daisy.memory()[..file.len()], file);
    assert!(has(&window, "Memory"));
}

#[test]
fn nothing_is_sent_after_cancelling() {
    if !has_kit() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let daisy = SimulatedDaisy::new();
    daisy.set_board(Board::Absent);
    let mut window = start(&new_project(dir.path()), &daisy);
    window.state_mut().show_side(Tab::Daisy);
    pass(&mut window, 0.1);
    click(&mut window, "Test with a blinking light");
    wait_for(&mut window, "Hold down the BOOT button");
    click(&mut window, "Cancel");
    wait_for(&mut window, "Cancelled.");
    daisy.set_board(Board::Ready);
    wait_for(&mut window, "Daisy ready for a program");
    pass(&mut window, 0.5);
    assert_eq!(daisy.starts(), 0);
}

#[test]
fn mistakes_lead_to_their_line() {
    if !has_kit() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let project = new_project(dir.path());
    let daisy = SimulatedDaisy::new();
    let mut window = start(&project, &daisy);
    // Only the compiler for the Daisy sees this.
    let main = project.join("main.cpp");
    let code = std::fs::read_to_string(&main).unwrap();
    let line = code.lines().count() + 2;
    let broken = "\n#ifndef DAISYBENCH\n#error only there\n#endif\n";
    std::fs::write(&main, code + broken).unwrap();
    click(&mut window, "Send to Daisy");
    wait_for(&mut window, "does not compile for the Daisy");
    assert_eq!(daisy.starts(), 0);
    let error = format!("main.cpp({}): error", line + 1);
    window.get_by_label_contains(&error).click();
    pass(&mut window, 0.1);
    assert!(!window.state().editor().is_empty());
    assert!(has(&window, "Open in my editor"));
}

#[test]
fn code_is_edited_saved_and_run() {
    let dir = tempfile::tempdir().unwrap();
    let project = new_project(dir.path());
    let daisy = SimulatedDaisy::new();
    daisy.set_board(Board::Absent);
    let mut window = start(&project, &daisy);
    click(&mut window, "Code");
    pass(&mut window, 0.1);
    let text = window.get_by_role(Role::MultilineTextInput);
    text.focus();
    window.step();
    window.key_press_modifiers(Modifiers::COMMAND | Modifiers::CTRL, Key::Home);
    window.step();
    for event in ["// {", "\n", "loud"] {
        if event == "\n" {
            window.key_press(Key::Enter);
        } else {
            window.event(Event::Text(event.to_owned()));
        }
        window.step();
    }
    assert_eq!(window.state().editor().unsaved(), ["main.cpp"]);
    assert!(has(&window, "unsaved changes"));
    window.key_press_modifiers(Modifiers::COMMAND, Key::S);
    window.step();
    assert!(window.state().editor().unsaved().is_empty());
    let main = project.join("main.cpp");
    let code = std::fs::read_to_string(&main).unwrap();
    assert!(code.starts_with("// {\n    loud"), "{code}");

    // The simulation notices, and the mistake is not lost on anybody.
    wait(&mut window, "the build to fail", |app| {
        let status = app.bench().unwrap().live.firmware.status();
        status.build == mcu_runtime::BuildState::Failed
    });

    // Undo belongs to the text now.
    window.get_by_role(Role::MultilineTextInput).focus();
    window.step();
    for _ in 0..3 {
        window.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        window.step();
    }
    let unsaved = window.state().editor().unsaved();
    assert_eq!(unsaved, ["main.cpp"]);

    // Closing the window would lose it.
    click(&mut window, "File");
    click(&mut window, "Exit");
    assert!(has(&window, "Not saved yet: main.cpp"));
    click(&mut window, "Cancel");
    assert!(!has(&window, "Not saved yet"));
}

#[test]
fn printed_text_appears_in_the_log() {
    let daisy = SimulatedDaisy::new();
    let port = "COM7".to_owned();
    daisy.set_board(Board::Printing { port });
    let mut window = start(&repository().join("firmware/expression_delay"), &daisy);
    window.state_mut().show(Lower::Log);
    window.state_mut().show_central(Central::Board);
    daisy.print("cutoff 42\r\n");
    wait_for(&mut window, "Daisy: cutoff 42");
    window.state_mut().show_side(Tab::Daisy);
    wait_for(&mut window, "Daisy is running, on COM7");
}
