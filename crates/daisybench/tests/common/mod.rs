//! Runs the window without a window. Nothing makes a sound, and the user's
//! settings are left alone.
#![allow(dead_code, reason = "not every test uses all of it")]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use daisy_link::Board;
use daisy_link::simulated::SimulatedDaisy;
use daisybench::{App, Options};
use eframe::egui::{Pos2, Rect, Role, Vec2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use mcu_runtime::BuildState;

pub type Window = Harness<'static, App>;

pub const SIZE: Vec2 = vec2(1440.0, 900.0);

pub fn repository() -> PathBuf {
    std::path::absolute(Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")).unwrap()
}

/// The graphics card is only used once a test asks for a picture. Creating a
/// device for each of many parallel tests crashes some drivers now and then.
pub fn open(options: Options, size: Vec2) -> Window {
    // Never the one that may be connected.
    let nothing = SimulatedDaisy::new();
    nothing.set_board(Board::Absent);
    let options = Options {
        silent: true,
        hardware: options.hardware.or(Some(Arc::new(nothing))),
        ..options
    };
    Harness::builder()
        .with_size(size)
        .with_pixels_per_point(1.0)
        .with_step_dt(1.0 / 60.0)
        .build_eframe(|cc| App::new(&cc.egui_ctx, options))
}

/// Opens a project and waits until its firmware plays.
pub fn run_project(project: &Path, size: Vec2) -> Window {
    let options = Options {
        project: Some(project.to_owned()),
        ..Default::default()
    };
    let mut window = open(options, size);
    wait_for_firmware(&mut window);
    window
}

pub fn demo() -> Window {
    run_project(&repository().join("tests/bench"), SIZE)
}

pub fn wait_for_firmware(window: &mut Window) {
    wait(window, "the firmware to run", |app| {
        let status = app.bench().map(|b| b.live.firmware.status());
        let status = status.unwrap_or_default();
        assert_ne!(status.build, BuildState::Failed, "{status:?}");
        status.build == BuildState::Current && status.format.is_some_and(|f| f.running)
    });
}

pub fn pass(window: &mut Window, seconds: f64) {
    let end = Instant::now() + Duration::from_secs_f64(seconds);
    while Instant::now() < end {
        window.step();
        std::thread::sleep(Duration::from_millis(5));
    }
}

pub fn wait(window: &mut Window, what: &str, mut done: impl FnMut(&App) -> bool) {
    let start = Instant::now();
    while !done(window.state()) {
        assert!(start.elapsed().as_secs() < 90, "waited too long for {what}");
        pass(window, 0.02);
    }
}

/// Where something with this name is on the screen.
pub fn place(window: &Window, role: Role, name: &str) -> Rect {
    window.get_by_role_and_label(role, name).rect()
}

/// Presses at one place and lets go at another.
pub fn drag(window: &mut Window, from: Pos2, to: Pos2) {
    window.hover_at(from);
    window.step();
    window.drag_at(from);
    window.step();
    for i in 1..=8 {
        window.hover_at(from + (i as f32 / 8.0) * (to - from));
        window.step();
    }
    window.drop_at(to);
    window.step();
    window.step();
}

pub fn double_click(window: &mut Window, at: Pos2) {
    window.hover_at(at);
    window.step();
    for pressed in [true, false, true, false] {
        window.event(eframe::egui::Event::PointerButton {
            pos: at,
            button: eframe::egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        });
        window.step();
    }
    window.step();
}

/// Draws a wire between two pins.
pub fn wire(window: &mut Window, from: &str, to: &str) {
    let [from, to] = [from, to].map(|pin| place(window, Role::Button, pin).center());
    drag(window, from, to);
}

/// Adds a part from the list, which is too long to show all of them at once.
pub fn add(window: &mut Window, part: &str) {
    window.get_by_label(part).scroll_to_me();
    pass(window, 0.5);
    click(window, part);
}

pub fn click(window: &mut Window, name: &str) {
    window.get_by_label(name).click();
    window.step();
    window.step();
}

/// Picks something from a drop-down list.
pub fn choose(window: &mut Window, list: &str, option: &str) {
    window.get_by_role_and_label(Role::ComboBox, list).click();
    pass(window, 0.1);
    click(window, option);
}

pub fn nets(window: &Window) -> Vec<(String, Vec<String>)> {
    let board = window.state().document().board();
    let nets = board.nets.iter().map(|net| {
        let mut pins: Vec<String> = net.pins.iter().map(ToString::to_string).collect();
        pins.sort();
        (net.name.clone(), pins)
    });
    nets.collect()
}
