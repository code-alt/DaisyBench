//! Finds the line of the user's source code that an address in a firmware DLL
//! belongs to, with the PDB file that the linker writes.

use std::ffi::OsString;
use std::fs::File;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::Mutex;

use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, GetLongPathNameW};
use windows_sys::Win32::System::Diagnostics::Debug::{
    IMAGEHLP_LINEW64, SymAddrIncludeInlineTrace, SymCleanup, SymGetLineFromAddrW64,
    SymGetLineFromInlineContextW, SymInitializeW, SymLoadModuleExW, SymQueryInlineTrace,
};

/// Extensions of the files next to a firmware DLL.
pub const PDB: &str = "pdb";
/// The project's folders, one per line.
pub const FOLDERS: &str = "folders";

/// Line numbers from here on stand for code that has none.
const NO_LINE: u32 = 0xf0_0000;

/// A line of the user's source code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub file: PathBuf,
    /// The file as seen from the project's folder.
    pub name: String,
    pub line: u32,
}

impl std::fmt::Display for Place {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}, line {}", self.name, self.line)
    }
}

/// The debug information of one DLL. It has a copy of the file, as the original
/// goes away with the build.
#[derive(Debug)]
pub struct Symbols {
    path: PathBuf,
    /// Open, so that nobody tidies the copy away.
    file: Option<File>,
    /// Each folder as the project has it, with another name that a compiler may use.
    folders: Vec<(PathBuf, PathBuf)>,
}

impl Symbols {
    /// `copy` is where the copy goes. Without debug information, there is no result.
    pub fn load(dll: &Path, copy: PathBuf) -> Option<Self> {
        let folders = std::fs::read_to_string(dll.with_extension(FOLDERS)).ok()?;
        let pdb = std::fs::read(dll.with_extension(PDB)).ok()?;
        let mut symbols = Self {
            path: copy,
            file: None,
            folders: folders.lines().flat_map(names).collect(),
        };
        std::fs::write(&symbols.path, pdb).ok()?;
        let mut options = File::options();
        let options = options.read(true).share_mode(FILE_SHARE_READ);
        symbols.file = Some(options.open(&symbols.path).ok()?);
        Some(symbols)
    }

    /// The first of these addresses that is in the user's code. The DLL is loaded at
    /// `base` and has `size` bytes.
    pub fn find(&self, addresses: &[u64], base: u64, size: u32) -> Option<Place> {
        // The library behind this is for one thread at a time.
        static LOCK: Mutex<()> = Mutex::new(());
        let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // Any number that nobody else uses will do for a process.
        let process: HANDLE = (&raw const LOCK).cast_mut().cast();
        let path: Vec<u16> = self.path.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: the strings end with a zero, and `process` is only used in here.
        unsafe {
            if SymInitializeW(process, null(), 0) == 0 {
                return None;
            }
            let file = path.as_ptr();
            let loaded = SymLoadModuleExW(process, null_mut(), file, null(), base, size, null(), 0);
            let place = (loaded != 0)
                .then(|| {
                    let mut lines = addresses.iter().flat_map(|&a| lines_at(process, a));
                    lines.find_map(|(file, line)| self.place(file, line))
                })
                .flatten();
            SymCleanup(process);
            place
        }
    }

    /// Nothing if this is not one of the user's files.
    fn place(&self, file: PathBuf, line: u32) -> Option<Place> {
        if line == 0 || line >= NO_LINE {
            return None;
        }
        let (folder, name) = (self.folders.iter())
            .find_map(|(folder, other)| Some((folder, below(&file, other)?)))?;
        let file = folder.join(&name);
        Some(Place { file, name, line })
    }
}

impl Drop for Symbols {
    fn drop(&mut self) {
        self.file = None;
        let _ = std::fs::remove_file(&self.path);
    }
}

