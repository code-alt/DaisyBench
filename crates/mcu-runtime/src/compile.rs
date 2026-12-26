//! Compiles firmware into a DLL with the Visual C++ compiler.
//!
//! The shim and the vendored libraries take a while to build, so they are kept
//! as a static library that is rebuilt only when one of their files changes.

use std::ffi::OsString;
use std::fmt::{self, Write as _};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::{Duration, Instant, SystemTime};

use crate::project::Project;

const TARGET: &str = "x86_64-pc-windows-msvc";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const COMMON_FLAGS: &[&str] = &[
    "/nologo",
    "/c",
    "/MP",
    "/std:c++20",
    "/utf-8",
    "/O2",
    "/MT",
    "/EHsc",
    "/bigobj",
    "/D_USE_MATH_DEFINES",
    "/D_CRT_SECURE_NO_WARNINGS",
    "/DNOMINMAX",
    "/DDAISYBENCH=1",
    "/FIdaisybench_prelude.h",
    // Third-party headers are not the user's to fix.
    "/external:W0",
];

const USER_FLAGS: &[&str] = &[
    "/W3",
    // Mixing float and double constants is normal in embedded code.
    "/wd4244",
    "/wd4305",
    "/wd4267",
    // GCC accepts an `int main` that never returns.
    "/wd4716",
    "/Dmain=daisybench_main",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagnosticLevel {
    Warning,
    Error,
}

/// One message from the compiler or linker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub level: DiagnosticLevel,
    pub file: Option<PathBuf>,
    pub line: Option<u32>,
    pub message: String,
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(file) = &self.file {
            write!(f, "{}", file.display())?;
            if let Some(line) = self.line {
                write!(f, "({line})")?;
            }
            f.write_str(": ")?;
        }
        f.write_str(match self.level {
            DiagnosticLevel::Warning => "warning: ",
            DiagnosticLevel::Error => "error: ",
        })?;
        f.write_str(&self.message)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum BuildError {
    #[error(
        "Visual C++ was not found. Install Visual Studio or its Build Tools with \
         the \"Desktop development with C++\" workload."
    )]
    NoCompiler,
    #[error(
        "the firmware folder with the shim was not found; set DAISYBENCH_HOME to the repository"
    )]
    NoShim,
    #[error("{}", summarise(.0))]
    Failed(Vec<Diagnostic>),
    #[error("the compiler could not be run: {0}")]
    Io(#[from] io::Error),
}

impl BuildError {
    pub fn diagnostics(&self) -> &[Diagnostic] {
        match self {
            BuildError::Failed(diagnostics) => diagnostics,
            _ => &[],
        }
    }
}

fn summarise(diagnostics: &[Diagnostic]) -> String {
    let errors = diagnostics
        .iter()
        .filter(|d| d.level == DiagnosticLevel::Error);
    let mut text = String::from("the firmware does not compile");
    for error in errors {
        let _ = write!(text, "\n{error}");
    }
    text
}

/// A finished build. Its files are deleted when it is dropped.
#[derive(Debug)]
pub struct Build {
    directory: PathBuf,
    dll: PathBuf,
    pub warnings: Vec<Diagnostic>,
    pub duration: Duration,
}

impl Build {
    pub fn dll(&self) -> &Path {
        &self.dll
    }
}

impl Drop for Build {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

/// The compiler and everything firmware is linked with.
#[derive(Debug, Clone)]
pub struct Toolchain {
    compiler: PathBuf,
    librarian: PathBuf,
    env: Vec<(OsString, OsString)>,
    /// The repository's `firmware` folder.
    firmware: PathBuf,
    cache: PathBuf,
}

impl Toolchain {
    /// Locates Visual C++ and the shim.
    pub fn find() -> Result<Self, BuildError> {
        let home = find_home().ok_or(BuildError::NoShim)?;
        let find = |name| find_msvc_tools::find_tool(TARGET, name).ok_or(BuildError::NoCompiler);
        let compiler = find("cl.exe")?;
        let mut env: Vec<_> = compiler.env().into_iter().cloned().collect();
        // Messages in English, whatever the language of Visual Studio.
        env.push(("VSLANG".into(), "1033".into()));
        Ok(Self {
            librarian: compiler.path().with_file_name("lib.exe"),
            compiler: compiler.path().to_owned(),
            env,
            firmware: home.join("firmware"),
            cache: home.join("target").join("firmware"),
        })
    }

