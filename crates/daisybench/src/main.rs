//! The `daisybench` program. See `--help`.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::mpsc::{Receiver, channel};

use daisybench::settings::Settings;
use daisybench::{App, Options, Screenshot};
use eframe::egui::{IconData, ViewportBuilder};
use mcu_runtime::Project;
use rfd::{MessageDialog, MessageLevel};
use windows_sys::Win32::System::Console::{
    ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
};

const HELP: &str = "\
A virtual workbench for Daisy Seed boards and firmware.

Usage:
  daisybench [project] [options]

[project] is a folder with C++ source code or a single .cpp file. Without it,
the last project is opened.

Options:
  --board <file>   use another board.json
  --silent         do not open an audio device
  --settings <file>
                   keep settings in this file instead of the user's folder
  --screenshot <png>
                   take a picture of the window once the firmware runs, and close
                   it again; silent, and leaves the settings alone. In PowerShell,
                   add \"| Out-String\" to wait for it.
  -h, --help       show this help
";

/// How a screenshot went.
type Pictures = Receiver<Result<(), String>>;

fn parse(
    mut arguments: impl Iterator<Item = String>,
) -> Result<(Options, Option<Pictures>), String> {
    let mut options = Options {
        settings: Settings::default_path(),
        ..Default::default()
    };
    let mut pictures = None;
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--board" => {
                let path = arguments.next().ok_or("--board needs a value")?;
                options.board = Some(path.into());
            }
            "--settings" => {
                let path = arguments.next().ok_or("--settings needs a value")?;
                options.settings = Some(path.into());
            }
            "--screenshot" => {
                let path = arguments.next().ok_or("--screenshot needs a value")?;
                let (done, results) = channel();
                options.screenshot = Some(Screenshot {
                    path: path.into(),
                    done,
                });
                pictures = Some(results);
            }
            "--silent" => options.silent = true,
            _ if argument.starts_with('-') => return Err(format!("unknown option {argument}")),
            _ if options.project.is_none() => options.project = Some(argument.into()),
            _ => return Err(format!("unexpected argument {argument}")),
        }
    }
    if let Some(project) = &mut options.project {
        // It is remembered, and the next start may be from another folder.
        *project = std::path::absolute(&*project).map_err(|e| e.to_string())?;
    }
    if options.screenshot.is_some() {
        options.silent = true;
        options.settings = None;
        if let Some(project) = &options.project {
            Project::open(project).map_err(|e| e.to_string())?;
        }
    }
    let first_time = options.settings.as_deref().is_none_or(|p| !p.exists());
    if options.project.is_none() && first_time {
        options.project = demo();
    }
    Ok((options, pictures))
}

/// The demo, if this program was built in the repository.
fn demo() -> Option<PathBuf> {
    let program = std::env::current_exe().ok()?;
    let mut demos = program
        .ancestors()
        .map(|folder| folder.join("firmware/expression_delay"));
    demos.find(|demo| demo.is_dir())
}

/// A daisy.
fn icon() -> IconData {
    const SIZE: u32 = 64;
    let mut rgba = Vec::new();
    for y in 0..SIZE {
        for x in 0..SIZE {
            let middle = (SIZE - 1) as f32 / 2.0;
            let (x, y) = ((x as f32 - middle) / middle, (y as f32 - middle) / middle);
            let (radius, angle) = (x.hypot(y), y.atan2(x));
            let petal = 0.72 + 0.26 * (8.0 * angle).cos();
            rgba.extend(if radius < 0.3 {
                [0xff, 0xc8, 0x2e, 0xff]
            } else if radius < petal {
                [0xf4, 0xf7, 0xfa, 0xff]
            } else {
                [0; 4]
            });
        }
    }
    IconData {
        rgba,
        width: SIZE,
        height: SIZE,
    }
}

/// Windows does not give this program a console, except in development builds.
/// It can use that of the program that started it, unless that is the desktop.
fn has_console() -> bool {
    let is_open = |stream| {
        // SAFETY: takes no pointers.
        let handle = unsafe { GetStdHandle(stream) };
        !handle.is_null() && handle as isize != -1
    };
    // SAFETY: takes no pointers.
    (is_open(STD_OUTPUT_HANDLE) && is_open(STD_ERROR_HANDLE))
        || unsafe { AttachConsole(ATTACH_PARENT_PROCESS) } != 0
}

/// A dialog would keep scripts waiting forever, so it is the last resort.
fn tell(text: &str, level: MessageLevel) {
    if has_console() {
        if matches!(level, MessageLevel::Error) {
            eprintln!("{text}");
        } else {
            println!("{text}");
        }
    } else {
        let dialog = MessageDialog::new().set_title("DaisyBench");
        dialog.set_level(level).set_description(text).show();
    }
}

fn main() -> ExitCode {
    daisy_link::driver::install_if_asked();
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if arguments.iter().any(|a| a == "-h" || a == "--help") {
        tell(HELP, MessageLevel::Info);
        return ExitCode::SUCCESS;
    }
    let (options, pictures) = match parse(arguments.into_iter()) {
        Ok(parsed) => parsed,
        Err(message) => {
            tell(&format!("error: {message}\n\n{HELP}"), MessageLevel::Error);
            return ExitCode::from(2);
        }
    };
    let picture = options.screenshot.as_ref().map(|s| s.path.clone());
    let window = ViewportBuilder::default()
        // Leaves the keyboard to what the user is doing.
        .with_active(picture.is_none())
        .with_inner_size([1440.0, 900.0])
        .with_min_inner_size([900.0, 660.0])
        .with_icon(icon());
    let native = eframe::NativeOptions {
        viewport: window,
        ..Default::default()
    };
    let start = move |cc: &eframe::CreationContext| -> eframe::Result<_, _> {
        Ok(Box::new(App::new(&cc.egui_ctx, options)) as Box<dyn eframe::App>)
    };
    let mut result =
        eframe::run_native("DaisyBench", native, Box::new(start)).map_err(|e| e.to_string());
    if let (Ok(()), Some(pictures), Some(path)) = (&result, pictures, picture) {
        let closed = Err("the window was closed before the picture was taken".to_owned());
        result = pictures.try_recv().unwrap_or(closed);
        if result.is_ok() {
            tell(&format!("saved {}", path.display()), MessageLevel::Info);
        }
    }
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tell(&format!("error: {error}"), MessageLevel::Error);
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn parsed(line: &str) -> Result<Options, String> {
        parse(line.split_whitespace().map(str::to_owned)).map(|(options, _)| options)
    }

    #[test]
    fn arguments_are_understood() {
        let options = parsed("some/synth --board b.json --silent --settings s.json").unwrap();
        assert!(options.project.unwrap().is_absolute());
        assert_eq!(options.board.unwrap(), Path::new("b.json"));
        assert_eq!(options.settings.unwrap(), Path::new("s.json"));
        assert!(options.silent);
        let first_time = parsed("--settings does/not/exist.json").unwrap();
        assert!(first_time.project.unwrap().ends_with("expression_delay"));
        let picture = parsed("--screenshot board.png").unwrap();
        assert!(picture.silent && picture.settings.is_none());
        assert_eq!(picture.screenshot.unwrap().path, Path::new("board.png"));
        assert!(parsed("no/such/folder --screenshot board.png").is_err());
        assert!(parsed("--loud").is_err());
        assert!(parsed("a b").is_err());
        assert!(parsed("--board").is_err());
    }
}
