//! A folder of firmware source code.

use std::ffi::OsStr;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use schemars::JsonSchema;
use serde::Deserialize;

/// Optional settings in `daisybench.json`, next to the source code. Paths are
/// relative to that folder.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct ProjectConfig {
    /// Where the JSON Schema for this file is. For editors only.
    #[serde(rename = "$schema")]
    pub schema: Option<String>,
    /// The `board.json` this firmware is for.
    pub board: Option<PathBuf>,
    /// More folders with headers. The project's own is always searched.
    pub include_dirs: Vec<PathBuf>,
    /// `NAME` or `NAME=value`.
    pub defines: Vec<String>,
}

impl ProjectConfig {
    /// JSON Schema for `daisybench.json`, committed as
    /// `schemas/daisybench.schema.json`.
    pub fn json_schema() -> String {
        let schema = schemars::schema_for!(Self);
        serde_json::to_string_pretty(&schema).expect("schema serialises to JSON") + "\n"
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ProjectError {
    #[error("cannot read {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{path}: {source}")]
    Config {
        path: PathBuf,
        source: serde_json::Error,
    },
    #[error("{0} contains no C++ source files")]
    NoSources(PathBuf),
}

/// A folder, or a single source file for quick experiments.
#[derive(Debug, Clone, PartialEq)]
pub struct Project {
    path: PathBuf,
    config: ProjectConfig,
}

impl Project {
    pub const CONFIG_FILE: &str = "daisybench.json";
    /// The folder that serves as the SD card.
    pub const CARD_FOLDER: &str = "sdcard";

    pub fn open(path: impl AsRef<Path>) -> Result<Self, ProjectError> {
        let path = path.as_ref();
        let read_error = |path: &Path, source| ProjectError::Read {
            path: path.to_owned(),
            source,
        };
        let path = std::path::absolute(path).map_err(|e| read_error(path, e))?;
        std::fs::metadata(&path).map_err(|e| read_error(&path, e))?;
        let mut project = Self {
            path,
            config: ProjectConfig::default(),
        };
        let config = project.directory().join(Self::CONFIG_FILE);
        if project.path.is_dir() && config.exists() {
            let json = std::fs::read_to_string(&config).map_err(|e| read_error(&config, e))?;
            let parsed = serde_json::from_str(json.trim_start_matches('\u{feff}'));
            project.config = parsed.map_err(|source| ProjectError::Config {
                path: config,
                source,
            })?;
        }
        if project.sources().is_empty() {
            return Err(ProjectError::NoSources(project.path));
        }
        Ok(project)
    }

    pub fn name(&self) -> String {
        let name = self.path.file_stem().unwrap_or(self.path.as_os_str());
        name.to_string_lossy().into_owned()
    }

    pub fn directory(&self) -> &Path {
        if self.path.is_file() {
            self.path.parent().unwrap_or(&self.path)
        } else {
            &self.path
        }
    }

    /// The source file, if the project is only that.
    pub fn single_file(&self) -> Option<&Path> {
        self.path.is_file().then_some(&self.path)
    }

    pub fn config(&self) -> &ProjectConfig {
        &self.config
    }

    pub fn board(&self) -> Option<PathBuf> {
        let board = self.config.board.as_ref()?;
        Some(self.directory().join(board))
    }

    /// The project's Makefile, if it has one.
    pub fn makefile(&self) -> Option<String> {
        if self.path.is_file() {
            return None;
        }
        let text = std::fs::read(self.path.join("Makefile")).ok()?;
        Some(String::from_utf8_lossy(&text).into_owned())
    }

    /// What the project's Makefile sets something to, such as `APP_TYPE`.
    pub fn make_option(&self, name: &str) -> Option<String> {
        let makefile = self.makefile()?;
        let mut values = makefile.lines().filter_map(|line| {
            let rest = line.trim_start().strip_prefix(name)?.trim_start();
            let value = rest.trim_start_matches([':', '?']).strip_prefix('=')?;
            Some(value.split('#').next().unwrap_or_default().trim())
        });
        values.next_back().map(str::to_owned)
    }

    /// Where the files of the SD card are, or will be.
    pub fn card_folder(&self) -> PathBuf {
        self.directory().join(Self::CARD_FOLDER)
    }

    pub fn include_dirs(&self) -> Vec<PathBuf> {
        let extra = self.config.include_dirs.iter();
        std::iter::once(self.directory().to_owned())
            .chain(extra.map(|d| self.directory().join(d)))
            .collect()
    }

    /// Files to compile, in a stable order.
    pub fn sources(&self) -> Vec<PathBuf> {
        if self.path.is_file() {
            return vec![self.path.clone()];
        }
        self.files_below(&self.path, &["cpp", "cc", "cxx"])
    }

    /// Files that make a difference to the firmware.
    pub fn watched_files(&self) -> Vec<PathBuf> {
        const EXTENSIONS: [&str; 8] = ["cpp", "cc", "cxx", "c", "h", "hpp", "inl", "json"];
        let folders = self.include_dirs();
        folders
            .iter()
            .flat_map(|dir| self.files_below(dir, &EXTENSIONS))
            .collect()
    }

    /// Changes whenever a source file is edited, added or removed.
    fn fingerprint(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        let mut files = self.watched_files();
        files.push(self.directory().join("Makefile"));
        for path in files {
            if let Ok(metadata) = std::fs::metadata(&path) {
                path.hash(&mut hasher);
                metadata.len().hash(&mut hasher);
                metadata.modified().ok().hash(&mut hasher);
            }
        }
        hasher.finish()
    }

    fn files_below(&self, directory: &Path, extensions: &[&str]) -> Vec<PathBuf> {
        let mut files = Vec::new();
        let mut pending = vec![directory.to_owned()];
        while let Some(directory) = pending.pop() {
            // What firmware saves on the card must not restart it.
            let is_card = |name: &OsStr| {
                directory == self.directory() && name.eq_ignore_ascii_case(Self::CARD_FOLDER)
            };
            let entries = std::fs::read_dir(&directory).into_iter().flatten();
            for entry in entries.flatten() {
                let path = entry.path();
                let name = entry.file_name();
                if path.is_dir() {
                    // `build` is where the libDaisy Makefile puts its output.
                    let is_hidden = name.to_string_lossy().starts_with('.');
                    if name != "build" && !is_hidden && !is_card(&name) {
                        pending.push(path);
                    }
                } else if let Some(extension) = path.extension().and_then(|e| e.to_str())
                    && extensions.iter().any(|e| e.eq_ignore_ascii_case(extension))
                {
                    files.push(path);
                }
            }
        }
        files.sort();
        files
    }
}

/// Notices edits to a project by looking at its files now and then.
#[derive(Debug)]
pub struct Watcher {
    settled: u64,
    /// A change that may still be in progress, and when it was last seen moving.
    pending: Option<(u64, Instant)>,
    quiet_time: Duration,
}

impl Watcher {
    pub fn new(project: &Project) -> Self {
        Self {
            settled: project.fingerprint(),
            pending: None,
            // Editors may write a file in several steps.
            quiet_time: Duration::from_millis(150),
        }
    }

    /// Returns true once after every change, when the files have stopped moving.
    pub fn changed(&mut self, project: &Project) -> bool {
        let now = project.fingerprint();
        match self.pending {
            Some((seen, since)) if seen == now => {
                if since.elapsed() < self.quiet_time {
                    return false;
                }
                self.pending = None;
                std::mem::replace(&mut self.settled, now) != now
            }
            None if now == self.settled => false,
            _ => {
                self.pending = Some((now, Instant::now()));
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (name, text) in files {
            let path = dir.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        dir
    }

    fn wait_for_change(watcher: &mut Watcher, project: &Project) -> bool {
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if watcher.changed(project) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }

    #[test]
    fn finds_sources_but_not_build_output_or_the_sd_card() {
        let dir = folder(&[
            ("main.cpp", ""),
            ("dsp/filter.cc", ""),
            ("dsp/filter.h", ""),
            ("build/generated.cpp", ""),
            (".git/hook.cpp", ""),
            ("SDCard/copy.cpp", ""),
        ]);
        let project = Project::open(dir.path()).unwrap();
        let names: Vec<_> = project
            .sources()
            .iter()
            .map(|p| p.file_name().unwrap().to_str().unwrap().to_owned())
            .collect();
        assert_eq!(names, ["filter.cc", "main.cpp"]);
        assert_eq!(project.watched_files().len(), 3);
    }

    #[test]
    fn a_single_file_is_a_project_without_settings() {
        let dir = folder(&[("a.cpp", ""), ("b.cpp", ""), ("daisybench.json", "{}")]);
        let project = Project::open(dir.path().join("a.cpp")).unwrap();
        assert_eq!(project.name(), "a");
        assert_eq!(project.sources().len(), 1);
        assert_eq!(project.board(), None);
    }

    #[test]
    fn settings_are_relative_to_the_project() {
        let json = r#"{"board": "../board.json", "include_dirs": ["lib"], "defines": ["X=1"]}"#;
        let dir = folder(&[("main.cpp", ""), ("daisybench.json", json)]);
        let project = Project::open(dir.path()).unwrap();
        assert_eq!(project.board(), Some(dir.path().join("../board.json")));
        assert_eq!(
            project.include_dirs(),
            [dir.path().to_owned(), dir.path().join("lib")]
        );
    }

    #[test]
    fn mistakes_are_reported() {
        let empty = folder(&[("notes.txt", "")]);
        assert!(matches!(
            Project::open(empty.path()),
            Err(ProjectError::NoSources(_))
        ));
        let typo = folder(&[("main.cpp", ""), ("daisybench.json", r#"{"bord": "x"}"#)]);
        let error = Project::open(typo.path()).unwrap_err().to_string();
        assert!(error.contains("bord"), "{error}");
        assert!(matches!(
            Project::open(empty.path().join("missing")),
            Err(ProjectError::Read { .. })
        ));
    }

    #[test]
    fn the_watcher_reports_each_change_once() {
        let dir = folder(&[("main.cpp", "one"), ("main.h", "")]);
        let project = Project::open(dir.path()).unwrap();
        let mut watcher = Watcher::new(&project);
        assert!(!watcher.changed(&project));

        std::fs::write(dir.path().join("main.h"), "edited").unwrap();
        assert!(!watcher.changed(&project), "still settling");
        assert!(wait_for_change(&mut watcher, &project));
        assert!(!watcher.changed(&project));

        std::fs::write(dir.path().join("new.cpp"), "").unwrap();
        assert!(wait_for_change(&mut watcher, &project));
        std::fs::remove_file(dir.path().join("new.cpp")).unwrap();
        assert!(wait_for_change(&mut watcher, &project));
    }

    #[test]
    fn a_change_that_is_undone_is_not_reported() {
        let dir = folder(&[("main.cpp", "one")]);
        let project = Project::open(dir.path()).unwrap();
        let mut watcher = Watcher::new(&project);
        std::fs::write(dir.path().join("new.cpp"), "").unwrap();
        assert!(!watcher.changed(&project));
        std::fs::remove_file(dir.path().join("new.cpp")).unwrap();
        std::thread::sleep(Duration::from_millis(200));
        assert!(!watcher.changed(&project));
        std::thread::sleep(Duration::from_millis(200));
        assert!(!watcher.changed(&project));
        assert!(watcher.pending.is_none());
    }
}
