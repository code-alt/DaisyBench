//! Starting a project from scratch.

use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// What the Daisy sits on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Carrier {
    /// A breadboard, with parts of one's own.
    Breadboard,
    /// Electrosmith's Daisy Pod.
    Pod,
}

/// What a new project starts with.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Starter {
    /// Audio in and out, and a volume knob.
    #[default]
    Volume,
    /// Only the Daisy and its supply, with firmware that plays silence.
    Bare,
    Tone,
    Synth,
    Delay,
    Drums,
    Looper,
    Touch,
    Pod,
    /// A Pod with nothing left out but the program.
    PodBare,
    PodSynth,
}

/// The files of a starter, from its folder in `templates`.
macro_rules! template {
    ($program:literal) => {
        template!($program, $program)
    };
    ($program:literal, $board:literal) => {
        [
            include_str!(concat!("../templates/", $program, "/main.cpp")),
            include_str!(concat!("../templates/", $board, "/board.json")),
            include_str!(concat!("../templates/", $program, "/tests.json")),
        ]
    };
}

impl Starter {
    pub const ALL: [Self; 11] = [
        Self::Volume,
        Self::Bare,
        Self::Tone,
        Self::Synth,
        Self::Delay,
        Self::Drums,
        Self::Looper,
        Self::Touch,
        Self::Pod,
        Self::PodBare,
        Self::PodSynth,
    ];

    /// What it is called on the command line.
    pub fn id(self) -> &'static str {
        match self {
            Self::Volume => "volume",
            Self::Bare => "bare",
            Self::Tone => "tone",
            Self::Synth => "synth",
            Self::Delay => "delay",
            Self::Drums => "drums",
            Self::Looper => "looper",
            Self::Touch => "touch",
            Self::Pod => "pod",
            Self::PodBare => "pod-bare",
            Self::PodSynth => "pod-synth",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Volume => "Volume knob",
            Self::Bare | Self::PodBare => "Bare board",
            Self::Tone => "Tone",
            Self::Synth | Self::PodSynth => "Synth",
            Self::Delay => "Delay",
            Self::Drums => "Drum machine",
            Self::Looper => "Looper",
            Self::Touch => "Touch synth",
            Self::Pod => "Tour of the Pod",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Volume => "audio in and out, and a knob for the level",
            Self::Bare => "only the Daisy and its power, and silence",
            Self::Tone => "two knobs, and a button for the waveform",
            Self::Synth => "four voices, played by MIDI, and three knobs",
            Self::Delay => "echoes, with three knobs",
            Self::Drums => "patterns to change in the code",
            Self::Looper => "records up to a minute, with two buttons",
            Self::Touch => "twelve touch pads and two knobs",
            Self::Pod => "every knob, button and light does something",
            Self::PodBare => "all of the Pod, and silence",
            Self::PodSynth => "played by MIDI or with the buttons",
        }
    }

    pub fn carrier(self) -> Carrier {
        match self {
            Self::Pod | Self::PodBare | Self::PodSynth => Carrier::Pod,
            _ => Carrier::Breadboard,
        }
    }

    /// The same on another board, or what that one usually starts with.
    pub fn on(self, carrier: Carrier) -> Self {
        let mut there = Self::ALL.into_iter().filter(|s| s.carrier() == carrier);
        let first = there.clone().next().unwrap_or_default();
        there.find(|s| s.title() == self.title()).unwrap_or(first)
    }

    /// The firmware, its board and its tests.
    fn files(self) -> [&'static str; 3] {
        match self {
            Self::Volume => template!("volume"),
            Self::Bare => template!("bare"),
            Self::Tone => template!("tone"),
            Self::Synth => template!("synth"),
            Self::Delay => template!("delay"),
            Self::Drums => template!("drums"),
            Self::Looper => template!("looper"),
            Self::Touch => template!("touch"),
            Self::Pod => template!("pod"),
            Self::PodBare => template!("pod_bare", "pod"),
            Self::PodSynth => template!("pod_synth", "pod"),
        }
    }
}