/// The folder with itself, with its long name if it is like `C:\Users\SOMEBO~1`, and
/// with where it really is. Visual C++ writes long names.
fn names(folder: &str) -> Vec<(PathBuf, PathBuf)> {
    let folder = PathBuf::from(folder);
    let real = folder.canonicalize().ok().map(|real| {
        let real = real.display().to_string();
        match real.strip_prefix(r"\\?\UNC\") {
            Some(share) => PathBuf::from(format!(r"\\{share}")),
            None => PathBuf::from(real.trim_start_matches(r"\\?\")),
        }
    });
    let names = [Some(folder.clone()), long_name(&folder), real];
    let names = names.into_iter().flatten();
    names.map(|name| (folder.clone(), name)).collect()
}

fn long_name(path: &Path) -> Option<PathBuf> {
    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut long = vec![0; 32768];
    // SAFETY: the path ends with a zero, and the length is that of the buffer.
    let length =
        unsafe { GetLongPathNameW(path.as_ptr(), long.as_mut_ptr(), long.len() as u32) } as usize;
    let is_found = length > 0 && length < long.len();
    is_found.then(|| OsString::from_wide(&long[..length]).into())
}

/// The rest of the path if `file` is in `folder`. Compilers may change the case.
fn below(file: &Path, folder: &Path) -> Option<String> {
    let mut parts = file.components();
    for expected in folder.components() {
        let (part, expected) = (parts.next()?.as_os_str(), expected.as_os_str());
        if part.to_string_lossy().to_lowercase() != expected.to_string_lossy().to_lowercase() {
            return None;
        }
    }
    Some(parts.as_path().display().to_string())
}

/// The line for an address, after those of the functions that were inlined there, from
/// the inside out.
///
/// # Safety
///
/// `process` must be initialized and used by this thread only.
unsafe fn lines_at(process: HANDLE, address: u64) -> Vec<(PathBuf, u32)> {
    let new_line = || IMAGEHLP_LINEW64 {
        SizeOfStruct: size_of::<IMAGEHLP_LINEW64>() as u32,
        ..Default::default()
    };
    let mut found = Vec::new();
    let mut add = |line: &IMAGEHLP_LINEW64| {
        if line.FileName.is_null() {
            return;
        }
        // SAFETY: the library returns a string that ends with a zero.
        let name = unsafe {
            let length = (0..).take_while(|&i| *line.FileName.add(i) != 0).count();
            std::slice::from_raw_parts(line.FileName, length)
        };
        found.push((OsString::from_wide(name).into(), line.LineNumber));
    };
    let mut offset = 0;
    // SAFETY: the out-pointers are valid.
    unsafe {
        let inlined = SymAddrIncludeInlineTrace(process, address);
        let (mut context, mut index) = (0, 0);
        if inlined > 0
            && SymQueryInlineTrace(
                process,
                address,
                0,
                address,
                address,
                &mut context,
                &mut index,
            ) != 0
        {
            for context in context..context + inlined {
                let mut line = new_line();
                if SymGetLineFromInlineContextW(
                    process,
                    address,
                    context,
                    0,
                    &mut offset,
                    &mut line,
                ) != 0
                {
                    add(&line);
                }
            }
        }
        let mut line = new_line();
        if SymGetLineFromAddrW64(process, address, &mut offset, &mut line) != 0 {
            add(&line);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Storage::FileSystem::GetShortPathNameW;

    #[test]
    fn folders_have_several_names() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path().join("A long name with spaces");
        std::fs::create_dir(&folder).unwrap();
        let path: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
        let mut short = vec![0; 1024];
        // SAFETY: as in `long_name`.
        let length = unsafe { GetShortPathNameW(path.as_ptr(), short.as_mut_ptr(), 1024) };
        // Without short names on this drive, this is the long one again.
        let short = String::from_utf16(&short[..length as usize]).unwrap();
        let names = names(&short);
        assert!(names.iter().all(|(given, _)| *given == Path::new(&short)));
        let long = long_name(&folder).unwrap();
        assert!(names.iter().any(|(_, name)| *name == long), "{names:?}");
        let real = folder.canonicalize().unwrap();
        let is_real =
            |name: &PathBuf| format!(r"\\?\{}", name.display()) == real.display().to_string();
        assert!(names.iter().any(|(_, name)| is_real(name)), "{names:?}");
    }

    #[test]
    fn only_files_of_the_project_count() {
        let folder = Path::new(r"C:\Synths\One");
        let name = |file: &str| below(Path::new(file), folder);
        assert_eq!(name(r"c:\synths\one\main.cpp").unwrap(), "main.cpp");
        assert_eq!(name(r"C:\Synths\One\src\Osc.h").unwrap(), r"src\Osc.h");
        assert_eq!(name(r"C:\Synths\OneMore\main.cpp"), None);
        assert_eq!(name(r"C:\Synths"), None);
    }
}
