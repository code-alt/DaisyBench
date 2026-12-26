//! Pictures of the window, to look at. Nothing is compared.
//!
//! cargo test -p daisybench --test shots -- --ignored

mod common;

use audio_loopback::NewProject;
use common::{
    SIZE, Window, choose, click, demo, double_click, open, pass, place, repository, run_project,
    wait_for_firmware, wire,
};
use daisybench::settings::Settings;
use daisybench::{Left, Lower, Options};
use eframe::egui::{Event, Key, Modifiers, Role, vec2};
use egui_kittest::kittest::Queryable;

fn save(window: &mut Window, name: &str) {
    pass(window, 0.4);
    let folder = repository().join("target/shots");
    std::fs::create_dir_all(&folder).unwrap();
    let image = window.render().unwrap();
    image.save(folder.join(format!("{name}.png"))).unwrap();
}

#[test]
#[ignore = "makes pictures for people"]
fn take_pictures() {
    let mut window = demo();
    pass(&mut window, 1.0);
    save(&mut window, "start");
    let panel = window.state().bench().unwrap().panel.clone();
    panel.set(panel.find("EXP1").unwrap(), 0.7);

    click(&mut window, "Audio and MIDI…");
    pass(&mut window, 1.0);
    save(&mut window, "devices");
    choose(&mut window, "Input", "Test tone");
    pass(&mut window, 1.0);
    save(&mut window, "tone");
    click(&mut window, "Audio and MIDI…");
    save(&mut window, "workbench");

    let part = place(&window, Role::Button, "RV2");
    window.hover_at(part.left_top() + vec2(4.0, 4.0));
    let display = place(&window, Role::Button, "DS1");
    pass(&mut window, 1.0);
    double_click(&mut window, display.center());
    window.state_mut().show(Lower::Spectrum);
    save(&mut window, "spectrum");

    window.state_mut().show(Lower::Midi);
    window
        .get_by_role_and_label(Role::Button, "Controls")
        .click();
    save(&mut window, "midi");
    click(&mut window, "Pins");
    window.state_mut().show(Lower::Log);
    save(&mut window, "log");
}

#[test]
#[ignore = "makes pictures for people"]
fn take_pictures_of_trouble() {
    let mut window = demo();
    window
        .get_by_role_and_label(Role::Button, "Controls")
        .click();
    pass(&mut window, 0.2);
    let first = window.get_all_by_label("Automate").next().unwrap();
    first.click();
    pass(&mut window, 0.1);
    click(&mut window, "Start");
    save(&mut window, "automation");
    window.key_press(eframe::egui::Key::Escape);
    pass(&mut window, 0.5);

    wire(&mut window, "U1.VIN", "U1.D27");
    wire(&mut window, "U1.D10", "SW1.2");
    window.state_mut().show(Lower::Problems);
    window
        .get_by_role_and_label(Role::Button, "Properties")
        .click();
    window.get_by_role_and_label(Role::Button, "U1.D27").click();
    save(&mut window, "problems");
    click(&mut window, "File");
    save(&mut window, "menu");
    click(&mut window, "Exit");
    save(&mut window, "unsaved");
}

#[test]
#[ignore = "makes pictures for people"]
fn take_more_pictures() {
    let folder = tempfile::tempdir().unwrap();
    let settings = Settings {
        projects_folder: Some(folder.path().to_owned()),
        ..Default::default()
    };
    let path = folder.path().join("settings.json");
    settings.save(&path).unwrap();
    let options = Options {
        settings: Some(path),
        ..Default::default()
    };
    let mut window = open(options, SIZE);
    save(&mut window, "empty");
    window.state_mut().show_left(Left::Files);
    save(&mut window, "no files");
    click(&mut window, "New project…");
    save(&mut window, "new project");
    window.event(Event::Text("a/b".to_owned()));
    save(&mut window, "new project with a problem");
    window.key_press_modifiers(Modifiers::COMMAND, Key::A);
    window.step();
    window.event(Event::Text("Drone".to_owned()));
    window.step();
    window.key_press(Key::Enter);
    wait_for_firmware(&mut window);
    window
        .get_by_role_and_label(Role::TreeItem, ".vscode")
        .click();
    pass(&mut window, 0.1);
    window
        .get_by_role_and_label(Role::TreeItem, "board.json")
        .click_secondary();
    save(&mut window, "files");

    let project = folder.path().join("My synth");
    NewProject::default().create(&project).unwrap();
    let mut window = run_project(&project, vec2(1000.0, 640.0));
    pass(&mut window, 1.0);
    save(&mut window, "small");
}
