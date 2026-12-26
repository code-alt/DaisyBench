//! What Windows does for DaisyBench: opening files, and knowing where the
//! user's documents are.

use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::{null, null_mut};

use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::UI::Shell::{FOLDERID_Documents, SHGetKnownFolderPath, ShellExecuteW};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// Something to do outside of DaisyBench.
#[derive(Debug, Clone, PartialEq)]
pub enum Launch {
    /// The same as a double click on it in the Explorer.
    Open(PathBuf),
    /// Selects a file in the Explorer.
    Select(PathBuf),
}

impl Launch {
    pub fn start(&self) -> Result<(), String> {
        match self {
            Self::Open(path) => open(path),
            Self::Select(path) => Command::new("explorer")
                // It does not understand the usual way of quoting.
                .raw_arg(format!("/select,\"{}\"", path.display()))
                .spawn()
                .map(drop)
                .map_err(|e| format!("cannot start the Explorer: {e}")),
        }
    }
}

fn open(path: &Path) -> Result<(), String> {
    let wide = |text: &OsStr| -> Vec<u16> { text.encode_wide().chain([0]).collect() };
    let file = wide(path.as_os_str());
    let folder = wide(path.parent().unwrap_or(path).as_os_str());
    // SAFETY: the texts end in zero, and the other pointers may be null.
    let result = unsafe {
        ShellExecuteW(
            null_mut(),
            null(),
            file.as_ptr(),
            null(),
            folder.as_ptr(),
            SW_SHOWNORMAL,
        )
    } as usize;
    // Larger numbers mean success.
    if result > 32 {
        Ok(())
    } else {
        let path = path.display();
        Err(format!("Windows cannot open {path} (error {result})"))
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
            let text = std::slice::from_raw_parts(text, length);
            PathBuf::from(OsString::from_wide(text))
        });
        CoTaskMemFree(text.cast());
        path
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_answers() {
        assert!(documents().unwrap().is_dir());
        let missing = std::env::temp_dir().join("no such file.txt");
        let error = Launch::Open(missing).start().unwrap_err();
        assert!(error.contains("no such file.txt"), "{error}");
    }
}