/// Which files a new project gets, besides the firmware and its board.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NewProject {
    pub starter: Starter,
    /// `tests.json`
    pub tests: bool,
    /// `AGENTS.md`, and a `CLAUDE.md` that points there.
    pub guide: bool,
    /// Settings that let VS Code find the libraries.
    pub completion: bool,
    /// `Makefile` for the real Daisy.
    pub makefile: bool,
    pub gitignore: bool,
}

impl Default for NewProject {
    fn default() -> Self {
        Self {
            starter: Starter::Volume,
            tests: true,
            guide: true,
            completion: true,
            makefile: true,
            gitignore: true,
        }
    }
}

const GUIDE: &str = "AGENTS.md";
const COMPLETION: &str = ".vscode/c_cpp_properties.json";
/// Comes right before the path of DaisyBench in the guide.
const HOME_PHRASE: &str = "DaisyBench is in";
/// Holds the path of DaisyBench in the settings of VS Code.
const HOME_VARIABLE: &str = "DAISYBENCH_HOME";
const USER_FOLDER: &str = r"%USERPROFILE%\";

impl NewProject {
    /// Files that make up the project. None of them may exist already.
    fn files(&self) -> Vec<(&'static str, &'static str)> {
        let [main, board, tests] = self.starter.files();
        let config = include_str!("../templates/daisybench.json");
        let mut files = vec![
            ("main.cpp", main),
            ("board.json", board),
            ("daisybench.json", config),
        ];
        if self.tests {
            files.push(("tests.json", tests));
        }
        if self.makefile {
            files.push(("Makefile", include_str!("../templates/Makefile")));
        }
        files
    }

    /// Files that a folder may already have; then they stay as they are.
    fn extras(&self) -> Vec<(&'static str, &'static str)> {
        let mut files = Vec::new();
        if self.guide {
            files.push((GUIDE, include_str!("../templates/AGENTS.md")));
            // Most AI tools read `AGENTS.md`; Claude Code can be sent there.
            files.push(("CLAUDE.md", "@AGENTS.md\n"));
        }
        if self.completion {
            let settings = include_str!("../templates/c_cpp_properties.json");
            files.push((COMPLETION, settings));
        }
        if self.gitignore {
            files.push((".gitignore", include_str!("../templates/gitignore")));
        }
        files
    }

    /// Why the project cannot be created in this folder, if so.
    pub fn problem(&self, folder: &Path) -> Option<String> {
        if folder.is_file() {
            return Some(format!("{} is a file", folder.display()));
        }
        let mut files = self.files().into_iter();
        let (taken, _) = files.find(|(file, _)| folder.join(file).exists())?;
        Some(format!("{} already contains {taken}", folder.display()))
    }

    /// Fills a folder with a small working project. Nothing that is already
    /// there gets replaced. Returns the names of the new files.
    pub fn create(&self, folder: &Path) -> Result<Vec<&'static str>, String> {
        if let Some(problem) = self.problem(folder) {
            return Err(problem);
        }
        let home = mcu_runtime::home();
        if home.is_none() && (self.guide || self.completion) {
            return Err(
                "the DaisyBench folder was not found; set DAISYBENCH_HOME to it".to_owned(),
            );
        }
        let home = home.unwrap_or_default();

