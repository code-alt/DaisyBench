//! The compiler, make and libraries for programs that run on a real Daisy.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use windows_sys::Win32::Storage::FileSystem::GetShortPathNameW;

/// The folder `daisy` of DaisyBench. `scripts/daisy-kit.ps1` puts it together.
#[derive(Debug, Clone)]
pub struct Kit {
    folder: PathBuf,
}

impl Kit {
    /// Looks in the DaisyBench folder. `DAISYBENCH_KIT` can name another one.
    pub fn find() -> Result<Self, String> {
        let folder = match std::env::var_os("DAISYBENCH_KIT") {
            Some(folder) => Some(PathBuf::from(folder)),
            None => mcu_runtime::home().map(|home| home.join("daisy")),
        };
        let folder = folder.filter(|f| f.join("bin/make.exe").is_file());
        folder.map(|folder| Self { folder }).ok_or_else(|| {
            "The compiler for the Daisy is missing. Downloads of DaisyBench have it in \
             their \"daisy\" folder; in a copy of the source code, run \
             scripts\\daisy-kit.ps1 once."
                .to_owned()
        })
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// Tells builds with one version from those with another.
    pub fn version(&self) -> String {
        let version = std::fs::read_to_string(self.folder.join("version.txt"));
        version.unwrap_or_default().trim().to_owned()
    }

    /// Electrosmith's bootloader, for programs that do not fit into the chip.
    pub fn bootloader(&self) -> PathBuf {
        let core = self.folder.join("libDaisy/core");
        core.join("dsy_bootloader_v6_4-intdfu-2000ms.bin")
    }
}

/// Whether make and the compiler understand this path. They stumble over spaces and
/// everything beyond English letters.
fn is_plain(path: &Path) -> bool {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || r":\/_-.+~".contains(c);
    path.to_str().is_some_and(|text| text.chars().all(is_plain))
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

/// The short name that Windows gives to every file, on most drives.
fn short(path: &Path) -> Option<PathBuf> {
    let path = wide(path);
    let mut buffer = vec![0; 1024];
    // SAFETY: both are valid, the first ends with a zero, and the length is right.
    let length =
        unsafe { GetShortPathNameW(path.as_ptr(), buffer.as_mut_ptr(), buffer.len() as u32) }
            as usize;
    let name = buffer.get(..length).filter(|name| !name.is_empty())?;
    Some(PathBuf::from(std::ffi::OsString::from_wide(name)))
}

/// Another name of a folder, which make and the compiler understand.
pub(crate) fn plain(folder: &Path) -> Result<PathBuf, String> {
    if is_plain(folder) {
        return Ok(folder.to_owned());
    }
    if let Some(short) = short(folder).filter(|name| is_plain(name)) {
        return Ok(short);
    }
    link(folder, &links()?)
}

/// A folder with a plain name that everybody may write to.
fn links() -> Result<PathBuf, String> {
    let data = std::env::var_os("ProgramData").map(PathBuf::from);
    let data = data.filter(|path| is_plain(path));
    Ok(data
        .ok_or("this PC has no ProgramData folder")?
        .join("DaisyBench\\links"))
}

fn link(folder: &Path, links: &Path) -> Result<PathBuf, String> {
    let mut hasher = DefaultHasher::new();
    folder.hash(&mut hasher);
    let link = links.join(format!("{:016x}", hasher.finish()));
    let leads_there = || {
        let target = junction::get_target(&link);
        target.is_ok_and(|target| target == folder)
    };
    if !leads_there() {
        let explain = |error| {
            format!(
                "the folder \"{}\" has characters in its name that the compiler for the \
                 Daisy cannot handle: {error}",
                folder.display()
            )
        };
        std::fs::create_dir_all(links).map_err(explain)?;
        // Another process may have been faster.
        if let Err(error) = junction::create(folder, &link)
            && !leads_there()
        {
            return Err(explain(error));
        }
    }
    Ok(link)
}

/// A folder for the compiler's own files, with a plain name.
pub(crate) fn temporary() -> Result<PathBuf, String> {
    let folder = std::env::temp_dir().join("DaisyBench");
    let created = std::fs::create_dir_all(&folder);
    created.map_err(|e| format!("cannot create {}: {e}", folder.display()))?;
    plain(&folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_folder_gets_a_plain_name() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["simple", "with space", "Blåbær & 音楽"] {
            let folder = dir.path().join(name);
            std::fs::create_dir(&folder).unwrap();
            std::fs::write(folder.join("file"), name).unwrap();
            let plain = plain(&folder).unwrap();
            assert!(is_plain(&plain), "{}", plain.display());
            assert_eq!(std::fs::read_to_string(plain.join("file")).unwrap(), name);
        }
    }

    #[test]
    fn links_replace_short_names_where_there_are_none() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("with space");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("file"), "here").unwrap();
        let links = dir.path().join("links");
        let first = link(&folder, &links).unwrap();
        assert_eq!(std::fs::read_to_string(first.join("file")).unwrap(), "here");
        assert_eq!(link(&folder, &links).unwrap(), first);
        // Not the folder with everything in it.
        junction::delete(&first).unwrap();
    }
}
