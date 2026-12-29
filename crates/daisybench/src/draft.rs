//! A new project before it is saved for the first time. It lives in a temporary
//! folder, so that it can be built and played, and leaves nothing behind.

use std::path::{Path, PathBuf};

use audio_loopback::NewProject;
use tempfile::TempDir;

/// Paths inside of a folder, and what is in the files.
type Files = Vec<(PathBuf, Vec<u8>)>;

pub struct Draft {
    /// Deletes everything in the end.
    _temporary: TempDir,
    folder: PathBuf,
    destination: PathBuf,
    /// The files as they were at the start.
    original: Files,
}

/// The files in a folder, except for what was built from them.
fn files(folder: &Path) -> Result<Files, String> {
    let mut found = Vec::new();
    let mut waiting = vec![PathBuf::new()];
    while let Some(inside) = waiting.pop() {
        let at = folder.join(&inside);
        let explain = |e: std::io::Error| format!("cannot read {}: {e}", at.display());
        for entry in std::fs::read_dir(&at).map_err(explain)? {
            let entry = entry.map_err(explain)?;
            let path = inside.join(entry.file_name());
            if !entry.path().is_dir() {
                found.push((path, std::fs::read(entry.path()).map_err(explain)?));
            } else if path != Path::new("build") {
                waiting.push(path);
            }
        }
    }
    found.sort();
    Ok(found)
}

impl Draft {
    /// `destination` is where the project will be once it is saved.
    pub fn new(destination: PathBuf, options: &NewProject) -> Result<Self, String> {
        let temporary = tempfile::Builder::new().prefix("daisybench-").tempdir();
        let temporary = temporary.map_err(|e| format!("cannot start a project: {e}"))?;
        // The project is named after its folder.
        let name = destination.file_name().ok_or("the project needs a name")?;
        let folder = temporary.path().join(name);
        options.create(&folder)?;
        Ok(Self {
            original: files(&folder)?,
            _temporary: temporary,
            folder,
            destination,
        })
    }

    /// Where the project is for now.
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn destination(&self) -> &Path {
        &self.destination
    }

    /// Whether there is anything in it that a new one would not have. If in doubt,
    /// there is.
    pub fn is_changed(&self) -> bool {
        files(&self.folder).as_ref() != Ok(&self.original)
    }

    /// Copies the project to its destination, or next to it if something else is
    /// there by now. Returns the folder.
    pub fn keep(&self) -> Result<PathBuf, String> {
        let files = files(&self.folder)?;
        let is_free = |folder: &PathBuf| {
            !folder.is_file() && files.iter().all(|(file, _)| !folder.join(file).exists())
        };
        let name = self.folder.file_name().unwrap_or_default();
        let name = name.to_string_lossy();
        let others = (2..).map(|n| self.destination.with_file_name(format!("{name}-{n}")));
        let mut places = std::iter::once(self.destination.clone()).chain(others);
        let folder = places.find(is_free).expect("numbers do not run out");
        for (file, contents) in &files {
            let path = folder.join(file);
            path.parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(&path, contents))
                .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        }
        Ok(folder)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_draft_is_only_kept_on_request() {
        let dir = tempfile::tempdir().unwrap();
        let destination = dir.path().join("new/synth");
        let draft = Draft::new(destination.clone(), &NewProject::default()).unwrap();
        assert!(!dir.path().join("new").exists());
        assert!(!draft.is_changed());
        std::fs::create_dir(draft.folder().join("build")).unwrap();
        std::fs::write(draft.folder().join("build/synth.bin"), "").unwrap();
        assert!(!draft.is_changed());
        std::fs::write(draft.folder().join("main.cpp"), "mine").unwrap();
        assert!(draft.is_changed());

        assert_eq!(draft.keep().unwrap(), destination);
        let main = std::fs::read_to_string(destination.join("main.cpp")).unwrap();
        assert_eq!(main, "mine");
        assert!(!destination.join("build").exists());
        // Somebody else's project stays as it is.
        assert_eq!(draft.keep().unwrap(), dir.path().join("new/synth-2"));

        let temporary = draft.folder().to_owned();
        drop(draft);
        assert!(!temporary.exists());
    }
}