        let name = folder.file_name().map_or_else(
            || "firmware".to_owned(),
            |n| n.to_string_lossy().into_owned(),
        );
        // GNU make cannot cope with spaces in names.
        let target: String = name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        let extras = self.extras().into_iter();
        let extras = extras.filter(|(file, _)| !folder.join(file).exists());
        let mut created = Vec::new();
        for (file, contents) in self.files().into_iter().chain(extras) {
            let mut contents = contents
                .replace("\r\n", "\n")
                .replace("\"PROJECT_NAME\"", &quoted(&name))
                .replace("PROJECT_TARGET", &target)
                .replace("PATH_OF_DAISYBENCH", &path_for_guide(&home))
                .replace("\"PATH_WITH_SLASHES\"", &quoted(&path_for_settings(&home)));
            if file == COMPLETION {
                contents = name_compiler(&contents, &home);
            }
            if file == GUIDE {
                // Only what is there.
                for (included, row) in [
                    (self.tests, "| `tests.json`"),
                    (self.makefile, "| `Makefile`"),
                ] {
                    if !included {
                        let lines = contents.split_inclusive('\n');
                        contents = lines.filter(|line| !line.starts_with(row)).collect();
                    }
                }
            }
            let path = folder.join(file);
            path.parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(&path, contents))
                .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
            created.push(file);
        }
        Ok(created)
    }
}

fn quoted(text: &str) -> String {
    Value::from(text).to_string()
}

/// The path without the user's folder, which usually has their name in it. Projects
/// get published, and nobody expects to find that there.
fn in_user_folder(path: &Path) -> Option<String> {
    let user = std::env::var("USERPROFILE").ok()?;
    let path = path.display().to_string();
    let start = path.get(..user.len())?;
    let rest = path[start.len()..].strip_prefix('\\')?;
    (!user.is_empty() && start.eq_ignore_ascii_case(&user)).then(|| rest.to_owned())
}

fn path_for_guide(path: &Path) -> String {
    match in_user_folder(path) {
        Some(rest) => format!("{USER_FOLDER}{rest}"),
        None => path.display().to_string(),
    }
}

/// VS Code has a syntax of its own for variables, and slashes.
fn path_for_settings(path: &Path) -> String {
    let path = match in_user_folder(path) {
        Some(rest) => format!("${{env:USERPROFILE}}/{rest}"),
        None => path.display().to_string(),
    };
    path.replace('\\', "/")
}

/// If DaisyBench came with a compiler, VS Code can use it, too.
fn name_compiler(settings: &str, home: &Path) -> String {
    let Some(folder) = mcu_runtime::bundled_compiler(home) else {
        return settings.to_owned();
    };
    let folder = match folder.strip_prefix(home) {
        Ok(folder) => format!("${{{HOME_VARIABLE}}}/{}", folder.display()),
        Err(_) => path_for_settings(&folder),
    };
    let compiler = quoted(&format!("{folder}/bin/clang++.exe"));
    settings.replace(
        r#""intelliSenseMode": "windows-msvc-x64""#,
        &format!(
            "\"compilerPath\": {compiler},\n      \"intelliSenseMode\": \"windows-clang-x64\""
        ),
    )
}

/// What is wrong with a name for a folder, if anything.
pub fn name_problem(name: &str) -> Option<&'static str> {
    const DEVICES: [&str; 4] = ["CON", "PRN", "AUX", "NUL"];
    let stem = name.split('.').next().unwrap_or_default().trim_end();
    let stem = stem.to_ascii_uppercase();
    let is_port = ["COM", "LPT"].iter().any(|port| {
        let number = stem.strip_prefix(port);
        number.is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit())
    });
    if name.trim().is_empty() {
        Some("Give the project a name")
    } else if name.contains(['<', '>', ':', '"', '/', '\\', '|', '?', '*'])
        || name.contains(char::is_control)
    {
        Some("A name cannot contain < > : \" / \\ | ? *")
    } else if name.ends_with(['.', ' ']) {
        Some("A name cannot end in a dot or a space")
    } else if is_port || DEVICES.contains(&stem.as_str()) {
        Some("Windows keeps this name for itself")
    } else {
        None
    }
}

/// Corrects the path of DaisyBench in a project that came from another PC, or
/// after DaisyBench has moved. Returns whether anything had to be changed.
pub fn update_home(folder: &Path) -> Result<bool, String> {
    match mcu_runtime::home() {
        Some(home) => set_home(folder, &home),
        None => Ok(false),
    }
}

