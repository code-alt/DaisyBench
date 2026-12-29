//! Creates projects and looks after their files, like a person would.

mod common;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

use audio_loopback::{NewProject, Starter};
use common::{
    SIZE, Window, add, click, double_click, open, pass, place, repository, wait, wait_for_firmware,
};
use daisybench::settings::Settings;
use daisybench::system::Launch;
use daisybench::{Left, Lower, Options};
use eframe::egui::{Event, Key, Modifiers, Role};
use egui_kittest::kittest::Queryable;
use mcu_runtime::BuildState;

/// How the guide of a project names a folder: without the name of the user.
fn in_guide(path: &str) -> String {
    let user = std::env::var("USERPROFILE").unwrap();
    format!("`{}`", path.replace(&user, "%USERPROFILE%"))
}

/// A folder for projects, and settings that point there.
struct Place {
    dir: tempfile::TempDir,
}

impl Place {
    fn new() -> Self {
        let place = Self {
            dir: tempfile::tempdir().unwrap(),
        };
        std::fs::create_dir(place.projects()).unwrap();
        let settings = Settings {
            projects_folder: Some(place.projects()),
            ..Default::default()
        };
        settings.save(&place.settings_file()).unwrap();
        place
    }

    fn projects(&self) -> PathBuf {
        self.dir.path().join("projects")
    }

    fn settings_file(&self) -> PathBuf {
        self.dir.path().join("settings.json")
    }

    fn settings(&self) -> Settings {
        Settings::load(&self.settings_file())
    }

    /// Nothing is really started; the second value receives what would be.
    fn open(&self, project: Option<&Path>) -> (Window, Receiver<Launch>) {
        let (launches, launched) = channel();
        let options = Options {
            project: project.map(Path::to_owned),
            settings: Some(self.settings_file()),
            launches: Some(launches),
            ..Default::default()
        };
        (open(options, SIZE), launched)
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
    let place_text = format!("Ctrl+S will save it in {}", folder.display());
    assert!(has(&window, &place_text));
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
    // It plays already, but nothing is kept before it is saved.
    let folder = place.projects().join("Drone");
    assert_eq!(std::fs::read_dir(place.projects()).unwrap().count(), 0);
    assert!(place.settings().project.is_none());
    assert!(has(&window, "Drone  (not saved yet)"));
    let temporary = window.state().project().unwrap().directory().to_owned();
    assert!(temporary.exists());
    window.key_press_modifiers(Modifiers::COMMAND, Key::S);
    window.step();
    assert!(!temporary.exists());
    assert!(!has(&window, "(not saved yet)"));
    wait_for_firmware(&mut window);
    assert_eq!(window.state().project().unwrap().directory(), folder);
    assert_eq!(
        window.state().document().path().unwrap(),
        folder.join("board.json")
    );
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
        let row = window.query_by_role_and_label(Role::TreeItem, name);
        assert!(row.is_some(), "{name}");
    }
    assert!(!folder.join("Makefile").exists());
    // The board comes first, and its code is a click away.
    assert!(window.state().editor().is_empty());
    assert!(!has(&window, "Open in my editor"));
    click(&mut window, "Code");
    assert!(!window.state().editor().is_empty());
    assert!(has(&window, "Open in my editor"));
    let guide = std::fs::read_to_string(folder.join("AGENTS.md")).unwrap();
    assert!(guide.contains(&in_guide(&home)), "{guide}");

    // The next one starts with the same wishes.
    let settings = place.settings();
    assert_eq!(settings.projects_folder.unwrap(), place.projects());
    assert_eq!(settings.new_project.starter, Starter::Bare);
    assert!(!settings.new_project.makefile);
    assert_eq!(settings.project.unwrap(), folder);
}

#[test]
fn a_pod_comes_wired_up() {
    let place = Place::new();
    let (mut window, _) = place.open(None);
    window.key_press_modifiers(Modifiers::COMMAND, Key::N);
    pass(&mut window, 0.1);
    assert!(has(&window, "Drum machine"));
    click(&mut window, "Daisy Pod");
    assert!(!has(&window, "Drum machine"), "that one is for a Seed");
    assert!(has(&window, "Tour of the Pod"));
    // A choice that both boards have stays.
    click(&mut window, "Bare board");
    click(&mut window, "Daisy Seed");
    click(&mut window, "Daisy Pod");
    click(&mut window, "Create");
    wait_for_firmware(&mut window);
    assert_eq!(window.state().document().findings().errors(), 0);
    assert_eq!(place.settings().new_project.starter, Starter::PodBare);
    let outline = window.state().document().board().outline.as_ref();
    assert_eq!(outline.unwrap().name, "Daisy Pod");

    window.key_press_modifiers(Modifiers::COMMAND, Key::N);
    pass(&mut window, 0.1);
    click(&mut window, "Tour of the Pod");
    click(&mut window, "Create");
    wait_for_firmware(&mut window);
    assert_eq!(window.state().document().findings().errors(), 0);
    pass(&mut window, 0.5);
    let panel = &window.state().bench().unwrap().panel;
    assert!(panel.led_glow("LED1.red").unwrap() > 0.001);
    assert_eq!(place.settings().new_project.starter, Starter::Pod);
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

    // Those that nobody has touched leave nothing behind, and do not ask.
    for _ in 0..2 {
        window.state_mut().show_left(Left::Files);
        window.step();
        window.key_press_modifiers(Modifiers::COMMAND, Key::N);
        pass(&mut window, 0.1);
        window.key_press(Key::Enter);
        pass(&mut window, 0.1);
        wait_for_firmware(&mut window);
        assert!(has(&window, "my-project  (not saved yet)"));
    }
    assert_eq!(std::fs::read_dir(place.projects()).unwrap().count(), 0);

    // Changes to the board that is open are not lost.
    window.state_mut().show_left(Left::Parts);
    window.step();
    add(&mut window, "Capacitor");
    window.key_press_modifiers(Modifiers::COMMAND, Key::N);
    pass(&mut window, 0.1);
    // Keys belong to the dialog now.
    window.get_by_label("Bare board").focus();
    window.step();
    window.key_press(Key::Delete);
    window.step();
    assert!(window.state().document().is_dirty());
    click(&mut window, "Create");
    assert!(has(&window, "Not saved yet: the new project my-project"));
    click(&mut window, "Save");
    wait_for_firmware(&mut window);
    let saved = place.projects().join("my-project/board.json");
    assert!(std::fs::read_to_string(saved).unwrap().contains("\"C1\""));
    // The next one has the same name, as that was free when the dialog came up.
    window.key_press_modifiers(Modifiers::COMMAND, Key::S);
    window.step();
    let folder = place.projects().join("my-project-2");
    assert_eq!(window.state().project().unwrap().directory(), folder);
}