    /// Compiles and links a project.
    pub fn build(&self, project: &Project) -> Result<Build, BuildError> {
        static COUNTER: AtomicU32 = AtomicU32::new(0);

        let started = Instant::now();
        let shim = self.shim_library()?;
        self.remove_leftovers();
        let number = COUNTER.fetch_add(1, Relaxed);
        let directory = self.cache.join(format!(
            "{}-{}-{number}",
            project.name(),
            std::process::id()
        ));
        std::fs::create_dir_all(&directory)?;
        // From here on, dropping `build` cleans up, also after an error.
        let mut build = Build {
            dll: directory.join("firmware.dll"),
            directory,
            warnings: Vec::new(),
            duration: Duration::ZERO,
        };

        let mut flags: Vec<String> = USER_FLAGS.iter().map(|&f| f.to_owned()).collect();
        flags.extend(include_flags("/I", &project.include_dirs()));
        let defines = project.config().defines.iter();
        flags.extend(defines.map(|d| format!("/D{d}")));
        let compiled = self.compile(&build.directory, &flags, &project.sources())?;
        build.warnings = compiled.diagnostics;

        let mut link: Vec<String> = ["/nologo", "/LD", "/MT"].map(String::from).to_vec();
        link.extend(compiled.objects.iter().map(|o| text(o)));
        link.push(text(&shim));
        link.push(format!("/Fe{}", text(&build.dll)));
        link.push("/link".to_owned());
        link.push("/INCLUDE:daisybench_firmware".to_owned());
        let output = self.run(&self.compiler, &build.directory, "link", &link)?;
        if !output.success {
            return Err(BuildError::Failed(explain_link_errors(output.diagnostics)));
        }
        build.duration = started.elapsed();
        Ok(build)
    }