fn set_home(folder: &Path, home: &Path) -> Result<bool, String> {
    let guide = |text: &str| {
        let old = home_in_guide(text)?;
        Some(text.replace(old, &path_for_guide(home)))
    };
    let completion = |text: &str| {
        let settings: Value = serde_json::from_str(text).ok()?;
        let old = settings["env"][HOME_VARIABLE].as_str()?;
        Some(text.replace(&quoted(old), &quoted(&path_for_settings(home))))
    };
    let guide = correct(&folder.join(GUIDE), guide)?;
    let completion = correct(&folder.join(COMPLETION), completion)?;
    Ok(guide || completion)
}

/// Without the file, or in one that someone has rewritten, there is nothing to
/// correct.
fn correct(path: &Path, change: impl Fn(&str) -> Option<String>) -> Result<bool, String> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Ok(false);
    };
    match change(&text) {
        Some(corrected) if corrected != text => std::fs::write(path, corrected)
            .map(|()| true)
            .map_err(|e| format!("cannot correct {}: {e}", path.display())),
        _ => Ok(false),
    }
}

fn home_in_guide(text: &str) -> Option<&str> {
    let (_, rest) = text.split_once(HOME_PHRASE)?;
    let (path, _) = rest.trim_start().strip_prefix('`')?.split_once('`')?;
    (path.starts_with(USER_FOLDER) || Path::new(path).is_absolute()).then_some(path)
}

#[cfg(test)]
mod tests {
    use mcu_runtime::{Project, Toolchain};

    use super::*;
    use crate::{Suite, load_board};

    fn read(folder: &Path, file: &str) -> String {
        std::fs::read_to_string(folder.join(file)).unwrap()
    }

    fn check(options: &NewProject, name: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join(name);
        options.create(&folder).unwrap();
        let project = Project::open(&folder).unwrap();
        let board = load_board(&project, None).unwrap();
        assert_eq!(board.board().board().name, name);
        assert_eq!(board.report().violations, []);
        let build = Toolchain::find().unwrap().build(&project).unwrap();
        assert_eq!(build.warnings, []);
        for test in Suite::load(&project).unwrap().all_tests(&board) {
            let outcome = test.run(build.dll(), &board, project.directory()).unwrap();
            assert!(outcome.passed(), "{}: {:?}", outcome.name, outcome.failures);
        }
        dir
    }

    #[test]
    fn a_new_project_works_right_away() {
        let dir = check(&NewProject::default(), "My 'first' synth");
        let folder = dir.path().join("My 'first' synth");
        let makefile = read(&folder, "Makefile");
        assert!(makefile.contains("TARGET = My__first__synth"), "{makefile}");
        assert!(read(&folder, "tests.json").contains("RV1"));

        // An AI tool that opens the project has to find the full guide.
        let guide = read(&folder, GUIDE);
        let home = home_in_guide(&guide).unwrap();
        assert_eq!(home, path_for_guide(&mcu_runtime::home().unwrap()));
        let user = std::env::var("USERPROFILE").unwrap();
        let full = home.replace("%USERPROFILE%", &user);
        assert!(Path::new(&full).join(GUIDE).is_file(), "{full}");
        // The project can be published without giving away who made it.
        for file in std::fs::read_dir(&folder).unwrap().flatten() {
            let text = std::fs::read_to_string(file.path()).unwrap_or_default();
            assert!(!text.contains(&user), "{:?}: {text}", file.path());
        }
        let settings = read(&folder, COMPLETION);
        assert!(!settings.contains(&user.replace('\\', "/")), "{settings}");
        for file in ["tests.json", "Makefile"] {
            assert!(guide.contains(&format!("| `{file}`")), "{guide}");
        }
    }

    #[test]
    fn a_bare_project_is_only_the_daisy() {
        let bare = NewProject {
            starter: Starter::Bare,
            ..Default::default()
        };
        let dir = check(&bare, "bare");
        assert!(read(&dir.path().join("bare"), "board.json").contains("\"components\": []"));
    }

