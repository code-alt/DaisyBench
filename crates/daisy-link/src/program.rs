//! Builds a project into a program for a real Daisy.
//!
//! The project's own Makefile decides what is built and how, so that `make` on the
//! command line gives the same program. Only the places of libDaisy and DaisySP are
//! replaced, and the optional parts of them that the code needs are switched on.
//! Projects without a Makefile get one that nobody sees.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use mcu_runtime::{Diagnostic, DiagnosticLevel, Extras, Project};

use crate::kit::{Kit, plain, temporary};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Where programs start that need no bootloader.
pub const FLASH: u32 = 0x0800_0000;

/// How much of one kind of memory a program takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Region {
    pub name: String,
    pub used: u64,
    pub size: u64,
}

impl Region {
    /// What people call it.
    pub fn title(&self) -> &str {
        match self.name.as_str() {
            "FLASH" => "Flash",
            "SRAM" => "RAM",
            "DTCMRAM" => "Fast RAM (DTCM)",
            "ITCMRAM" => "Fast RAM for code",
            "RAM_D2_DMA" => "RAM for DMA",
            "RAM_D2" => "RAM (D2)",
            "RAM_D3" => "RAM (D3)",
            "BACKUP_SRAM" => "Backup RAM",
            "SDRAM" => "SDRAM",
            "QSPIFLASH" => "Flash (external)",
            name => name,
        }
    }
}

/// A finished program.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Program {
    pub name: String,
    /// The file with it.
    pub path: PathBuf,
    pub data: Vec<u8>,
    /// Where on the Daisy it belongs.
    pub address: u32,
    pub memory: Vec<Region>,
    pub warnings: Vec<Diagnostic>,
}

/// Why there is no program.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Failure {
    pub message: String,
    pub diagnostics: Vec<Diagnostic>,
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        let diagnostics = Vec::new();
        Self {
            message,
            diagnostics,
        }
    }
}

/// How a program is going to be built, before that happens.
struct Plan<'a> {
    kit: &'a Kit,
    project: &'a Project,
    /// The kit and the project, by names that the tools understand.
    plain_kit: PathBuf,
    plain_folder: PathBuf,
    /// Where make is run, with the Makefile.
    work: PathBuf,
    temporary: PathBuf,
}

/// Builds a project. This takes a few seconds the first time.
pub fn build(kit: &Kit, project: &Project) -> Result<Program, Failure> {
    let folder = project.directory();
    let plain_folder = plain(folder)?;
    let temporary = temporary()?;
    let has_makefile = project.single_file().is_none() && folder.join("Makefile").is_file();
    let work = if has_makefile {
        plain_folder.clone()
    } else {
        let mut hasher = DefaultHasher::new();
        (folder, project.name()).hash(&mut hasher);
        temporary.join(format!("{:016x}", hasher.finish()))
    };
    let plan = Plan {
        kit,
        project,
        plain_kit: plain(kit.folder())?,
        plain_folder,
        work,
        temporary,
    };
    if !has_makefile {
        plan.write_makefile()?;
    }
    plan.make()
}

/// Program for `Blink`, which shows that a Daisy works.
pub fn build_blink(kit: &Kit) -> Result<Program, Failure> {
    let folder = temporary()?.join("blink");
    let main = folder.join("main.cpp");
    write_if_different(&main, include_str!("blink.cpp"))?;
    let project = Project::open(&folder).map_err(|e| e.to_string())?;
    build(kit, &project)
}

/// Keeps the file's time if nothing is new, for make.
fn write_if_different(path: &Path, text: &str) -> Result<(), String> {
    let result = match std::fs::read_to_string(path) {
        Ok(old) if old == text => Ok(()),
        _ => std::fs::create_dir_all(path.parent().unwrap_or(path))
            .and_then(|()| std::fs::write(path, text)),
    };
    result.map_err(|e| format!("cannot write {}: {e}", path.display()))
}

