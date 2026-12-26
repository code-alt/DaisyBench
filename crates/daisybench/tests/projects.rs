//! Creates projects and looks after their files, like a person would.

mod common;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

use audio_loopback::{NewProject, Starter};
use common::{
    SIZE, Window, choose, click, double_click, open, pass, place, repository, wait,
    wait_for_firmware,
};
use daisybench::editor::Launch;
use daisybench::settings::Settings;
use daisybench::{Left, Lower, Options};
use eframe::egui::{Event, Key, Modifiers, Role};
use egui_kittest::kittest::Queryable;
use mcu_runtime::BuildState;

/// A folder for projects, settings that point there, and an editor that exists
/// only by name.
struct Place {
    dir: tempfile::TempDir,
}

impl Place {
    fn new() -> Self {
        let place = Self {
            dir: tempfile::tempdir().unwrap(),
        };
        std::fs::create_dir(place.projects()).unwrap();
        std::fs::write(place.editor(), "").unwrap();
        place.change(|settings| {
            settings.projects_folder = Some(place.projects());
            settings.editor = Some(place.editor());
        });
        place
    }

    fn projects(&self) -> PathBuf {
        self.dir.path().join("projects")
    }

    fn editor(&self) -> PathBuf {
        self.dir.path().join("Code.exe")
    }

    fn settings(&self) -> Settings {
        Settings::load(&self.dir.path().join("settings.json"))
    }

    fn change(&self, change: impl FnOnce(&mut Settings)) {
        let mut settings = self.settings();
        change(&mut settings);
        settings
            .save(&self.dir.path().join("settings.json"))
            .unwrap();
    }

    /// Nothing is really started; the second value receives what would be.
    fn open(&self, project: Option<&Path>) -> (Window, Receiver<Launch>) {
        let (launches, launched) = channel();
        let options = Options {
            project: project.map(Path::to_owned),
            settings: Some(self.dir.path().join("settings.json")),
            launches: Some(launches),
            ..Default::default()
        };
        (open(options, SIZE), launched)
    }

    fn launch(&self, arguments: &[&Path]) -> Launch {
        Launch::Program {
            program: self.editor(),
            arguments: arguments.iter().map(|a| a.as_os_str().into()).collect(),
        }
    }
}

fn type_text(window: &mut Window, text: &str) {
    window.event(Event::Text(text.to_owned()));
    window.step();
    window.step();
}

fn has(window: &Window, label: &str) -> bool {
    window.query_by_label_contains(label).is_some()
}

fn file(window: &Window, name: &str) -> eframe::egui::Pos2 {
    place(window, Role::TreeItem, name).left_center() + eframe::egui::vec2(30.0, 0.0)
}

#[test]
fn a_project_is_created_as_wished() {
    let place = Place::new();
    let (mut window, _) = place.open(None);
    window.key_press_modifiers(Modifiers::COMMAND, Key::N);
    pass(&mut window, 0.1);
    let folder = place.projects().join("my-project");
    assert!(has(&window, &format!("Creates {}", folder.display())));
    // The user sees where DaisyBench is on this computer.
    let home = mcu_runtime::home().unwrap().display().to_string();
    assert!(has(&window, &home));

    // The name is ready to be typed over.
    type_text(&mut window, "bad:name");
    assert!(has(&window, "cannot contain"));
    window.key_press(Key::Enter);
    window.step();
    assert!(has(&window, "Start with"), "nothing can be created yet");
    window.key_press_modifiers(Modifiers::COMMAND, Key::A);
    window.step();
    type_text(&mut window, "Drone");
    click(&mut window, "Bare board");
    click(&mut window, "Makefile");
    click(&mut window, "Create");

    wait_for_firmware(&mut window);
    assert!(!has(&window, "Start with"));
    let folder = place.projects().join("Drone");
    assert_eq!(window.state().project().unwrap().directory(), folder);
    let board = window.state().document().board();
    assert_eq!(board.name, "Drone");
    assert!(board.components.is_empty());
    assert_eq!(window.state().document().findings().errors(), 0);

    // The list of files shows what was made, and only that.
    for name in [
        ".vscode",
        ".gitignore",
        "AGENTS.md",
        "CLAUDE.md",
        "board.json",
        "main.cpp",
        "tests.json",
    ] {
        assert!(folder.join(name).exists(), "{name}");
        assert!(window.query_by_label(name).is_some(), "{name}");
    }
    assert!(!folder.join("Makefile").exists());
    let guide = std::fs::read_to_string(folder.join("AGENTS.md")).unwrap();
    assert!(guide.contains(&format!("`{home}`")), "{guide}");

    // The next one starts with the same wishes.
    let settings = place.settings();
    assert_eq!(settings.projects_folder.unwrap(), place.projects());
    assert_eq!(settings.new_project.starter, Starter::Bare);
    assert!(!settings.new_project.makefile);
    assert_eq!(settings.project.unwrap(), folder);
}