    #[test]
    fn every_starter_works() {
        for starter in Starter::ALL {
            let options = NewProject {
                starter,
                ..Default::default()
            };
            check(&options, starter.id());
        }
    }

    #[test]
    fn only_the_chosen_files_are_created() {
        let dir = tempfile::tempdir().unwrap();
        let nothing = NewProject {
            starter: Starter::Bare,
            tests: false,
            guide: false,
            completion: false,
            makefile: false,
            gitignore: false,
        };
        let files = nothing.create(&dir.path().join("a")).unwrap();
        assert_eq!(files, ["main.cpp", "board.json", "daisybench.json"]);
        assert_eq!(std::fs::read_dir(dir.path().join("a")).unwrap().count(), 3);

        let guide = NewProject {
            guide: true,
            ..nothing.clone()
        };
        let files = guide.create(&dir.path().join("b")).unwrap();
        assert_eq!(files[3..], ["AGENTS.md", "CLAUDE.md"]);
        // It does not mention files that are not there.
        let guide = read(&dir.path().join("b"), GUIDE);
        assert!(!guide.contains("| `tests.json`"), "{guide}");
        assert!(!guide.contains("Makefile"), "{guide}");
        assert!(guide.contains("| `board.json`"), "{guide}");
    }

    /// The settings of VS Code have to work as they are, so this compiles with
    /// nothing else.
    #[test]
    fn code_completion_finds_the_libraries() {
        let dir = tempfile::tempdir().unwrap();
        NewProject::default().create(dir.path()).unwrap();
        let settings: Value = serde_json::from_str(&read(dir.path(), COMPLETION)).unwrap();
        let home = settings["env"][HOME_VARIABLE].as_str().unwrap();
        let user = std::env::var("USERPROFILE").unwrap();
        let home = &home.replace("${env:USERPROFILE}", &user);
        let settings = &settings["configurations"][0];
        let list = |key: &str| -> Vec<String> {
            let values = settings[key].as_array().unwrap().iter();
            let values = values.map(|v| v.as_str().unwrap());
            let folder = dir.path().to_str().unwrap();
            let fill = |v: &str| v.replace("${DAISYBENCH_HOME}", home);
            values
                .map(|v| fill(v).replace("${workspaceFolder}", folder))
                .collect()
        };
        for path in list("includePath").iter().chain(&list("forcedInclude")) {
            assert!(Path::new(path).exists(), "{path}");
        }
        std::fs::write(
            dir.path().join("main.cpp"),
            "#include \"daisy_seed.h\"\n#include \"daisysp.h\"\n#include \"fatfs.h\"\n\
             daisysp::Oscillator osc;\ndaisysp::ReverbSc verb;\ndaisy::FatFSInterface fsi;\n",
        )
        .unwrap();
        let tool = find_msvc_tools::find_tool("x86_64-pc-windows-msvc", "cl.exe").unwrap();
        let output = tool
            .to_command()
            .args(["/nologo", "/Zs", "/std:c++20", "/EHsc", "/utf-8", "/w"])
            .args(list("includePath").iter().map(|p| format!("/I{p}")))
            .args(list("forcedInclude").iter().map(|p| format!("/FI{p}")))
            .args(list("defines").iter().map(|d| format!("/D{d}")))
            .arg(dir.path().join("main.cpp"))
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{text}");
    }

    #[test]
    fn the_path_follows_daisybench_to_another_pc() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path();
        NewProject::default().create(folder).unwrap();
        let [guide, settings] = [GUIDE, COMPLETION].map(|file| read(folder, file));