fn slashes(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

impl Plan<'_> {
    fn write_makefile(&self) -> Result<(), String> {
        let sources = self.project.sources();
        let mut names = String::new();
        for source in &sources {
            let relative = source.strip_prefix(self.project.directory());
            let path = self.plain_folder.join(relative.unwrap_or(source));
            let _ = write!(names, " \\\n  {}", slashes(&path));
        }
        // The names become names of files.
        let is_plain = |c: char| c.is_ascii_alphanumeric() || "_-".contains(c);
        let name = self.project.name();
        let name: String = name.chars().filter(|c| is_plain(*c)).collect();
        let name = if name.is_empty() { "program" } else { &name };
        let text = format!(
            "TARGET = {name}\nCPP_SOURCES ={names}\n\
             CPP_STANDARD = -std=gnu++20 -Wno-volatile\n\
             SYSTEM_FILES_DIR = $(LIBDAISY_DIR)/core\n\
             include $(SYSTEM_FILES_DIR)/Makefile\n"
        );
        write_if_different(&self.work.join("Makefile"), &text)
    }

    /// What DaisyBench adds to the project's Makefile.
    fn extra(&self) -> String {
        let mut text = String::new();
        let folders = self.project.include_dirs();
        for folder in folders {
            // Its own folder, too: the Makefile may be somewhere else.
            let plain = plain(&folder).unwrap_or(folder);
            let _ = writeln!(text, "C_INCLUDES += -I{}", slashes(&plain));
        }
        for define in &self.project.config().defines {
            let define = define.replace('$', "$$").replace('\'', "");
            let _ = writeln!(text, "C_DEFS += '-D{define}'");
        }
        text += "$(info daisybench-program $(BUILD_DIR)/$(TARGET).bin)\n\
                 $(info daisybench-address $(FLASH_ADDRESS))\n\
                 $(info daisybench-sources $(CPP_SOURCES))\n";
        text
    }

    /// Switches for the Makefile of libDaisy, which it reads before `extra`.
    fn options(&self) -> Vec<&'static str> {
        let extras = Extras::of(self.project);
        let mut options = Vec::new();
        if extras.lgpl {
            options.push("USE_DAISYSP_LGPL=1");
        }
        // Older projects list the files of FatFs themselves.
        let has_fatfs = |text: String| {
            let mut lines = text.lines().map(|line| line.split('#').next());
            lines.any(|line| line.is_some_and(|l| l.contains("FATFS")))
        };
        if extras.fatfs && !self.project.makefile().is_some_and(has_fatfs) {
            options.push("USE_FATFS=1");
        }
        options
    }

    fn make(&self) -> Result<Program, Failure> {
        let extra = self.extra();
        let options = self.options();
        let mut hasher = DefaultHasher::new();
        (&extra, &self.work).hash(&mut hasher);
        let extra_file = self.temporary.join(format!("{:016x}.mk", hasher.finish()));
        write_if_different(&extra_file, &extra)?;
        options.hash(&mut hasher);

        // Everything is built again when something changes that make does not know of.
        let stamp = format!("{} {:016x}", self.kit.version(), hasher.finish());
        let notes = self.work.join("build").join("daisybench.txt");
        let old = std::fs::read_to_string(&notes).unwrap_or_default();
        let (old_stamp, old_notes) = old.split_once('\n').unwrap_or_default();
        let is_new = old_stamp != stamp;
        let files = self.files();
        if is_new {
            self.remove_objects(None)?;
        } else {
            self.remove_outdated(&parse_files(old_notes), &files)?;
        }
        let mut note = format!("{stamp}\n");
        for (path, version) in &files {
            let _ = writeln!(note, "file {version:016x} {path}");
        }
        // Written now, because objects that are made from here on belong to these files,
        // even if others do not compile.
        let mut memory = match is_new {
            true => Vec::new(),
            false => parse_memory(old_notes),
        };
        write_if_different(&notes, &(note.clone() + &describe_memory(&memory)))?;

        let kit = &self.plain_kit;
        let system = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        let folders = [
            kit.join("gcc\\bin"),
            kit.join("bin"),
            Path::new(&system).join("System32"),
        ];
        let path = std::env::join_paths(folders).map_err(|e| e.to_string())?;
        let jobs = std::thread::available_parallelism().map_or(4, usize::from);
        let mut command = Command::new(self.kit.folder().join("bin/make.exe"));
        command
            .current_dir(&self.work)
            // Only what goes wrong is of interest, and it must not get mixed up.
            .args(["-O", "-s", "--no-print-directory", &format!("-j{jobs}")])
            .args(["-f", "Makefile", "-f", &slashes(&extra_file)])
            .arg(format!("LIBDAISY_DIR={}", slashes(&kit.join("libDaisy"))))
            .arg(format!("DAISYSP_DIR={}", slashes(&kit.join("DaisySP"))))
            .args(options)
            .env("PATH", path)
            .env("TMP", &self.temporary)
            .env("TEMP", &self.temporary)
            // The messages are read, so they have to be in English.
            .env("LC_ALL", "C")
            .creation_flags(CREATE_NO_WINDOW);
        for name in [
            "MAKEFLAGS",
            "MFLAGS",
            "MAKELEVEL",
            "MAKEFILES",
            "GCC_PATH",
            "GCC_EXEC_PREFIX",
            "COMPILER_PATH",
            "LIBRARY_PATH",
            "CPATH",
            "C_INCLUDE_PATH",
            "CPLUS_INCLUDE_PATH",
        ] {
            command.env_remove(name);
        }
        let output = command
            .output()
            .map_err(|e| format!("make could not be run: {e}"))?;
        let [out, err] =
            [output.stdout, output.stderr].map(|text| String::from_utf8_lossy(&text).into_owned());

        let mut diagnostics = parse_messages(&err);
        diagnostics.extend(parse_messages(&out));
        for diagnostic in &mut diagnostics {
            if let Some(file) = &mut diagnostic.file {
                *file = self.real(file);
            }
        }
        if !output.status.success() {
            return Err(self.explain(diagnostics, &out, &err));
        }

        let line = |what: &str| {
            let mut lines = out.lines();
            let value = lines.find_map(|line| line.strip_prefix(what));
            value.map(str::trim).unwrap_or_default().to_owned()
        };
        let path = line("daisybench-program ");
        let address = line("daisybench-address ");
        let address = u32::from_str_radix(address.trim_start_matches("0x"), 16);
        let address = address.map_err(|_| "the Makefile gives no address".to_owned())?;
        let path = self.work.join(path);
        let data = std::fs::read(&path)
            .map_err(|e| format!("make did not write {}: {e}", path.display()))?;
        // If nothing had to be linked, the old one is right.
        let linked = parse_memory(&out);
        if !linked.is_empty() {
            memory = linked;
        }
        write_if_different(&notes, &(note + &describe_memory(&memory)))?;
        Ok(Program {
            name: self.project.name(),
            path: self.real(&path),
            data,
            address,
            memory,
            warnings: diagnostics,
        })
    }

    /// The files that the program is made from, each with a number that changes when it
    /// is written.
    fn files(&self) -> BTreeMap<String, u64> {
        let mut files = self.project.watched_files();
        files.retain(|path| path.extension().is_none_or(|e| e != "json"));
        files.push(self.work.join("Makefile"));
        let version = |path: &PathBuf| {
            let metadata = std::fs::metadata(path).ok()?;
            let mut hasher = DefaultHasher::new();
            (metadata.len(), metadata.modified().ok()).hash(&mut hasher);
            Some((slashes(path), hasher.finish()))
        };
        files.iter().filter_map(version).collect()
    }

    /// Makes make compile what has changed. It only compares times, in whole seconds: it
    /// misses a file that is saved right after or during a build, and one that is
    /// replaced by an older copy.
    fn remove_outdated(
        &self,
        old: &BTreeMap<String, u64>,
        new: &BTreeMap<String, u64>,
    ) -> Result<(), String> {
        for (path, version) in old {
            if new.get(path) == Some(version) {
                continue;
            }
            let name = path.rsplit('/').next().unwrap_or(path);
            // Other names look different in the lists of what an object needs.
            let is_plain = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
            if name == "Makefile" || !name.chars().all(is_plain) {
                return self.remove_objects(None);
            }
            self.remove_objects(Some(name))?;
        }
        Ok(())
    }

    /// Makes make compile everything again, or only what needs a file with this name.
    fn remove_objects(&self, needs: Option<&str>) -> Result<(), String> {
        let folder = std::fs::read_dir(self.work.join("build"));
        let paths = folder.into_iter().flatten().flatten().map(|e| e.path());
        for path in paths {
            let extension = path.extension().and_then(|e| e.to_str());
            let is_concerned = || {
                let needed = std::fs::read(path.with_extension("d")).unwrap_or_default();
                let needed = String::from_utf8_lossy(&needed);
                needs.is_none_or(|name| needed.is_empty() || needed.contains(name))
            };
            let remove = match extension {
                Some("o") => is_concerned(),
                Some("d") => needs.is_none(),
                Some("elf" | "hex" | "bin") => true,
                _ => false,
            };
            if remove {
                std::fs::remove_file(&path)
                    .map_err(|e| format!("cannot replace {}: {e}", path.display()))?;
            }
        }
        Ok(())
    }

    /// The name that the user knows for a file in a message.
    fn real(&self, file: &Path) -> PathBuf {
        let file = self.work.join(file);
        let known = [
            (&self.plain_folder, self.project.directory()),
            (&self.plain_kit, self.kit.folder()),
        ];
        let real = known.iter().find_map(|(plain, real)| {
            let below = file.strip_prefix(plain).ok()?;
            Some(real.join(below))
        });
        let real = real.unwrap_or(file);
        std::path::absolute(&real).unwrap_or(real)
    }

    fn explain(&self, mut diagnostics: Vec<Diagnostic>, out: &str, err: &str) -> Failure {
        let is_error = |d: &Diagnostic| d.level == DiagnosticLevel::Error;
        let overflow = overflow(err);
        if let Some((region, bytes)) = overflow {
            diagnostics.retain(|d| !is_error(d));
            return Failure {
                message: too_large(&region, bytes),
                diagnostics,
            };
        }
        if !diagnostics.iter().any(is_error) {
            let text: Vec<_> = err.lines().filter(|l| !l.trim().is_empty()).collect();
            let text = text[text.len().saturating_sub(20)..].join("\n");
            let message = if text.is_empty() {
                "make failed without telling why".to_owned()
            } else {
                text
            };
            return Failure {
                message,
                diagnostics,
            };
        }
        // The Makefile lists the files, unlike in the simulation.
        let undefined = |d: &Diagnostic| d.message.starts_with("undefined reference");
        let mut message = "the program does not compile for the Daisy".to_owned();
        if diagnostics.iter().any(undefined) {
            let listed = out
                .lines()
                .find_map(|l| l.strip_prefix("daisybench-sources "));
            let listed: Vec<_> = listed.unwrap_or_default().split_whitespace().collect();
            let mut missing = Vec::new();
            for source in self.project.sources() {
                let name = source.file_name().unwrap_or_default().to_string_lossy();
                let is_listed = |path: &&str| path.rsplit(['/', '\\']).next() == Some(&*name);
                if !listed.iter().any(is_listed) {
                    missing.push(name.into_owned());
                }
            }
            if !missing.is_empty() {
                message = format!(
                    "CPP_SOURCES in the Makefile does not list {}",
                    missing.join(", ")
                );
            }
        }
        Failure {
            message,
            diagnostics,
        }
    }
}

