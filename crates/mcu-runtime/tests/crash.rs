//! Crashes name the line of the user's code where they happened.

mod common;

use std::fs;
use std::ops::RangeInclusive;
use std::path::Path;

use common::Rig;
use mcu_runtime::{
    ClockMode, DiagnosticLevel, FaultKind, MainState, McuIo, Project, Session, SwapError,
    Toolchain, start,
};

const A0: u16 = 2 * 16;
const MAIN: &str = include_str!("firmware/crash.cpp");
const HEADER: &str = include_str!("firmware/crash_voice.h");
const SOURCE: &str = include_str!("firmware/crash_voice.cpp");

fn write_project(folder: &Path) -> Project {
    fs::create_dir_all(folder.join("voices")).unwrap();
    fs::write(folder.join("main.cpp"), MAIN).unwrap();
    fs::write(folder.join("voices/voice.h"), HEADER).unwrap();
    fs::write(folder.join("voices/voice.cpp"), SOURCE).unwrap();
    Project::open(folder).unwrap()
}

/// From the first to the last line that ends with this number in a comment.
fn lines_of(text: &str, way: u32) -> RangeInclusive<u32> {
    let mark = format!("// {way}");
    let is_marked = |(line, text): (u32, &str)| text.ends_with(&mark).then_some(line);
    let marked: Vec<u32> = (1..).zip(text.lines()).filter_map(is_marked).collect();
    marked[0]..=*marked.last().unwrap()
}

fn line_of(text: &str, way: u32) -> u32 {
    *lines_of(text, way).start()
}

#[test]
fn crashes_name_the_line() {
    let dir = tempfile::tempdir().unwrap();
    let project = write_project(&dir.path().join("Größe, 1"));
    let build = Toolchain::find().unwrap().build(&project).unwrap();
    for way in 0..=15 {
        let io = McuIo::new(3.3);
        io.set_input(A0, f64::from(way) * 0.1);
        let mut rig = Rig::start(&build, io);
        rig.blocks(2);
        let fault = rig.main_loop.crash().unwrap_or_else(|| panic!("{way}"));
        let (name, text) = match way {
            1 => ("voices\\voice.cpp", SOURCE),
            10 => ("voices\\voice.h", HEADER),
            _ => ("main.cpp", MAIN),
        };
        let place = fault.place.as_ref();
        let place = place.unwrap_or_else(|| panic!("{way}: {fault}"));
        assert_eq!(place.name.replace('/', "\\"), name, "{way}: {fault}");
        assert!(lines_of(text, way).contains(&place.line), "{way}: {fault}");
        assert!(place.file.is_file(), "{place:?}");
        let reason = match way {
            0..=3 | 7 | 9..=11 | 15 => "access violation",
            4 | 12..=14 => "uncaught C++ exception",
            5 => "division by zero",
            6 => "breakpoint",
            _ => "stack overflow",
        };
        assert!(fault.first.contains(reason), "{way}: {fault}");
        let end = format!(" at {}, line {}", place.name, place.line);
        assert!(fault.to_string().ends_with(&end), "{fault}");
    }
}

#[test]
fn the_place_is_known_after_the_build_is_gone() {
    let dir = tempfile::tempdir().unwrap();
    let project = write_project(dir.path());
    let io = McuIo::new(3.3);
    io.set_input(A0, 0.9);
    let build = Toolchain::find().unwrap().build(&project).unwrap();
    let (main_loop, mut audio) = start(build.dll(), &io, ClockMode::Lockstep).unwrap();
    drop(build);
    main_loop.run_until_audio(1_000_000, || ());
    audio.process(|block| block.fill(0.0));
    let fault = main_loop.crash().unwrap();
    assert_eq!(fault.kind, FaultKind::Crash);
    assert_eq!(fault.place.unwrap().line, line_of(MAIN, 9));
}

#[test]
fn crashes_at_the_start_are_listed_like_errors() {
    let dir = tempfile::tempdir().unwrap();
    let project = write_project(dir.path());
    let io = McuIo::new(3.3);
    let (mut session, _engine) = Session::new(io, Toolchain::find().unwrap(), project);
    let Err(SwapError::Crashed(crash)) = session.rebuild() else {
        panic!("should crash");
    };
    let diagnostic = crash.diagnostic().unwrap();
    assert_eq!(diagnostic.level, DiagnosticLevel::Error);
    assert_eq!(diagnostic.line, Some(line_of(MAIN, 0)));
    assert_eq!(diagnostic.file.unwrap(), dir.path().join("main.cpp"));
}

#[test]
fn main_may_end_without_a_return() {
    let dir = tempfile::tempdir().unwrap();
    let main = "#include \"daisy_seed.h\"\nint main()\n{\n    daisy::System::Delay(1);\n}\n";
    fs::write(dir.path().join("main.cpp"), main).unwrap();
    let project = Project::open(dir.path()).unwrap();
    let build = Toolchain::find().unwrap().build(&project).unwrap();
    let rig = Rig::start(&build, McuIo::new(3.3));
    assert_eq!(rig.main_loop.state(), MainState::Returned);
    assert!(rig.main_loop.crash().is_none());
}
