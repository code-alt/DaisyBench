//! The `board-check` command.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn repo_file(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path)
}

fn board_check(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_board-check"))
        .args(args)
        .output()
        .unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).unwrap()
}

/// A file name that is unique to this test run.
fn temp_file(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("board-check-{}-{name}", std::process::id()))
}

#[test]
fn good_board_exits_with_0() {
    let demo = repo_file("boards/expression_delay.json");
    let output = board_check(&["check", demo.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", stdout(&output));
    assert_eq!(stdout(&output).trim(), "0 error(s), 0 warning(s)");
}

#[test]
fn faulty_board_exits_with_1_and_reports_json() {
    let demo = std::fs::read_to_string(repo_file("boards/expression_delay.json")).unwrap();
    // Feed the knobs from 5 V instead of the module's 3.3 V output.
    let faulty = demo
        .replace(
            "\"name\": \"3V3A\",",
            "\"name\": \"5V\", \"rail_volts\": 5,",
        )
        .replace("\"U1.3V3A\",", "");
    assert_ne!(demo, faulty);
    let path = temp_file("faulty.json");
    std::fs::write(&path, faulty).unwrap();

    let output = board_check(&["check", path.to_str().unwrap(), "--json"]);
    std::fs::remove_file(&path).unwrap();
    assert_eq!(output.status.code(), Some(1));
    let report: serde_json::Value = serde_json::from_str(&stdout(&output)).unwrap();
    assert_eq!(report["passed"], false);
    let violations = report["violations"].as_array().unwrap();
    let pins: Vec<_> = violations
        .iter()
        .map(|v| v["pins"][0].as_str().unwrap())
        .collect();
    assert_eq!(pins, ["U1.A0", "U1.A1", "U1.A2", "U1.A3"]);
    assert!(violations.iter().all(|v| v["rule"] == "overvoltage"));
}

#[test]
fn wiring_to_a_missing_pin_exits_with_1() {
    let demo = std::fs::read_to_string(repo_file("boards/expression_delay.json")).unwrap();
    let path = temp_file("misnamed.json");
    std::fs::write(&path, demo.replace("\"U1.A1\"", "\"U1.A99\"")).unwrap();
    let text = board_check(&["check", path.to_str().unwrap()]);
    let json = board_check(&["check", path.to_str().unwrap(), "--json"]);
    std::fs::remove_file(&path).unwrap();

    assert_eq!(text.status.code(), Some(1));
    assert!(
        stdout(&text).contains("U1 has no pin \"A99\""),
        "{}",
        stdout(&text)
    );
    assert_eq!(json.status.code(), Some(1));
    let json: serde_json::Value = serde_json::from_str(&stdout(&json)).unwrap();
    assert_eq!(json["structure_errors"].as_array().unwrap().len(), 1);
}

#[test]
fn problems_running_exit_with_2() {
    assert_eq!(board_check(&[]).status.code(), Some(2));
    assert_eq!(board_check(&["check"]).status.code(), Some(2));
    assert_eq!(
        board_check(&["check", "a", "--fast"]).status.code(),
        Some(2)
    );
    let output = board_check(&["check", "no-such-file.json"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("no-such-file.json"));
    let output = board_check(&["check", "no-such-file.json", "--json"]);
    assert_eq!(output.status.code(), Some(2));
    let report: serde_json::Value = serde_json::from_str(&stdout(&output)).unwrap();
    assert_eq!(report["passed"], false);
    assert!(
        report["error"]
            .as_str()
            .unwrap()
            .contains("no-such-file.json")
    );
}

#[test]
fn imported_netlist_can_be_checked() {
    let netlist = repo_file("crates/board-core/tests/fixtures/knob_and_display.net");
    let board = temp_file("imported.json");
    let output = board_check(&[
        "import",
        netlist.to_str().unwrap(),
        "-o",
        board.to_str().unwrap(),
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let output = board_check(&["check", board.to_str().unwrap()]);
    std::fs::remove_file(&board).unwrap();
    assert_eq!(output.status.code(), Some(0), "{}", stdout(&output));
}

#[test]
fn pinout_lists_all_forty_pads() {
    let output = board_check(&["pinout"]);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(stdout(&output).lines().count(), 41);
    assert_eq!(board_check(&["pinout", "abacus"]).status.code(), Some(2));
}
