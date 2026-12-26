//! Opens files in the user's programs. DaisyBench has no text editor of its own.

use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::ptr::{null, null_mut};

use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::UI::Shell::{
    ASSOCF_INIT_IGNOREUNKNOWN, ASSOCSTR, ASSOCSTR_EXECUTABLE, ASSOCSTR_FRIENDLYAPPNAME,
    AssocIsDangerous, AssocQueryStringW, FOLDERID_Documents, SE_ERR_NOASSOC, SHGetKnownFolderPath,
    ShellExecuteW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::files::key;

/// Something to start.
#[derive(Debug, Clone, PartialEq)]
pub enum Launch {
    Program {
        program: PathBuf,
        arguments: Vec<OsString>,
    },
    /// With the program that Windows uses for files like this.
    Windows(PathBuf),
    /// Lets the user choose the program.
    Ask(PathBuf),
    /// Selects a file, or opens a folder, in the Windows Explorer.
    Explorer(PathBuf),
}

impl Launch {
    pub fn start(&self) -> Result<(), String> {
        match self {
            Self::Program { program, arguments } => Command::new(program)
                .args(arguments)
                // Set by editors for their own terminals. It turns those based
                // on VS Code into something else.
                .env_remove("ELECTRON_RUN_AS_NODE")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map(drop)
                .map_err(|e| format!("cannot start {}: {e}", program.display())),
            Self::Windows(path) => match shell_execute("open", path) {
                SE_ERR_NOASSOC => Self::Ask(path.clone()).start(),
                result => opened(path, result),
            },
            Self::Ask(path) => opened(path, shell_execute("openas", path)),
            Self::Explorer(path) => {
                let mut explorer = Command::new("explorer");
                if path.is_dir() {
                    explorer.arg(path);
                } else {
                    // It does not understand the usual way of quoting.
                    explorer.raw_arg(format!("/select,\"{}\"", path.display()));
                }
                let result = explorer.spawn().map(drop);
                result.map_err(|e| format!("cannot start the Explorer: {e}"))
            }
        }
    }
}

fn opened(path: &Path, result: u32) -> Result<(), String> {
    // Larger numbers mean success.
    if result > 32 {
        Ok(())
    } else {
        Err(format!(
            "Windows cannot open {} (error {result})",
            path.display()
        ))
    }
}

fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

fn shell_execute(verb: &str, path: &Path) -> u32 {
    let (verb, path) = (wide(verb), wide(path));
    // SAFETY: the texts end in zero, and the other pointers may be null.
    let result = unsafe {
        ShellExecuteW(
            null_mut(),
            verb.as_ptr(),
            path.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    };
    result as usize as u32
}

/// A program for source code.
#[derive(Debug, Clone, PartialEq)]
pub struct Editor {
    pub name: String,
    pub program: PathBuf,
}

/// How an editor wants to be told what to open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Style {
    /// VS Code and its relatives.
    Code,
    /// `folder file:line`
    Colon,
    NotepadPlusPlus,
    VisualStudio,
    Other,
}

impl Editor {
    fn new(program: PathBuf) -> Self {
        let name = program.file_stem().unwrap_or(program.as_os_str());
        let name = name.to_string_lossy().into_owned();
        let known = KNOWN.iter().find(|(_, _, file)| {
            let file = Path::new(file).file_name();
            file.is_some_and(|f| Some(f) == program.file_name())
        });
        let name = known.map_or(name, |(title, ..)| (*title).to_owned());
        Self { name, program }
    }

    fn style(&self) -> Style {
        let stem = self.program.file_stem().unwrap_or_default();
        match stem.to_string_lossy().to_ascii_lowercase().as_str() {
            "code" | "code - insiders" | "cursor" | "windsurf" | "vscodium" => Style::Code,
            "zed" | "sublime_text" => Style::Colon,
            "notepad++" => Style::NotepadPlusPlus,
            "devenv" => Style::VisualStudio,
            _ => Style::Other,
        }
    }

    /// Whether it can show a whole project.
    pub fn opens_folders(&self) -> bool {
        matches!(
            self.style(),
            Style::Code | Style::Colon | Style::VisualStudio
        )
    }

    fn start(&self, arguments: Vec<OsString>) -> Launch {
        Launch::Program {
            program: self.program.clone(),
            arguments,
        }
    }

    pub fn open_folder(&self, folder: &Path) -> Launch {
        self.start(vec![folder.into()])
    }

    /// Opens a file, together with the project it belongs to if possible.
    pub fn open_file(&self, file: &Path, project: Option<&Path>, line: Option<u32>) -> Launch {
        // Programs from the Microsoft Store can only be started by Windows.
        let from_store = |part: std::path::Component| part.as_os_str() == "WindowsApps";
        if self.program.components().any(from_store) {
            return Launch::Windows(file.to_owned());
        }
        let with_line = |line: u32| {
            let mut text = file.as_os_str().to_owned();
            text.push(format!(":{line}"));
            text
        };
        let project = project.map(|p| p.as_os_str().to_owned());
        let mut arguments: Vec<OsString> = Vec::new();
        match (self.style(), line) {
            (Style::Code, Some(line)) => {
                arguments.extend(project);
                arguments.extend(["--goto".into(), with_line(line)]);
            }
            (Style::Colon, Some(line)) => {
                arguments.extend(project);
                arguments.push(with_line(line));
            }
            (Style::Code | Style::Colon, None) => {
                arguments.extend(project);
                arguments.push(file.into());
            }
            (Style::NotepadPlusPlus, Some(line)) => {
                arguments.extend([format!("-n{line}").into(), file.into()]);
            }
            // In the window that is already open.
            (Style::VisualStudio, _) => arguments.extend(["/Edit".into(), file.into()]),
            (Style::NotepadPlusPlus | Style::Other, _) => arguments.push(file.into()),
        }
        self.start(arguments)
    }
}

/// Name, folder and program. The folder is given by an environment variable.
const KNOWN: [(&str, &str, &str); 12] = [
    (
        "Visual Studio Code",
        "LOCALAPPDATA",
        r"Programs\Microsoft VS Code\Code.exe",
    ),
    (
        "Visual Studio Code",
        "ProgramFiles",
        r"Microsoft VS Code\Code.exe",
    ),
    (
        "Visual Studio Code Insiders",
        "LOCALAPPDATA",
        r"Programs\Microsoft VS Code Insiders\Code - Insiders.exe",
    ),
    ("Cursor", "LOCALAPPDATA", r"Programs\cursor\Cursor.exe"),
    ("Cursor", "ProgramFiles", r"cursor\Cursor.exe"),
    (
        "Windsurf",
        "LOCALAPPDATA",
        r"Programs\Windsurf\Windsurf.exe",
    ),
    (
        "VSCodium",
        "LOCALAPPDATA",
        r"Programs\VSCodium\VSCodium.exe",
    ),
    ("VSCodium", "ProgramFiles", r"VSCodium\VSCodium.exe"),
    ("Zed", "LOCALAPPDATA", r"Programs\Zed\Zed.exe"),
    (
        "Sublime Text",
        "ProgramFiles",
        r"Sublime Text\sublime_text.exe",
    ),
    ("Notepad++", "ProgramFiles", r"Notepad++\notepad++.exe"),
    ("Notepad++", "ProgramFiles(x86)", r"Notepad++\notepad++.exe"),
];

/// The editors on this computer.
#[derive(Debug, Clone, Default)]
pub struct Editors {
    /// What Windows opens C++ files with.
    default: Option<Editor>,
    installed: Vec<Editor>,
}

impl Editors {
    pub fn find() -> Self {
        let installed = KNOWN.iter().filter_map(|(name, folder, file)| {
            let program = Path::new(&std::env::var_os(folder)?).join(file);
            let name = (*name).to_owned();
            program.is_file().then_some(Editor { name, program })
        });
        Self {
            default: associated(".cpp"),
            installed: installed.collect(),
        }
    }

    /// All that can be chosen. The default is the first, if there is one.
    pub fn all(&self) -> impl Iterator<Item = &Editor> {
        let default = self.default.as_ref().map(|d| key(&d.program));
        let others = self.installed.iter();
        let others = others.filter(move |e| Some(key(&e.program)) != default);
        self.default.iter().chain(others)
    }

    /// The one to use, which is the default unless the user has chosen.
    pub fn choose(&self, wish: Option<&Path>) -> Option<Editor> {
        if let Some(program) = wish.filter(|p| p.is_file()) {
            let known = self.all().find(|e| e.program == program);
            return Some(known.map_or_else(|| Editor::new(program.to_owned()), Clone::clone));
        }
        self.all().next().cloned()
    }
}

fn associated(extension: &str) -> Option<Editor> {
    let program = PathBuf::from(association(extension, ASSOCSTR_EXECUTABLE)?);
    if !program.is_file() {
        return None;
    }
    let name = association(extension, ASSOCSTR_FRIENDLYAPPNAME);
    let name = name.map(|n| n.to_string_lossy().into_owned());
    let mut editor = Editor::new(program);
    editor.name = name.filter(|n| !n.is_empty()).unwrap_or(editor.name);
    Some(editor)
}

fn association(extension: &str, what: ASSOCSTR) -> Option<OsString> {
    let (extension, verb) = (wide(extension), wide("open"));
    let mut text = [0_u16; 1024];
    let mut length = text.len() as u32;
    // SAFETY: the texts end in zero, and `length` is the size of the buffer.
    let result = unsafe {
        AssocQueryStringW(
            // Otherwise the answer is the program that asks which one to use.
            ASSOCF_INIT_IGNOREUNKNOWN,
            what,
            extension.as_ptr(),
            verb.as_ptr(),
            text.as_mut_ptr(),
            &mut length,
        )
    };
    let end = text.iter().position(|&c| c == 0)?;
    (result == 0 && end > 0).then(|| OsString::from_wide(&text[..end]))
}

/// Whether opening a file like this runs it.
fn is_program(path: &Path) -> bool {
    const ALSO: [&str; 6] = ["py", "pyw", "rb", "pl", "sh", "jar"];
    let Some(extension) = path.extension() else {
        return false;
    };
    let mut with_dot = OsString::from(".");
    with_dot.push(extension);
    // SAFETY: the text ends in zero.
    ALSO.iter().any(|e| extension.eq_ignore_ascii_case(e))
        || unsafe { AssocIsDangerous(wide(with_dot).as_ptr()) } != 0
}

/// Whether a file belongs in a text editor.
fn is_text(path: &Path) -> bool {
    const EXTENSIONS: [&str; 45] = [
        "bat",
        "c",
        "cc",
        "cfg",
        "cmake",
        "cmd",
        "conf",
        "cpp",
        "csv",
        "cxx",
        "dsp",
        "editorconfig",
        "h",
        "hh",
        "hpp",
        "hxx",
        "inc",
        "ini",
        "inl",
        "ino",
        "ipp",
        "js",
        "json",
        "jsonc",
        "ld",
        "lds",
        "log",
        "lua",
        "md",
        "mk",
        "net",
        "ps1",
        "py",
        "rb",
        "rs",
        "rst",
        "s",
        "sh",
        "svd",
        "toml",
        "ts",
        "txt",
        "xml",
        "yaml",
        "yml",
    ];
    // Such as `Makefile`, `LICENSE` and `.gitignore`.
    path.extension()
        .is_none_or(|x| EXTENSIONS.iter().any(|e| x.eq_ignore_ascii_case(e)))
}

/// How to open a file of a project: source code and other text in the editor,
/// and everything else as Windows does. Nothing gets run.
pub fn open(
    file: &Path,
    project: Option<&Path>,
    line: Option<u32>,
    editor: Option<&Editor>,
) -> Launch {
    match editor {
        Some(editor) if is_text(file) => editor.open_file(file, project, line),
        _ if !is_program(file) => Launch::Windows(file.to_owned()),
        _ if is_text(file) => Launch::Ask(file.to_owned()),
        _ => Launch::Explorer(file.to_owned()),
    }
}

/// The user's folder for documents, wherever it has been moved to.
pub fn documents() -> Option<PathBuf> {
    let mut text = null_mut();
    // SAFETY: `text` is set to a text that ends in zero, which has to be freed
    // even after a failure.
    unsafe {
        let result = SHGetKnownFolderPath(&FOLDERID_Documents, 0, null_mut(), &mut text);
        let path = (result == 0 && !text.is_null()).then(|| {
            let length = (0..).take_while(|&i| *text.add(i) != 0).count();
            PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(
                text, length,
            )))
        });
        CoTaskMemFree(text.cast());
        path
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor(program: &str) -> Editor {
        Editor::new(program.into())
    }

    fn arguments(launch: Launch) -> Vec<String> {
        let Launch::Program { arguments, .. } = launch else {
            panic!("{launch:?}");
        };
        let arguments = arguments.into_iter();
        arguments.map(|a| a.into_string().unwrap()).collect()
    }

    #[test]
    fn every_editor_is_told_in_its_own_way() {
        let (file, project) = (
            Path::new(r"C:\my synth\main.cpp"),
            Path::new(r"C:\my synth"),
        );
        for (program, plain, at_line) in [
            (
                r"C:\Code.exe",
                &[r"C:\my synth", r"C:\my synth\main.cpp"][..],
                &[r"C:\my synth", "--goto", r"C:\my synth\main.cpp:7"][..],
            ),
            (
                r"C:\Zed.exe",
                &[r"C:\my synth", r"C:\my synth\main.cpp"],
                &[r"C:\my synth", r"C:\my synth\main.cpp:7"],
            ),
            (
                r"C:\notepad++.exe",
                &[r"C:\my synth\main.cpp"],
                &["-n7", r"C:\my synth\main.cpp"],
            ),
            (
                r"C:\devenv.exe",
                &["/Edit", r"C:\my synth\main.cpp"],
                &["/Edit", r"C:\my synth\main.cpp"],
            ),
            (
                r"C:\other.exe",
                &[r"C:\my synth\main.cpp"],
                &[r"C:\my synth\main.cpp"],
            ),
        ] {
            let editor = editor(program);
            let launch = |line| arguments(open(file, Some(project), line, Some(&editor)));
            assert_eq!(launch(None), plain, "{program}");
            assert_eq!(launch(Some(7)), at_line, "{program}");
        }
        assert_eq!(editor(r"C:\Code.exe").name, "Visual Studio Code");
        assert_eq!(editor(r"C:\other.exe").name, "other");
        assert!(editor(r"C:\Cursor.exe").opens_folders());
        assert!(!editor(r"C:\other.exe").opens_folders());
    }

    #[test]
    fn text_goes_to_the_editor_and_nothing_is_run() {
        let code = editor(r"C:\Code.exe");
        let launch = |file: &str, editor| open(Path::new(file), None, None, editor);
        for file in ["Makefile", ".gitignore", "board.json", "A.CPP", "x.h"] {
            assert_eq!(arguments(launch(file, Some(&code))), [file]);
            assert_eq!(launch(file, None), Launch::Windows(file.into()));
        }
        // Scripts can be edited, but do not start.
        for file in ["flash.bat", "make.py", "do.ps1"] {
            assert_eq!(arguments(launch(file, Some(&code))), [file]);
            assert_eq!(launch(file, None), Launch::Ask(file.into()));
        }
        for file in ["setup.exe", "a.lnk", "b.msi", "c.scr"] {
            for editor in [Some(&code), None] {
                assert_eq!(launch(file, editor), Launch::Explorer(file.into()));
            }
        }
        for file in ["out.wav", "board.png", "schematic.pdf"] {
            assert_eq!(launch(file, Some(&code)), Launch::Windows(file.into()));
        }
    }

    #[test]
    fn programs_from_the_store_are_left_to_windows() {
        let notepad = editor(r"C:\Program Files\WindowsApps\Notepad_1\Notepad.exe");
        let launch = notepad.open_file(Path::new("a.txt"), None, None);
        assert_eq!(launch, Launch::Windows("a.txt".into()));
    }

    #[test]
    fn a_choice_wins_over_the_default() {
        let editors = Editors {
            default: Some(editor(r"C:\default.exe")),
            installed: vec![editor(r"C:\default.exe"), editor(r"C:\Zed.exe")],
        };
        let names: Vec<_> = editors.all().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["default", "Zed"]);
        assert_eq!(editors.choose(None).unwrap().name, "default");
        // One that has been uninstalled does not count.
        let gone = Path::new(r"C:\gone.exe");
        assert_eq!(editors.choose(Some(gone)).unwrap().name, "default");
        let this = std::env::current_exe().unwrap();
        assert_eq!(editors.choose(Some(&this)).unwrap().program, this);
        assert_eq!(Editors::default().choose(None), None);
    }

    #[test]
    fn windows_answers() {
        let editors = Editors::find();
        assert!(editors.all().all(|e| e.program.is_file()));
        assert!(documents().unwrap().is_dir());
        assert_eq!(association(".no-such-type", ASSOCSTR_EXECUTABLE), None);
    }
}