    /// Deletes builds of processes that ended without cleaning up.
    fn remove_leftovers(&self) {
        let hour_ago = SystemTime::now() - Duration::from_secs(3600);
        for entry in std::fs::read_dir(&self.cache)
            .into_iter()
            .flatten()
            .flatten()
        {
            let is_build = !entry.file_name().to_string_lossy().starts_with("shim");
            let modified = entry.metadata().and_then(|m| m.modified());
            if is_build && modified.is_ok_and(|time| time < hour_ago) {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }

    fn include_dirs(&self) -> [PathBuf; 1] {
        [self.firmware.join("shim/include")]
    }

    fn external_include_dirs(&self) -> [PathBuf; 3] {
        let third_party = self.firmware.join("third_party");
        [
            third_party.join("libDaisy/src"),
            third_party.join("DaisySP/Source"),
            third_party.join("DaisySP/Source/Utility"),
        ]
    }

    /// Path of the static library with the shim, libDaisy and DaisySP.
    fn shim_library(&self) -> Result<PathBuf, BuildError> {
        let mut files = source_files(&self.firmware.join("shim"))?;
        files.extend(source_files(&self.firmware.join("third_party"))?);
        files.sort();

        let mut hasher = DefaultHasher::new();
        COMMON_FLAGS.hash(&mut hasher);
        self.compiler.hash(&mut hasher);
        for file in &files {
            file.hash(&mut hasher);
            std::fs::read(file)?.hash(&mut hasher);
        }
        let name = format!("shim-{:016x}", hasher.finish());
        let library = self.cache.join(&name).join("shim.lib");
        if library.exists() {
            return Ok(library);
        }

        std::fs::create_dir_all(&self.cache)?;
        // Only one build at a time, across processes; the others then find it done.
        let lock = std::fs::File::create(self.cache.join("shim.lock"))?;
        lock.lock()?;
        if library.exists() {
            return Ok(library);
        }
        let directory = self.cache.join(format!("{name}.partial"));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory)?;
        let is_source = |file: &&PathBuf| {
            let extension = file.extension().and_then(|e| e.to_str());
            matches!(extension, Some("cpp" | "c"))
        };
        let sources: Vec<_> = files.iter().filter(is_source).cloned().collect();
        // /TP: the C files are referred to by their C++ names.
        let compiled = self.compile(&directory, &["/W0".into(), "/TP".into()], &sources)?;
        let mut arguments = vec!["/nologo".to_owned(), "/OUT:shim.lib".to_owned()];
        arguments.extend(compiled.objects.iter().map(|o| text(o)));
        let output = self.run(&self.librarian, &directory, "lib", &arguments)?;
        if !output.success {
            return Err(BuildError::Failed(output.diagnostics));
        }
        for object in &compiled.objects {
            let _ = std::fs::remove_file(object);
        }
        std::fs::rename(&directory, self.cache.join(&name))?;
        Ok(library)
    }

    fn compile(
        &self,
        directory: &Path,
        flags: &[String],
        sources: &[PathBuf],
    ) -> Result<Compiled, BuildError> {
        let mut compiled = Compiled::default();
        let mut failed = false;
        for (index, batch) in batches(sources).iter().enumerate() {
            let objects = directory.join(format!("obj{index}"));
            std::fs::create_dir_all(&objects)?;
            let mut arguments: Vec<String> = COMMON_FLAGS.iter().map(|&f| f.to_owned()).collect();
            arguments.extend(include_flags("/I", &self.include_dirs()));
            arguments.extend(include_flags("/external:I", &self.external_include_dirs()));
            arguments.extend_from_slice(flags);
            // The compiler wants the trailing separator to recognise a folder.
            arguments.push(format!("/Fo{}\\", text(&objects)));
            arguments.extend(batch.iter().map(|s| text(s)));
            let output = self.run(&self.compiler, directory, "compile", &arguments)?;
            failed |= !output.success;
            compiled.diagnostics.extend(output.diagnostics);
            compiled.objects.extend(batch.iter().map(|source| {
                let name = source.file_stem().unwrap_or_default();
                objects.join(name).with_added_extension("obj")
            }));
        }
        if failed {
            return Err(BuildError::Failed(compiled.diagnostics));
        }
        Ok(compiled)
    }

    fn run(
        &self,
        program: &Path,
        directory: &Path,
        step: &str,
        arguments: &[String],
    ) -> io::Result<ToolOutput> {
        // A response file avoids the length limit of command lines. UTF-16 with a
        // byte order mark is the one encoding that works for any path.
        let response = directory.join(format!("{step}.rsp"));
        let mut contents = vec![0xff, 0xfe];
        for argument in arguments {
            let line = format!("{}\r\n", quote(argument));
            contents.extend(line.encode_utf16().flat_map(u16::to_le_bytes));
        }
        std::fs::write(&response, contents)?;

        let output = Command::new(program)
            .arg(format!("@{}", text(&response)))
            .current_dir(directory)
            .envs(self.env.iter().cloned())
            .creation_flags(CREATE_NO_WINDOW)
            .output()?;
        let messages = String::from_utf8_lossy(&output.stdout);
        let mut diagnostics = parse_diagnostics(&messages);
        if !output.status.success() && diagnostics.is_empty() {
            diagnostics.push(Diagnostic {
                level: DiagnosticLevel::Error,
                file: None,
                line: None,
                message: format!("{} failed:\n{}", program.display(), messages.trim()),
            });
        }
        Ok(ToolOutput {
            success: output.status.success(),
            diagnostics,
        })
    }
}

#[derive(Default)]
struct Compiled {
    objects: Vec<PathBuf>,
    diagnostics: Vec<Diagnostic>,
}

struct ToolOutput {
    success: bool,
    diagnostics: Vec<Diagnostic>,
}

/// The repository: named by `DAISYBENCH_HOME`, or around the program, the
/// current folder or the place this crate was built.
fn find_home() -> Option<PathBuf> {
    let is_home = |dir: &Path| dir.join("firmware/shim/include/daisybench_abi.h").is_file();
    if let Some(home) = std::env::var_os("DAISYBENCH_HOME") {
        let home = std::path::absolute(home).ok()?;
        return is_home(&home).then_some(home);
    }
    let starts = [
        std::env::current_exe().ok(),
        std::env::current_dir().ok(),
        Some(PathBuf::from(env!("CARGO_MANIFEST_DIR"))),
    ];
    let mut candidates = starts.iter().flatten().flat_map(|start| start.ancestors());
    candidates.find(|dir| is_home(dir)).map(Path::to_owned)
}

/// Splits sources so that no two in a batch would write the same object file.
fn batches(sources: &[PathBuf]) -> Vec<Vec<PathBuf>> {
    let mut batches: Vec<Vec<PathBuf>> = Vec::new();
    let stem = |path: &PathBuf| path.file_stem().map(|s| s.to_ascii_lowercase());
    for source in sources {
        let free = batches
            .iter_mut()
            .find(|batch| batch.iter().all(|other| stem(other) != stem(source)));
        match free {
            Some(batch) => batch.push(source.clone()),
            None => batches.push(vec![source.clone()]),
        }
    }
    batches
}

fn source_files(directory: &Path) -> io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(directory)? {
        let path = entry?.path();
        if path.is_dir() {
            files.extend(source_files(&path)?);
        } else if let Some("cpp" | "c" | "h" | "hpp" | "inc") =
            path.extension().and_then(|e| e.to_str())
        {
            files.push(path);
        }
    }
    Ok(files)
}

fn include_flags(flag: &str, directories: &[PathBuf]) -> Vec<String> {
    let flags = directories.iter().map(|d| format!("{flag}{}", text(d)));
    flags.collect()
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Quotes an argument for a response file. Backslashes only need care in front
/// of the closing quote.
fn quote(argument: &str) -> String {
    let argument = argument.replace('"', "\\\"");
    let trailing = argument.len() - argument.trim_end_matches('\\').len();
    format!("\"{argument}{}\"", "\\".repeat(trailing))
}

/// Understands `file(line): error C1234: text` and `source : error LNK1234: text`.
fn parse_diagnostics(output: &str) -> Vec<Diagnostic> {
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    for line in output.lines() {
        let line = line.trim_end();
        let levels = [
            ("fatal error ", DiagnosticLevel::Error),
            ("error ", DiagnosticLevel::Error),
            ("warning ", DiagnosticLevel::Warning),
        ];
        let found = levels.iter().find_map(|&(word, level)| {
            let start = line.find(&format!(": {word}"))?;
            let (place, rest) = line.split_at(start);
            let rest = &rest[2 + word.len()..];
            // The code, such as C2065, tells real messages from similar text.
            let (code, message) = rest.split_once(": ")?;
            let is_code = code.starts_with(|c: char| c.is_ascii_uppercase())
                && code.ends_with(|c: char| c.is_ascii_digit());
            is_code.then_some((level, place.trim_end(), code, message))
        });
        let Some((level, place, code, message)) = found else {
            continue;
        };
        let (file, line) = match place.strip_suffix(')').and_then(|p| p.rsplit_once('(')) {
            Some((file, position)) => {
                let line = position.split(',').next().and_then(|l| l.parse().ok());
                (Some(PathBuf::from(file)), line)
            }
            None => (None, None),
        };
        let diagnostic = Diagnostic {
            level,
            file,
            line,
            message: format!("{message} [{code}]"),
        };
        // Headers repeat their messages for every file that includes them.
        if !diagnostics.contains(&diagnostic) {
            diagnostics.push(diagnostic);
        }
    }
    diagnostics
}

/// Adds a plain explanation to the linker errors people actually run into.
fn explain_link_errors(mut diagnostics: Vec<Diagnostic>) -> Vec<Diagnostic> {
    for diagnostic in &mut diagnostics {
        let message = &mut diagnostic.message;
        if message.contains("daisybench_main") {
            *message = "the firmware has no main() function".to_owned();
        } else if message.contains("[LNK2019]") || message.contains("[LNK2001]") {
            message.push_str(
                "\n  Either a function is declared but never defined, or this part of \
                 libDaisy is not available on the desktop.",
            );
        }
    }
    diagnostics
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn understands_compiler_messages() {
        let output = "main.cpp\r\n\
            C:\\my code\\main.cpp(12): error C2065: 'x': undeclared identifier\r\n\
            C:\\my code\\dsp (1).h(3,7): warning C4101: 'y': unreferenced local variable\r\n\
            C:\\my code\\main.cpp(1): fatal error C1083: Cannot open include file: 'a.h': No such file\r\n\
            Generating Code...\r\n";
        let found = parse_diagnostics(output);
        assert_eq!(found.len(), 3);
        assert_eq!(
            found[0].file.as_deref(),
            Some(Path::new("C:\\my code\\main.cpp"))
        );
        assert_eq!(found[0].line, Some(12));
        assert_eq!(found[0].message, "'x': undeclared identifier [C2065]");
        assert_eq!(
            found[1].file.as_deref(),
            Some(Path::new("C:\\my code\\dsp (1).h"))
        );
        assert_eq!(
            (found[1].level, found[1].line),
            (DiagnosticLevel::Warning, Some(3))
        );
        assert_eq!(found[2].level, DiagnosticLevel::Error);
        assert!(found[2].message.contains("'a.h'"));
    }

    #[test]
    fn understands_linker_messages() {
        let output = "main.obj : error LNK2019: unresolved external symbol \"int daisybench_main(void)\" referenced\r\n\
            fw.dll : fatal error LNK1120: 1 unresolved externals\r\n";
        let found = explain_link_errors(parse_diagnostics(output));
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].file, None);
        assert_eq!(found[0].message, "the firmware has no main() function");
    }

    #[test]
    fn repeated_messages_are_shown_once() {
        let line = "a.h(1): warning C4101: 'y': unreferenced\n";
        assert_eq!(parse_diagnostics(&line.repeat(3)).len(), 1);
    }

    #[test]
    fn sources_with_equal_names_go_to_separate_batches() {
        let sources = ["a/main.cpp", "a/dsp.cpp", "b/MAIN.cpp"].map(PathBuf::from);
        let batches = batches(&sources);
        assert_eq!(batches.len(), 2);
        assert_eq!(batches[0], sources[..2]);
        assert_eq!(batches[1], sources[2..]);
    }

    #[test]
    fn quotes_paths_and_defines() {
        assert_eq!(quote(r"/IC:\my code"), r#""/IC:\my code""#);
        assert_eq!(quote(r"/FoC:\obj\"), r#""/FoC:\obj\\""#);
        assert_eq!(quote(r#"/DNAME="x""#), r#""/DNAME=\"x\"""#);
    }
}
