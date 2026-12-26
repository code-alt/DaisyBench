//! The `daisybench-test` program.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

const BOARD: &str = r#"{
  "schema_version": 1,
  "name": "bare",
  "mcu": {"ref": "U1", "profile": "daisy_seed", "pins": {"A0": {"mode": "adc"}}},
  "components": [{"ref": "RV1", "type": "potentiometer"}],
  "nets": [
    {"name": "GND", "rail_volts": 0, "pins": ["U1.DGND", "U1.AGND", "RV1.a"]},
    {"name": "VIN", "rail_volts": 9, "pins": ["U1.VIN"]},
    {"name": "3V3A", "pins": ["U1.3V3A", "RV1.b"]},
    {"name": "LEVEL", "pins": ["RV1.wiper", "U1.A0"]}
  ]
}"#;

/// Firmware whose output is `input * EXPRESSION`, where `knob` is RV1.
fn project(expression: &str) -> tempfile::TempDir {
    let source = format!(
        r#"
#include "daisy_seed.h"
using namespace daisy;
DaisySeed hw;
void Callback(AudioHandle::InterleavingInputBuffer in,
              AudioHandle::InterleavingOutputBuffer out, size_t size)
{{
    const float knob = hw.adc.GetFloat(0);
    for(size_t i = 0; i < size; i++)
        out[i] = in[i] * ({expression});
}}
int main()
{{
    hw.Init();
    AdcChannelConfig adc;
    adc.InitSingle(seed::A0);
    hw.adc.Init(&adc, 1);
    hw.adc.Start();
    hw.StartAudio(Callback);
    while(1) System::Delay(1);
}}
"#
    );
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("main.cpp"), source).unwrap();
    fs::write(dir.path().join("board.json"), BOARD).unwrap();
    fs::write(
        dir.path().join("daisybench.json"),
        r#"{"board": "board.json"}"#,
    )
    .unwrap();
    dir
}

fn run(folder: &Path, arguments: &[&str]) -> (Output, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_daisybench-test"))
        .args(arguments)
        .current_dir(folder)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout).into_owned()
        + &String::from_utf8_lossy(&output.stderr);
    (output, text)
}

#[test]
fn good_firmware_passes() {
    let dir = project("knob");
    let (output, text) = run(dir.path(), &["."]);
    assert_eq!(output.status.code(), Some(0), "{text}");
    assert!(text.contains("6 passed, 0 failed"), "{text}");
}

#[test]
fn every_kind_of_bad_output_fails() {
    for (expression, complaint) in [
        ("std::sqrt(-1.0f - knob)", "NaN"),
        ("1e30f * 1e30f * (1.0f + knob)", "infinite"),
        ("1e-39f", "denormal"),
        ("9.0f", "clipped"),
        ("float(std::vector<float>(size).size())", "heap"),
    ] {
        let dir = project(expression);
        let (output, text) = run(dir.path(), &[".", "--filter", "noise"]);
        assert_eq!(output.status.code(), Some(1), "{expression}: {text}");
        assert!(text.contains(complaint), "{expression}: {text}");
    }
}

#[test]
fn results_are_available_as_json_and_wav() {
    let dir = project("knob");
    fs::write(
        dir.path().join("tests.json"),
        r#"{
            "baseline": false,
            "tests": [
                {"name": "half", "input": {"sine": {"hz": 1000, "level": 0.5}},
                 "checks": [{"measure": "peak_db", "min": -12.1, "max": -12.0}]},
                {"name": "too loud: 1/2", "input": {"sine": {"hz": 1000, "level": 0.5}},
                 "checks": [{"measure": "peak_db", "max": -20}]}
            ]
        }"#,
    )
    .unwrap();
    let (output, text) = run(dir.path(), &[".", "--json", "--save", "out"]);
    assert_eq!(output.status.code(), Some(1), "{text}");
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["passed"], false);
    assert_eq!(report["tests"][0]["passed"], true);
    assert_eq!(report["tests"][0]["run"]["sample_rate"], 48000.0);
    let failure = report["tests"][1]["failures"][0].as_str().unwrap();
    assert!(failure.contains("should be at most -20"), "{failure}");
    let (frames, rate) = audio_loopback::read_wav(dir.path().join("out/half.wav")).unwrap();
    assert_eq!((frames.len(), rate), (48000, 48000));
    assert!(dir.path().join("out/too loud_ 1_2.wav").exists());
}

#[test]
fn files_can_be_processed() {
    let dir = project("knob");
    let input = [[0.5, -0.5]; 480];
    audio_loopback::write_wav(dir.path().join("in.wav"), &input, 48000).unwrap();
    let arguments = [
        "render", ".", "--in", "in.wav", "--out", "out.wav", "--set", "RV1=1", "--tail", "0.01",
    ];
    let (output, text) = run(dir.path(), &arguments);
    assert_eq!(output.status.code(), Some(0), "{text}");
    let (frames, _) = audio_loopback::read_wav(dir.path().join("out.wav")).unwrap();
    assert_eq!(frames.len(), 960);
    assert!((frames[100][0] - 0.4995).abs() < 1e-3, "{:?}", frames[100]);
    assert_eq!(frames[100][0], -frames[100][1]);
    assert_eq!(frames[500], [0.0, 0.0]);
}

#[test]
fn mistakes_exit_with_status_2() {
    let dir = project("knob");
    fs::write(
        dir.path().join("tests.json"),
        r#"{"tests": [{"name": "x", "controls": {"RV7": 1}}]}"#,
    )
    .unwrap();
    for (arguments, complaint) in [
        (&[][..], "no project"),
        (&[".", "--colour"], "unknown option --colour"),
        (&["missing"], "missing"),
        (&[".", "--board", "nowhere.json"], "nowhere.json"),
        (&[".", "--filter", "x"], "no control called RV7; it has RV1"),
        (&[".", "--filter", "zzz"], "no test matches"),
        (&["render", "."], "needs --in and --out"),
        (
            &["render", ".", "--in", "a", "--out", "b", "--set", "RV1"],
            "CONTROL=NUMBER",
        ),
    ] {
        let (output, text) = run(dir.path(), arguments);
        assert_eq!(output.status.code(), Some(2), "{arguments:?}: {text}");
        assert!(text.contains(complaint), "{arguments:?}: {text}");
    }
    fs::write(dir.path().join("main.cpp"), "int main() { return x; }").unwrap();
    let (output, text) = run(dir.path(), &["."]);
    assert_eq!(output.status.code(), Some(2), "{text}");
    assert!(
        text.contains("main.cpp(1): error: 'x': undeclared"),
        "{text}"
    );
}

#[test]
fn a_disagreement_about_pins_is_a_failure() {
    let dir = project("knob");
    let board = BOARD.replace(
        r#""A0": {"mode": "adc"}"#,
        r#""A0": {"mode": "adc"}, "D7": {"mode": "gpio_in", "pull": "up"}"#,
    );
    fs::write(dir.path().join("board.json"), board).unwrap();
    let (output, text) = run(dir.path(), &[".", "--filter", "silence"]);
    assert_eq!(output.status.code(), Some(1), "{text}");
    assert!(
        text.contains("D7: gpio_in with pull-up on the board but unused in the firmware"),
        "{text}"
    );
}