        let elsewhere = r"D:\Sam's tools\DaisyBench-main";
        assert!(set_home(folder, elsewhere.as_ref()).unwrap());
        assert_eq!(home_in_guide(&read(folder, GUIDE)), Some(elsewhere));
        let moved = read(folder, COMPLETION);
        assert!(
            moved.contains(r#""D:/Sam's tools/DaisyBench-main""#),
            "{moved}"
        );
        let again = set_home(folder, elsewhere.as_ref()).unwrap();
        assert!(!again, "nothing left to do");

        // Notes of one's own stay, and everything comes back.
        let notes = "\r\n## Mine\r\nKeep it quiet.\r\n";
        std::fs::write(folder.join(GUIDE), read(folder, GUIDE) + notes).unwrap();
        assert!(update_home(folder).unwrap());
        assert_eq!(read(folder, GUIDE), guide + notes);
        assert_eq!(read(folder, COMPLETION), settings);
        assert!(!update_home(folder).unwrap());
    }

    /// Before the path had a line of its own, it was in several places.
    #[test]
    fn guides_of_the_first_version_are_corrected() {
        let dir = tempfile::tempdir().unwrap();
        let guide = |home: &str| {
            format!(
                "without hardware. DaisyBench is in\n`{home}`. Read its guide first:\n\
                 `{home}\\AGENTS.md`\nThe tools are in `{home}\\target\\release`."
            )
        };
        std::fs::write(dir.path().join(GUIDE), guide(r"C:\Users\Ann\DaisyBench")).unwrap();
        assert!(set_home(dir.path(), r"E:\bench".as_ref()).unwrap());
        assert_eq!(read(dir.path(), GUIDE), guide(r"E:\bench"));
    }

    /// Projects from before the user's folder was left out get rid of it.
    #[test]
    fn names_of_users_disappear() {
        let user = std::env::var("USERPROFILE").unwrap();
        let bench = Path::new(&user).join("Bench");
        assert_eq!(path_for_guide(&bench), r"%USERPROFILE%\Bench");
        assert_eq!(path_for_settings(&bench), "${env:USERPROFILE}/Bench");
        for other in [format!("{user}2\\Bench"), r"D:\Bench".to_owned(), user] {
            assert_eq!(path_for_guide(other.as_ref()), other);
        }
        let dir = tempfile::tempdir().unwrap();
        let guide = format!("DaisyBench is in\n`{}`\n", bench.display());
        std::fs::write(dir.path().join(GUIDE), guide).unwrap();
        assert!(set_home(dir.path(), &bench).unwrap());
        let guide = "DaisyBench is in\n`%USERPROFILE%\\Bench`\n";
        assert_eq!(read(dir.path(), GUIDE), guide);
    }

    #[test]
    fn other_guides_are_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        for text in [
            "mine",
            "DaisyBench is in the attic",
            "DaisyBench is in `a folder`",
        ] {
            std::fs::write(dir.path().join(GUIDE), text).unwrap();
            assert!(!update_home(dir.path()).unwrap());
            assert_eq!(read(dir.path(), GUIDE), text);
        }
        let files = NewProject::default().create(dir.path()).unwrap();
        assert!(!files.contains(&GUIDE), "{files:?}");
    }

    #[test]
    fn nothing_is_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("main.cpp"), "mine").unwrap();
        let error = NewProject::default().create(dir.path()).unwrap_err();
        assert!(error.contains("already contains main.cpp"), "{error}");
        assert!(!dir.path().join("board.json").exists());
        let error = NewProject::default().create(&dir.path().join("main.cpp"));
        assert!(error.unwrap_err().contains("is a file"));
    }

    #[test]
    fn names_have_to_suit_windows() {
        for name in ["my-synth", "Délai 2", ".hidden", "v1.2", "COM", "console"] {
            assert_eq!(name_problem(name), None, "{name}");
        }
        for name in [
            "", "  ", "a/b", "a\\b", "what?", "a:", "end.", "end ", "nul", "Com1", "aux.txt",
            "a\tb",
        ] {
            assert!(name_problem(name).is_some(), "{name:?}");
        }
    }
}
