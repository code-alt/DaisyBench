//! The tabs of the code editor.

mod common;

use std::path::{Path, PathBuf};

use audio_loopback::NewProject;
use common::{SIZE, Window, click, double_click, pass, place, repository, run_project};
use daisybench::Left;
use eframe::egui::accesskit::Toggled;
use eframe::egui::{Event, PointerButton, Pos2, Rect, Role, Vec2, vec2};
use egui_kittest::kittest::{NodeT, Queryable};

const MANY: [&str; 9] = [
    "main.cpp",
    "board.json",
    "tests.json",
    "Makefile",
    "daisybench.json",
    "CLAUDE.md",
    "AGENTS.md",
    ".gitignore",
    "a_file_with_a_name_that_is_much_longer_than_anybody_needs.h",
];

fn project(dir: &Path) -> PathBuf {
    let folder = dir.join("synth");
    NewProject::default().create(&folder).unwrap();
    std::fs::write(folder.join(MANY[8]), "#pragma once\n").unwrap();
    folder
}

fn open_files(dir: &Path, size: Vec2, names: &[&str]) -> Window {
    let mut window = run_project(&project(dir), SIZE);
    window.state_mut().show_left(Left::Files);
    pass(&mut window, 0.2);
    for name in names {
        let at = place(&window, Role::TreeItem, name).center();
        double_click(&mut window, at);
        pass(&mut window, 0.3);
    }
    window.set_size(size);
    pass(&mut window, 0.6);
    window
}

fn tabs(window: &Window) -> Vec<(String, Rect, bool)> {
    let tabs = window.query_all_by_role(Role::Tab).map(|tab| {
        let node = tab.accesskit_node();
        let is_current = node.toggled() == Some(Toggled::True);
        (node.label().unwrap(), tab.rect(), is_current)
    });
    tabs.collect()
}

fn names(window: &Window) -> Vec<String> {
    tabs(window).into_iter().map(|(name, ..)| name).collect()
}

fn current(window: &Window) -> (String, Rect) {
    let tab = tabs(window)
        .into_iter()
        .find(|(.., is_current)| *is_current);
    let (name, rect, _) = tab.expect("a current tab");
    (name, rect)
}

fn press(window: &mut Window, at: Pos2, button: PointerButton) {
    window.hover_at(at);
    window.step();
    for pressed in [true, false] {
        window.event(Event::PointerButton {
            pos: at,
            button,
            pressed,
            modifiers: Default::default(),
        });
        window.step();
    }
    pass(window, 0.1);
}

#[test]
fn many_files_stay_in_one_row() {
    let dir = tempfile::tempdir().unwrap();
    for size in [SIZE, vec2(1000.0, 640.0)] {
        let folder = dir.path().join(size.x.to_string());
        let mut window = open_files(&folder, size, &MANY);
        let all = tabs(&window);
        assert_eq!(names(&window), MANY);
        for pair in all.windows(2) {
            assert_eq!(pair[0].1.y_range(), pair[1].1.y_range());
            assert_eq!(pair[0].1.right(), pair[1].1.left(), "a gap");
        }
        // The one that was opened last is in view, up to its end.
        let list = window
            .get_by_role_and_label(Role::Button, "All open files")
            .rect();
        let (name, rect) = current(&window);
        assert_eq!(name, MANY[8]);
        assert!(rect.right() <= list.left() + 1.0, "{rect:?} {list:?}");
        assert!(all[0].1.left() < rect.left() - list.left() + 400.0);

        // The mouse wheel gets to the others.
        window.hover_at(rect.center());
        window.step();
        window.event(Event::MouseWheel {
            unit: eframe::egui::MouseWheelUnit::Point,
            delta: vec2(0.0, 3000.0),
            phase: eframe::egui::TouchPhase::Move,
            source: eframe::egui::MouseWheelSource::Unknown,
            modifiers: Default::default(),
        });
        pass(&mut window, 0.6);
        assert!(tabs(&window)[0].1.left() > all[0].1.left() + 50.0);
        assert_eq!(current(&window).0, MANY[8]);

        // And so does the list.
        click(&mut window, "All open files");
        pass(&mut window, 0.2);
        let entries = window.query_all_by_role_and_label(Role::Button, "CLAUDE.md");
        entries.last().expect("an entry").click();
        pass(&mut window, 0.6);
        let (name, rect) = current(&window);
        assert_eq!(name, "CLAUDE.md");
        assert!(rect.right() <= list.left() + 1.0);
    }
}

#[test]
fn tabs_can_be_closed() {
    let dir = tempfile::tempdir().unwrap();
    let mut window = open_files(dir.path(), SIZE, &MANY[..4]);
    assert!(
        window
            .query_by_role_and_label(Role::Button, "All open files")
            .is_none()
    );
    let at = current(&window).1.center();
    press(&mut window, at, PointerButton::Middle);
    assert_eq!(names(&window), MANY[..3]);
    click(&mut window, "Close board.json");
    assert_eq!(names(&window), ["main.cpp", "tests.json"]);

    // Unsaved changes are not lost.
    let at = tabs(&window)[0].1.center();
    press(&mut window, at, PointerButton::Primary);
    assert_eq!(current(&window).0, "main.cpp");
    window.get_by_role(Role::MultilineTextInput).focus();
    window.step();
    window.event(Event::Text("x".to_owned()));
    window.step();
    assert_eq!(window.state().editor().unsaved(), ["main.cpp"]);
    click(&mut window, "Close main.cpp");
    assert!(window.query_by_label("main.cpp is not saved.").is_some());
    click(&mut window, "Keep open");
    let at = tabs(&window)[1].1.center();
    press(&mut window, at, PointerButton::Secondary);
    click(&mut window, "Close all");
    assert_eq!(names(&window), ["main.cpp"]);
    click(&mut window, "Close main.cpp");
    click(&mut window, "Close without saving");
    assert!(window.state().editor().is_empty());
}

#[test]
#[ignore = "makes pictures for people"]
fn take_pictures_of_tabs() {
    let dir = tempfile::tempdir().unwrap();
    let folder = repository().join("target/shots");
    let save = |window: &mut Window, name: &str| {
        pass(window, 0.4);
        let image = window.render().unwrap();
        image.save(folder.join(format!("{name}.png"))).unwrap();
    };
    let mut window = open_files(&dir.path().join("a"), SIZE, &MANY[..3]);
    window.get_by_role(Role::MultilineTextInput).focus();
    window.step();
    window.event(Event::Text(" ".to_owned()));
    let at = tabs(&window)[0].1.center();
    press(&mut window, at, PointerButton::Primary);
    save(&mut window, "tabs few");
    click(&mut window, "Find");
    window.event(Event::Text("volume".to_owned()));
    save(&mut window, "tabs find");
    click(&mut window, "Close tests.json");
    save(&mut window, "tabs unsaved");

    let mut window = open_files(&dir.path().join("b"), SIZE, &MANY);
    let at = tabs(&window)[6].1.center();
    press(&mut window, at, PointerButton::Primary);
    save(&mut window, "tabs many");
    click(&mut window, "All open files");
    save(&mut window, "tabs list");
    let window = &mut open_files(&dir.path().join("c"), vec2(1000.0, 640.0), &MANY);
    save(window, "tabs small");
}