fn too_large(region: &str, bytes: u64) -> String {
    let region = Region {
        name: region.to_owned(),
        used: 0,
        size: 0,
    };
    let kilobytes = bytes.div_ceil(1024);
    if region.name == "FLASH" {
        format!(
            "The program is {kilobytes} KB too large for the Daisy's 128 KB of flash. Try \
             OPT = -Os in the Makefile, or APP_TYPE = BOOT_SRAM, which allows for 480 KB \
             and needs Electrosmith's bootloader on the Daisy."
        )
    } else {
        format!(
            "The program needs {kilobytes} KB more of the Daisy's {} than there is. Large \
             buffers belong into the SDRAM: put DSY_SDRAM_BSS before their name.",
            region.title()
        )
    }
}

/// Which memory is too small, and by how much. The linker names several if so.
fn overflow(text: &str) -> Option<(String, u64)> {
    let all = text.lines().filter_map(|line| {
        let (_, rest) = line.split_once("region `")?;
        let (region, rest) = rest.split_once("' overflowed by ")?;
        let bytes = rest.split_whitespace().next()?.parse().ok()?;
        Some((region.to_owned(), bytes))
    });
    all.max_by_key(|(_, bytes)| *bytes)
}

/// The files in the notes about the last build.
fn parse_files(notes: &str) -> BTreeMap<String, u64> {
    let parse = |line: &str| {
        let (version, path) = line.strip_prefix("file ")?.split_once(' ')?;
        let version = u64::from_str_radix(version, 16).ok()?;
        Some((path.to_owned(), version))
    };
    notes.lines().filter_map(parse).collect()
}

