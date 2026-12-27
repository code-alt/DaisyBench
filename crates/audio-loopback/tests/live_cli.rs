//! The `daisybench-live` program, without touching any device.

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use audio_loopback::analysis::tone_level;
use audio_loopback::read_wav;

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

const FIRMWARE: &str = r#"
#include "daisy_seed.h"
using namespace daisy;
DaisySeed hw;
void Callback(AudioHandle::InterleavingInputBuffer in,
              AudioHandle::InterleavingOutputBuffer out, size_t size)
{
    const float knob = hw.adc.GetFloat(0);
    for(size_t i = 0; i < size; i++)
        out[i] = in[i] * knob + EXTRA;
}
int main()
{
    hw.Init();
    hw.StartLog();
    AdcChannelConfig adc;
    adc.InitSingle(seed::A0);
    hw.adc.Init(&adc, 1);
    hw.adc.Start();
    hw.StartAudio(Callback);
    hw.PrintLine("hello from the firmware");
    while(1) System::Delay(1);
}
"#;

fn project(extra: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let source = FIRMWARE.replace("EXTRA", extra);
    fs::write(dir.path().join("main.cpp"), source).unwrap();
    fs::write(dir.path().join("board.json"), BOARD).unwrap();
    let config = r#"{"board": "board.json"}"#;
    fs::write(dir.path().join("daisybench.json"), config).unwrap();
    dir
}

fn run(folder: &Path, arguments: &str, typed: &str) -> (Option<i32>, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_daisybench-live"))
        .args(arguments.split_whitespace())
        .current_dir(folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // Fails if the program has already refused its arguments.
    let _ = child.stdin.take().unwrap().write_all(typed.as_bytes());
    let output = child.wait_with_output().unwrap();
    let text = String::from_utf8_lossy(&output.stdout).into_owned()
        + &String::from_utf8_lossy(&output.stderr);
    (output.status.code(), text)
}

#[test]
fn plays_records_and_takes_commands() {
    let dir = project("0.f");
    let curves = r#"{"RV1": {"points": [[0, 0.5]]}}"#;
    fs::write(dir.path().join("curves.json"), curves).unwrap();
    let options = "--output off --input sine --input-gain 6.0206 --seconds 8 --record out.wav";
    let (status, text) = run(
        dir.path(),
        &format!(". {options} --automation curves.json"),
        "show\nmidi 90 3c 64\nmidi 3c\nRV7=1\nwhat\nvolume -20\n",
    );
    assert_eq!(status, Some(0), "{text}");
    for expected in [
        "Running silently at 48000 Hz",
        "Built and loaded",
        "firmware: hello from the firmware",
        "RV1 = 0.500",
        "midi in: 90 3c 64",
        "expected a message in hexadecimal",
        "no control called RV7; it has RV1",
        "\"what\" is not a command",
        "dropouts: 0 in, 0 out",
    ] {
        assert!(text.contains(expected), "{expected}: {text}");
    }
    // A sine at 0.25, doubled, through the knob at one half. The volume only
    // changes what is heard, not what is recorded.
    let (frames, rate) = read_wav(dir.path().join("out.wav")).unwrap();
    assert_eq!(rate, 48_000);
    assert!(frames.len() > 48_000, "{}", frames.len());
    let left: Vec<f32> = frames[frames.len() - 24_000..]
        .iter()
        .map(|f| f[0])
        .collect();
    let level = tone_level(&left, 440.0, 48_000.0);
    assert!((level - 0.25).abs() < 0.003, "{level}");
}

#[test]
fn misbehaving_firmware_ends_with_status_1() {
    let dir = project("std::sqrt(-1.f - knob)");
    let (status, text) = run(dir.path(), ". --output off --seconds 6", "");
    assert_eq!(status, Some(1), "{text}");
    assert!(text.contains("samples were NaN"), "{text}");

    fs::write(
        dir.path().join("main.cpp"),
        "int main() { return nothing; }",
    )
    .unwrap();
    let (status, text) = run(dir.path(), ". --output off --seconds 4", "");
    assert_eq!(status, Some(1), "{text}");
    assert!(text.contains("main.cpp(1): error: "), "{text}");
    assert!(text.contains("'nothing'"), "{text}");
}

#[test]
fn quitting_does_not_wait() {
    let dir = project("0.f");
    let started = std::time::Instant::now();
    let (status, text) = run(dir.path(), ". --output off --seconds 60", "quit\n");
    assert_eq!(status, Some(1), "nothing was running yet: {text}");
    assert!(started.elapsed().as_secs() < 30);
}

#[test]
fn mistakes_exit_with_status_2() {
    let dir = project("0.f");
    fs::write(dir.path().join("bad.json"), r#"{"RV1": {"wobble": 1}}"#).unwrap();
    for (arguments, complaint) in [
        ("", "no project"),
        (". --colour", "unknown option --colour"),
        (". --volume loud", "--volume: bad number"),
        (". --buffer 1", "16 to 8192"),
        (". --input-channel 3", "1, 2 or both"),
        (". --output no_such_device", "no audio output is called"),
        (
            ". --output off --input no_such_device",
            "no audio input is called",
        ),
        (". --output off --input missing.wav", "missing.wav"),
        (
            ". --output off --midi-in no_such_port",
            "no MIDI input is called",
        ),
        (". --output off --automation bad.json", "bad.json"),
        (". --output off --set RV7=1", "no control called RV7"),
        (". --output off --board nowhere.json", "nowhere.json"),
    ] {
        let (status, text) = run(dir.path(), arguments, "");
        assert_eq!(status, Some(2), "{arguments}: {text}");
        assert!(text.contains(complaint), "{arguments}: {text}");
    }
}

#[test]
fn devices_can_be_listed() {
    let (status, text) = run(Path::new("."), "--list", "");
    assert_eq!(status, Some(0), "{text}");
    for title in [
        "Audio outputs:",
        "Audio inputs:",
        "MIDI inputs:",
        "MIDI outputs:",
    ] {
        assert!(text.contains(title), "{text}");
    }
}
