//! Copies of the SD card, so that every run starts with the same files.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tempfile::TempDir;

/// Files that firmware can change without changing those of the project. They are gone
/// with the last of its clones.
#[derive(Debug, Clone)]
pub struct CardCopy {
    folder: Arc<TempDir>,
}

/// A file on the card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardFile {
    /// With the folders it is in, such as `drums/kick.wav`.
    pub name: String,
    pub bytes: u64,
}

impl CardCopy {
    /// Copies a folder, which does not have to be there.
    pub(crate) fn of(original: &Path) -> io::Result<Self> {
        let copy = Self {
            folder: Arc::new(tempfile::Builder::new().prefix("daisybench").tempdir()?),
        };
        if original.is_dir() {
            copy_folder(original, &copy.folder())?;
        }
        Ok(copy)
    }

    /// It exists if the project has a card or the firmware has looked for one.
    pub(crate) fn folder(&self) -> PathBuf {
        self.folder.path().join("sdcard")
    }

    /// Everything on the card, in the order of the names.
    pub fn files(&self) -> Vec<CardFile> {
        let root = self.folder();
        let mut files = Vec::new();
        let mut pending = vec![root.clone()];
        while let Some(folder) = pending.pop() {
            for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    pending.push(path);
                } else if let Ok(name) = path.strip_prefix(&root) {
                    files.push(CardFile {
                        name: name.to_string_lossy().replace('\\', "/"),
                        bytes: entry.metadata().map_or(0, |m| m.len()),
                    });
                }
            }
        }
        files.sort_by(|a, b| a.name.cmp(&b.name));
        files
    }

    /// Puts the files into another folder.
    pub fn save(&self, folder: &Path) -> io::Result<()> {
        copy_folder(&self.folder(), folder)
    }
}

fn copy_folder(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_folder(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_have_everything_and_change_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join("sdcard");
        std::fs::create_dir_all(original.join("drums/old")).unwrap();
        std::fs::write(original.join("drums/kick.wav"), "boom").unwrap();
        std::fs::write(original.join("a.txt"), "text").unwrap();

        let card = CardCopy::of(&original).unwrap();
        std::fs::write(card.folder().join("a.txt"), "longer text").unwrap();
        let files: Vec<_> = card
            .files()
            .into_iter()
            .map(|f| (f.name, f.bytes))
            .collect();
        assert_eq!(
            files,
            [("a.txt".to_owned(), 11), ("drums/kick.wav".to_owned(), 4)]
        );
        assert_eq!(std::fs::read(original.join("a.txt")).unwrap(), b"text");

        card.save(&dir.path().join("after")).unwrap();
        assert!(dir.path().join("after/drums/old").is_dir());
        let copy = card.folder();
        drop(card);
        assert!(!copy.exists());
    }

    #[test]
    fn projects_without_a_card_get_none() {
        let card = CardCopy::of(Path::new("C:/there/is/no/such/folder")).unwrap();
        assert!(!card.folder().exists());
        assert_eq!(card.files(), []);
    }
}