/// The table for the notes, as `parse_memory` understands it.
fn describe_memory(memory: &[Region]) -> String {
    let mut text = String::new();
    for region in memory {
        let _ = writeln!(text, "{}: {} B {} B", region.name, region.used, region.size);
    }
    text
}

/// Understands the table that the linker prints.
fn parse_memory(text: &str) -> Vec<Region> {
    let parse = |line: &str| {
        let (name, rest) = line.split_once(':')?;
        let mut words = rest.split_whitespace();
        let mut amount = || {
            let number: u64 = words.next()?.parse().ok()?;
            Some(match words.next()? {
                "B" => number,
                "KB" => number << 10,
                "MB" => number << 20,
                "GB" => number << 30,
                _ => return None,
            })
        };
        Some(Region {
            name: name.trim().to_owned(),
            used: amount()?,
            size: amount()?,
        })
    };
    text.lines().filter_map(parse).collect()
}

/// Finds the errors and warnings of GCC, the linker and make.
fn parse_messages(text: &str) -> Vec<Diagnostic> {
    let mut found: Vec<Diagnostic> = Vec::new();
    for line in text.lines() {
        // Headers repeat their messages for every file that includes them.
        if let Some(diagnostic) = parse_message(line.trim_end())
            && !found.contains(&diagnostic)
        {
            found.push(diagnostic);
        }
    }
    found
}

