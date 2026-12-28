//! Editing source code while the audio keeps running.

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

use mcu_runtime::{
    AudioEngine, BuildState, DiagnosticLevel, HotReloader, LogSource, MainState, McuIo, Project,
    Session, Status, SwapError, Toolchain,
};

/// Outputs a constant, so that levels show which version is playing.
fn source(level: &str) -> String {
    format!(
        r#"
#include "daisy_seed.h"
#include "level.h"
using namespace daisy;
DaisySeed hw;
void Callback(AudioHandle::InterleavingInputBuffer in,
              AudioHandle::InterleavingOutputBuffer out, size_t size)
{{
    for(size_t i = 0; i < size; i++)
        out[i] = LEVEL {level};
}}
int main()
{{
    hw.Init();
    hw.StartAudio(Callback);
    while(1) System::Delay(1);
}}
"#
    )
}

fn project(level: &str) -> (tempfile::TempDir, Project) {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("main.cpp"), source("")).unwrap();
    set_level(dir.path(), level);
    let project = Project::open(dir.path()).unwrap();
    (dir, project)
}

fn set_level(dir: &Path, level: &str) {
    fs::write(dir.join("level.h"), format!("#define LEVEL {level}\n")).unwrap();
}

fn render(engine: &mut AudioEngine, frames: usize) -> Vec<f32> {
    let mut output = vec![0.0; 2 * frames];
    let input = vec![0.0; 2 * frames];
    // Odd sizes, as audio devices do not know about firmware blocks.
    for (input, output) in input.chunks(2 * 37).zip(output.chunks_mut(2 * 37)) {
        engine.process(input, output);
    }
    output
}

#[test]
fn versions_are_crossfaded() {
    let (dir, project) = project("0.25f");
    let io = McuIo::new(3.3);
    let (mut session, mut engine) = Session::new(io, Toolchain::find().unwrap(), project);
    assert!(render(&mut engine, 100).iter().all(|&s| s == 0.0));
    assert_eq!(engine.firmware_rate(), None);

    session.rebuild().unwrap();
    render(&mut engine, 2000);
    assert!(render(&mut engine, 1000).iter().all(|&s| s == 0.25));
    assert_eq!(engine.firmware_rate(), Some(48000.0));

    set_level(dir.path(), "0.75f");
    let swap = session.rebuild().unwrap();
    assert!(swap.format.running);
    let output = render(&mut engine, 2000);
    assert_eq!(output[0], 0.25);
    assert_eq!(output[output.len() - 1], 0.75);
    // No gap and no click: 0.5 spread over 20 ms is about 0.0005 per frame.
    for pair in output.chunks(2).collect::<Vec<_>>().windows(2) {
        assert!((pair[1][0] - pair[0][0]).abs() < 0.002, "{pair:?}");
        assert!(pair[1][0] > 0.2);
    }
    session.poll();
    assert_eq!(session.main_state(), Some(MainState::Running));
}

#[test]
fn mistakes_leave_the_old_version_running() {
    let (dir, project) = project("0.25f");
    let io = McuIo::new(3.3);
    let (mut session, mut engine) = Session::new(io, Toolchain::find().unwrap(), project);
    session.rebuild().unwrap();
    render(&mut engine, 2000);

    set_level(dir.path(), "undeclared_level");
    let Err(SwapError::Build(error)) = session.rebuild() else {
        panic!("should not compile");
    };
    let diagnostic = &error.diagnostics()[0];
    assert_eq!(diagnostic.level, DiagnosticLevel::Error);
    assert!(diagnostic.message.contains("undeclared_level"));
    assert_eq!(
        diagnostic.file.as_deref(),
        Some(&*dir.path().join("main.cpp"))
    );
    assert_eq!(diagnostic.line, Some(10));
    assert!(render(&mut engine, 1000).iter().all(|&s| s == 0.25));
    assert_eq!(session.main_state(), Some(MainState::Running));

    fs::write(dir.path().join("main.cpp"), "void f() {}").unwrap();
    let error = session.rebuild().unwrap_err().to_string();
    assert!(error.contains("no main()"), "{error}");

    fs::write(
        dir.path().join("main.cpp"),
        "int main() { *(volatile int*)0 = 1; }",
    )
    .unwrap();
    let error = session.rebuild().unwrap_err();
    assert!(
        matches!(&error, SwapError::Crashed(crash) if crash.first.contains("access violation")),
        "{error}"
    );
    assert!(
        error.to_string().ends_with("at main.cpp, line 1"),
        "{error}"
    );
}