#[test]
fn enter_creates_and_escape_does_not() {
    let place = Place::new();
    let (mut window, _) = place.open(None);
    window.state_mut().show_left(Left::Files);
    window.step();
    click(&mut window, "New project…");
    window.key_press(Key::Escape);
    pass(&mut window, 0.1);
    assert!(!has(&window, "Start with"));
    click(&mut window, "New project…");
    click(&mut window, "Cancel");
    assert!(!has(&window, "Start with"));
    assert_eq!(std::fs::read_dir(place.projects()).unwrap().count(), 0);

    click(&mut window, "New project…");
    window.key_press(Key::Enter);
    wait_for_firmware(&mut window);
    assert!(place.projects().join("my-project/main.cpp").exists());

    // Changes to the board that is open are not lost.
    window.state_mut().show_left(Left::Parts);
    window.step();
    click(&mut window, "Capacitor");
    window.key_press_modifiers(Modifiers::COMMAND, Key::N);
    pass(&mut window, 0.1);
    // Keys belong to the dialog now.
    window.get_by_label("Bare board").focus();
    window.step();
    window.key_press(Key::Delete);
    window.step();
    assert!(window.state().document().is_dirty());
    click(&mut window, "Create");
    assert!(has(&window, "Save the board?"));
    click(&mut window, "Save");
    wait_for_firmware(&mut window);
    let folder = place.projects().join("my-project-2");
    assert_eq!(window.state().project().unwrap().directory(), folder);
    let saved = place.projects().join("my-project/board.json");
    assert!(std::fs::read_to_string(saved).unwrap().contains("\"C1\""));
}