fn parse_message(line: &str) -> Option<Diagnostic> {
    const ERROR: DiagnosticLevel = DiagnosticLevel::Error;
    const MARKS: [(&str, DiagnosticLevel); 3] = [
        (": fatal error: ", ERROR),
        (": error: ", ERROR),
        (": warning: ", DiagnosticLevel::Warning),
    ];
    let diagnostic = |level, place: &str, message: &str| {
        let (file, line) = parse_place(place);
        Diagnostic {
            level,
            file,
            line,
            message: message.trim().to_owned(),
        }
    };
    if let Some(at) = line.find("undefined reference to ") {
        let place = line[..at].trim_end_matches(": ");
        // "ld.exe: build/main.o: in function `x':" is on a line of its own.
        return Some(diagnostic(ERROR, place, &line[at..]));
    }
    if let Some((place, message)) = line.split_once(": multiple definition of ") {
        let message = message.split(';').next().unwrap_or(message);
        let message = format!("multiple definition of {message}");
        return Some(diagnostic(ERROR, place, &message));
    }
    if line.starts_with("make: *** ") || line.contains("Makefile:") && line.contains("*** ") {
        let (place, message) = line.split_once("*** ")?;
        // Only repeats that something before has failed.
        if message.contains("] Error ") || message.starts_with("Waiting for") {
            return None;
        }
        let message = message.trim_end_matches("  Stop.");
        return Some(diagnostic(ERROR, place.trim_end_matches(": "), message));
    }
    let find = |(mark, level): &(&str, DiagnosticLevel)| {
        let at = line.find(mark)?;
        Some((at, mark.len(), *level))
    };
    let (at, length, level) = MARKS.iter().filter_map(find).min_by_key(|m| m.0)?;
    let message = &line[at + length..];
    if message.starts_with("ld returned") {
        return None;
    }
    Some(diagnostic(level, &line[..at], message))
}

