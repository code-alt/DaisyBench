//! The program as scripts and AI tools use it.

use std::path::Path;
use std::process::{Command, Output};

use audio_loopback::NewProject;

fn daisybench(folder: &Path, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_daisybench"))
        .args(arguments)
        .current_dir(folder)
        .output()
        .unwrap()
}

/// A dialog would never be answered, and this test would hang.
#[test]
fn it_talks_to_the_console() {
    let dir = tempfile::tempdir().unwrap();
    let output = daisybench(dir.path(), &["--help"]);
    assert_eq!(output.status.code(), Some(0));
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("--screenshot"), "{text}");

    for (arguments, complaint) in [
        (&["--colour"][..], "unknown option --colour"),
        (&["--screenshot"], "needs a value"),
        (&["nowhere", "--screenshot", "a.png"], "nowhere"),
    ] {
        let output = daisybench(dir.path(), arguments);
        assert_eq!(output.status.code(), Some(2), "{arguments:?}");
        let text = String::from_utf8_lossy(&output.stderr);
        assert!(text.contains(complaint), "{arguments:?}: {text}");
    }
}

#[test]
#[ignore = "opens a window for a few seconds"]
fn it_takes_pictures() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("synth");
    NewProject::default().create(&project).unwrap();
    let output = daisybench(&project, &[".", "--screenshot", "board.png"]);
    let text = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(0), "{text}");
    let picture = std::fs::read(project.join("board.png")).unwrap();
    assert!(picture.starts_with(b"\x89PNG") && picture.len() > 20_000);

    // Broken firmware still gives a picture, with the errors in it.
    std::fs::write(project.join("main.cpp"), "int main() { return nothing; }").unwrap();
    let output = daisybench(&project, &[".", "--screenshot", "broken.png"]);
    assert_eq!(output.status.code(), Some(0));
    assert!(project.join("broken.png").exists());

    // The file cannot be written.
    let output = daisybench(&project, &[".", "--screenshot", "no/folder.png"]);
    assert_eq!(output.status.code(), Some(1));
    let text = String::from_utf8_lossy(&output.stderr);
    assert!(text.contains("cannot write"), "{text}");
}