#[test]
fn a_block_size_change_does_not_upset_the_engine() {
    let (dir, project) = project("0.25f");
    let io = McuIo::new(3.3);
    let (mut session, mut engine) = Session::new(io, Toolchain::find().unwrap(), project);
    session.rebuild().unwrap();
    render(&mut engine, 2000);
    let changed = source("").replace("hw.StartAudio", "hw.SetAudioBlockSize(256); hw.StartAudio");
    fs::write(dir.path().join("main.cpp"), changed).unwrap();
    session.rebuild().unwrap();
    render(&mut engine, 2000);
    assert!(render(&mut engine, 1000).iter().all(|&s| s == 0.25));
}

fn wait_for(reloader: &HotReloader, what: &str, done: impl Fn(&Status) -> bool) -> Status {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let status = reloader.status();
        if done(&status) {
            return status;
        }
        assert!(Instant::now() < deadline, "no {what}: {status:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn saving_a_file_is_enough() {
    let (dir, project) = project("0.25f");
    let io = McuIo::new(3.3);
    let (session, mut engine) = Session::new(io.clone(), Toolchain::find().unwrap(), project);
    let reloader = HotReloader::spawn(session);

    // Stands in for the sound card: a block every millisecond, whatever happens.
    let playing = Arc::new(AtomicBool::new(true));
    let audio = std::thread::spawn({
        let playing = playing.clone();
        move || {
            let mut levels = Vec::new();
            let mut slowest = Duration::ZERO;
            while playing.load(Relaxed) {
                let started = Instant::now();
                let block = render(&mut engine, 48);
                slowest = slowest.max(started.elapsed());
                levels.push(block[95]);
                std::thread::sleep(Duration::from_millis(1));
            }
            (levels, slowest)
        }
    });

    wait_for(&reloader, "first build", |s| s.swaps == 1);
    std::thread::sleep(Duration::from_millis(100));

    set_level(dir.path(), "nonsense");
    let failed = wait_for(&reloader, "failure", |s| s.build == BuildState::Failed);
    assert!(failed.error.unwrap().contains("nonsense"));
    assert_eq!(failed.main_state, Some(MainState::Running));

    set_level(dir.path(), "0.75f");
    let fixed = wait_for(&reloader, "second build", |s| s.swaps == 2);
    assert_eq!(fixed.build, BuildState::Current);
    assert_eq!(fixed.error, None);

    reloader.set_watching(false);
    set_level(dir.path(), "0.5f");
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(reloader.status().swaps, 2, "not watching");
    reloader.rebuild();
    wait_for(&reloader, "requested build", |s| s.swaps == 3);
    std::thread::sleep(Duration::from_millis(100));

    playing.store(false, Relaxed);
    let (levels, slowest) = audio.join().unwrap();
    assert_eq!(*levels.last().unwrap(), 0.5);
    // Once playing, it never falls silent.
    let first = levels.iter().position(|&l| l == 0.25).unwrap();
    assert!(levels[first..].iter().all(|&l| l > 0.2));
    assert!(levels.contains(&0.75));
    // Loading and unloading happen elsewhere. Generous, because the test
    // machine may be busy compiling.
    assert!(slowest < Duration::from_millis(100), "{slowest:?}");

    let log = io.log_since(0);
    let errors = log.iter().filter(|l| l.source == LogSource::Error);
    assert_eq!(errors.count(), 1);
}