/// Splits `main.cpp:12:5`. Names of programs are not places.
fn parse_place(place: &str) -> (Option<PathBuf>, Option<u32>) {
    let mut path = place;
    let mut numbers = Vec::new();
    while let Some((rest, number)) = path.rsplit_once(':') {
        let Ok(number) = number.parse::<u32>() else {
            break;
        };
        numbers.push(number);
        path = rest;
    }
    // The linker says "C:/kit/ld.exe: main.cpp" when it knows the place.
    let path = path.rsplit(".exe: ").next().unwrap_or(path).trim();
    let is_file = !path.is_empty() && !path.ends_with(".exe") && path != "make";
    let is_object = path.ends_with(".o") || path.contains("(.text") || path.contains(".o:");
    let file = (is_file && !is_object).then(|| PathBuf::from(path));
    let line = numbers.last().copied().filter(|_| file.is_some());
    (file, line)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn error(line: &str) -> (Option<String>, Option<u32>, String) {
        let d = parse_message(line).unwrap();
        assert_eq!(d.level, DiagnosticLevel::Error);
        let file = d.file.map(|f| f.to_str().unwrap().to_owned());
        (file, d.line, d.message)
    }

    #[test]
    fn messages_are_understood() {
        let (file, line, message) = error("main.cpp:12:5: error: 'x' was not declared");
        assert_eq!(file.as_deref(), Some("main.cpp"));
        assert_eq!((line, message.as_str()), (Some(12), "'x' was not declared"));
        let (file, line, _) = error("C:/a/b.h:3:10: fatal error: c.h: No such file");
        assert_eq!((file.as_deref(), line), (Some("C:/a/b.h"), Some(3)));

        let ld = "c:/kit/bin/ld.exe: ";
        let text = format!("{ld}C:/p/main.cpp:7: undefined reference to `play()'");
        let (file, line, message) = error(&text);
        assert_eq!((file.as_deref(), line), (Some("C:/p/main.cpp"), Some(7)));
        assert_eq!(message, "undefined reference to `play()'");
        let text = format!("{ld}build/main.o: in function `main':");
        assert_eq!(parse_message(&text), None);

        let (file, _, message) =
            error("make: *** No rule to make target 'x.cpp', needed by 'build/x.o'.  Stop.");
        assert_eq!(file, None);
        assert_eq!(
            message,
            "No rule to make target 'x.cpp', needed by 'build/x.o'."
        );
        for line in [
            "make: *** [core/Makefile:341: build/main.o] Error 1",
            "make: *** Waiting for unfinished jobs....",
            "collect2.exe: error: ld returned 1 exit status",
            "main.cpp: In function 'int main()':",
            "   12 |     x = 1;",
            "main.cpp:9:3: note: declared here",
        ] {
            assert_eq!(parse_message(line), None, "{line}");
        }
        let warning = parse_message("a.cpp:1:2: warning: unused variable 'y'").unwrap();
        assert_eq!(warning.level, DiagnosticLevel::Warning);
    }

    #[test]
    fn memory_is_understood() {
        let text = "Memory region         Used Size  Region Size  %age Used\n\
                    \x20          FLASH:       76500 B       128 KB     58.36%\n\
                    \x20          SDRAM:          0 GB        64 MB      0.00%\n";
        let regions = parse_memory(text);
        assert_eq!(regions.len(), 2);
        assert_eq!((regions[0].used, regions[0].size), (76_500, 128 << 10));
        assert_eq!((regions[1].used, regions[1].size), (0, 64 << 20));

        let text = "ld.exe: region `FLASH' overflowed by 5000 bytes\n";
        assert_eq!(overflow(text), Some(("FLASH".to_owned(), 5000)));
        assert!(too_large("FLASH", 5000).contains("5 KB too large"));
        assert!(too_large("SRAM", 5000).contains("DSY_SDRAM_BSS"));
    }
}