/// Code that was typed into a new project is work, too.
#[test]
fn a_new_project_is_saved_with_its_code() {
    let place = Place::new();
    let (mut window, launched) = place.open(None);
    window.key_press_modifiers(Modifiers::COMMAND, Key::N);
    pass(&mut window, 0.1);
    window.key_press(Key::Enter);
    wait_for_firmware(&mut window);
    click(&mut window, "Show folder");
    assert!(launched.try_recv().is_err());
    assert!(has(&window, "Save the project first"));

    click(&mut window, "Code");
    let text = window.get_by_role(Role::MultilineTextInput);
    text.focus();
    window.step();
    type_text(&mut window, "// mine\n");
    window.key_press_modifiers(Modifiers::COMMAND, Key::S);
    window.step();
    let main = place.projects().join("my-project/main.cpp");
    assert!(std::fs::read_to_string(&main).unwrap().contains("// mine"));
    // The open file has moved along.
    pass(&mut window, 1.2);
    type_text(&mut window, "// more\n");
    window.key_press_modifiers(Modifiers::COMMAND, Key::S);
    window.step();
    assert!(std::fs::read_to_string(&main).unwrap().contains("// more"));
    wait_for_firmware(&mut window);
}

#[test]
fn files_open_here_or_in_other_programs() {
    let place = Place::new();
    let folder = place.projects().join("synth");
    NewProject::default().create(&folder).unwrap();
    let (mut window, launched) = place.open(Some(&folder));
    window.state_mut().show_left(Left::Files);
    wait_for_firmware(&mut window);

    let at = file(&window, "main.cpp");
    double_click(&mut window, at);
    assert!(launched.try_recv().is_err());
    assert!(!window.state().editor().is_empty());
    click(&mut window, "Open in my editor");
    let source = folder.join("main.cpp");
    assert_eq!(launched.try_recv(), Ok(Launch::Open(source.clone())));

    click(&mut window, "Use my own editor");
    assert!(place.settings().own_editor);
    pass(&mut window, 0.5);
    let at = file(&window, "main.cpp");
    double_click(&mut window, at);
    assert_eq!(launched.try_recv(), Ok(Launch::Open(source.clone())));
    assert!(launched.try_recv().is_err(), "once is enough");
    click(&mut window, "Show folder");
    assert_eq!(launched.try_recv(), Ok(Launch::Open(folder.clone())));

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

    // Files from elsewhere show up.
    std::fs::write(folder.join("notes.txt"), "").unwrap();
    pass(&mut window, 1.3);
    let at = file(&window, "notes.txt");
    double_click(&mut window, at);
    let expected = Launch::Open(folder.join("notes.txt"));
    assert_eq!(launched.try_recv(), Ok(expected));

    window
        .get_by_role_and_label(Role::TreeItem, "board.json")
        .click_secondary();
    window.step();
    window.step();
    click(&mut window, "Show in Explorer");
    let expected = Launch::Select(folder.join("board.json"));
    assert_eq!(launched.try_recv(), Ok(expected));

    // Compiler errors lead to their file.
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
    let Ok(Launch::Open(file)) = launched.try_recv() else {
        panic!("the file was not opened");
    };
    let lower_case = |path: &Path| path.to_string_lossy().to_lowercase();
    assert_eq!(lower_case(&file), lower_case(&source));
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
    let elsewhere = text.replace(&in_guide(&home), r"`D:\Somebody\DaisyBench`");
    assert_ne!(elsewhere, text);
    std::fs::write(&guide, elsewhere).unwrap();

    let (mut window, _) = place.open(Some(&folder));
    pass(&mut window, 0.1);
    assert!(has(&window, "now points to DaisyBench on this computer"));
    assert_eq!(std::fs::read_to_string(&guide).unwrap(), text);

    // A project without a guide has nothing to correct.
    let demo = repository().join("tests/bench");
    let (mut window, _) = place.open(Some(&demo));
    window.state_mut().show_left(Left::Files);
    pass(&mut window, 0.1);
    assert!(!has(&window, "now points to"));
}