#[test]
fn files_open_in_the_users_editor() {
    let place = Place::new();
    let folder = place.projects().join("synth");
    NewProject::default().create(&folder).unwrap();
    let (mut window, launched) = place.open(Some(&folder));
    window.state_mut().show_left(Left::Files);
    wait_for_firmware(&mut window);

    let at = file(&window, "main.cpp");
    double_click(&mut window, at);
    let source = folder.join("main.cpp");
    let expected = place.launch(&[&folder, &source]);
    assert_eq!(launched.try_recv(), Ok(expected));
    assert!(launched.try_recv().is_err(), "once is enough");
    click(&mut window, "Edit project");
    assert_eq!(launched.try_recv(), Ok(place.launch(&[&folder])));

    // A click opens a folder and closes it again.
    let settings = "c_cpp_properties.json";
    let vscode = file(&window, ".vscode");
    for is_open in [true, false] {
        window.hover_at(vscode);
        window.drag_at(vscode);
        window.step();
        window.drop_at(vscode);
        window.step();
        window.step();
        assert_eq!(window.query_by_label(settings).is_some(), is_open);
        pass(&mut window, 0.5);
    }

    // Files from elsewhere show up. They are not run.
    std::fs::write(folder.join("flash.exe"), "").unwrap();
    wait(&mut window, "the new file", |_| true);
    pass(&mut window, 1.3);
    let at = file(&window, "flash.exe");
    double_click(&mut window, at);
    let expected = Launch::Explorer(folder.join("flash.exe"));
    assert_eq!(launched.try_recv(), Ok(expected));

    window
        .get_by_role_and_label(Role::TreeItem, "board.json")
        .click_secondary();
    window.step();
    window.step();
    click(&mut window, "Show in Explorer");
    let expected = Launch::Explorer(folder.join("board.json"));
    assert_eq!(launched.try_recv(), Ok(expected));

    // Compiler errors lead to their line.
    let code = std::fs::read_to_string(&source).unwrap();
    let line = 1 + code.lines().position(|l| l.contains("hw.Init();")).unwrap();
    std::fs::write(&source, code.replace("hw.Init();", "hw.Unknown();")).unwrap();
    wait(&mut window, "the build to fail", |app| {
        app.bench().unwrap().live.firmware.status().build == BuildState::Failed
    });
    window.state_mut().show(Lower::Problems);
    pass(&mut window, 0.1);
    let error = format!("main.cpp({line}): error");
    window.get_by_label_contains(&error).click();
    window.step();
    window.step();
    let Ok(Launch::Program { arguments, .. }) = launched.try_recv() else {
        panic!("the editor was not started");
    };
    assert_eq!(arguments[..2], [folder.as_os_str(), "--goto".as_ref()]);
    let target = arguments[2].to_string_lossy().to_lowercase();
    let expected = format!("{}:{line}", source.display()).to_lowercase();
    assert_eq!(target, expected);
}

#[test]
fn the_editor_can_be_changed() {
    let place = Place::new();
    let folder = place.projects().join("synth");
    NewProject::default().create(&folder).unwrap();
    let default = daisybench::editor::Editors::find().choose(None);
    let other = place.dir.path().join("another editor.exe");
    std::fs::write(&other, "").unwrap();
    place.change(|settings| settings.editor = Some(other));
    let (mut window, launched) = place.open(Some(&folder));
    window.state_mut().show_left(Left::Files);
    pass(&mut window, 0.1);
    let Some(default) = default else {
        return; // a computer without any editor
    };
    choose(&mut window, "Text and code open in", &default.name);
    pass(&mut window, 0.1);
    // Follows the default from now on.
    assert_eq!(place.settings().editor, None);
    let at = file(&window, "board.json");
    double_click(&mut window, at);
    match launched.try_recv().unwrap() {
        Launch::Program { program, .. } => assert_eq!(program, default.program),
        launch => assert_eq!(launch, Launch::Windows(folder.join("board.json"))),
    }
}

/// It names the folder of DaisyBench on the PC where it was made.
#[test]
fn a_project_from_another_computer_is_corrected() {
    let place = Place::new();
    let folder = place.projects().join("synth");
    NewProject::default().create(&folder).unwrap();
    let home = mcu_runtime::home().unwrap().display().to_string();
    let guide = folder.join("AGENTS.md");
    let text = std::fs::read_to_string(&guide).unwrap();
    std::fs::write(&guide, text.replace(&home, r"D:\Somebody\DaisyBench")).unwrap();

    let (mut window, _) = place.open(Some(&folder));
    pass(&mut window, 0.1);
    assert!(has(&window, "now points to DaisyBench on this computer"));
    assert_eq!(std::fs::read_to_string(&guide).unwrap(), text);

    // The demo is part of DaisyBench and has nothing to correct.
    let demo = repository().join("firmware/expression_delay");
    let (mut window, _) = place.open(Some(&demo));
    window.state_mut().show_left(Left::Files);
    pass(&mut window, 0.1);
    assert!(!has(&window, "now points to"));
    // Its board is in another folder, but belongs to it.
    assert!(window.query_by_label("expression_delay.json").is_some());
}
