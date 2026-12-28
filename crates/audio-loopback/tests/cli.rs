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
        (&[".", "--seconds", "1"], "--seconds does not apply here"),
        (&["inspect", ".", "--input", "loud"], "expected off, sine"),
        (&["inspect", ".", "--input", "sine:x"], "bad frequency"),
        (&["inspect", ".", "--midi", "90 3c 64z"], "hexadecimal"),
        (&["inspect", ".", "--seconds", "-1"], "bad number"),
        (&["inspect", ".", "--seconds", "0"], "above 0"),
        (&["inspect", ".", "--test", "zzz"], "no test has a name"),
        (&["inspect", ".", "--set", "RV9=1"], "no control called RV9"),
        (
            &["schema", "board"],
            "there are schemas for: tests, project",
        ),
        (&["new"], "no folder given"),
        (&["new", "."], "already contains main.cpp"),
        (&["new", "a", "--without", "tests,glue"], "no part \"glue\""),
        (&[".", "--bare"], "--bare does not apply here"),
        (
            &["new", "x", "--starter", "kazoo"],
            "there is no \"kazoo\"; there is volume, bare",
        ),
        (
            &["render", ".", "--in", "a", "--out", "b", "--set", "RV1"],
            "CONTROL=NUMBER",
        ),
    ] {
        let (output, text) = run(dir.path(), arguments);
        assert_eq!(output.status.code(), Some(2), "{arguments:?}: {text}");
        assert!(text.contains(complaint), "{arguments:?}: {text}");
    }
    fs::write(
        dir.path().join("main.cpp"),
        "int main() { return nothing; }",
    )
    .unwrap();
    let (output, text) = run(dir.path(), &["."]);
    assert_eq!(output.status.code(), Some(2), "{text}");
    assert!(
        text.contains("main.cpp(1): error: ") && text.contains("'nothing'"),
        "{text}"
    );
}

fn json(output: &Output) -> serde_json::Value {
    let text = String::from_utf8_lossy(&output.stdout);
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{e}: {text}"))
}

/// Programs that ask for JSON get it whatever happens.
#[test]
fn errors_are_available_as_json() {
    let dir = project("knob");
    let (output, _) = run(dir.path(), &["missing", "--json"]);
    assert_eq!(output.status.code(), Some(2));
    let report = json(&output);
    assert_eq!(report["passed"], false);
    assert!(report["error"].as_str().unwrap().contains("missing"));
    assert_eq!(report["diagnostics"], serde_json::json!([]));

    let (output, _) = run(dir.path(), &[".", "--colour", "--json"]);
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(json(&output)["error"], "unknown option --colour");

    fs::write(
        dir.path().join("main.cpp"),
        "\nint main() { return nothing; }",
    )
    .unwrap();
    for arguments in [&[".", "--json"][..], &["inspect", ".", "--json"]] {
        let (output, _) = run(dir.path(), arguments);
        assert_eq!(output.status.code(), Some(2));
        let report = json(&output);
        let first = &report["diagnostics"][0];
        assert_eq!(first["level"], "error");
        assert_eq!(first["line"], 2);
        assert!(first["file"].as_str().unwrap().ends_with("main.cpp"));
        assert!(first["message"].as_str().unwrap().contains("'nothing'"));
    }
}

#[test]
fn a_run_can_be_inspected() {
    let dir = project("knob");
    let arguments = [
        "inspect",
        ".",
        "--set",
        "RV1=0.5",
        "--input",
        "sine:1000",
        "--seconds",
        "0.5",
        "--json",
    ];
    let (output, text) = run(dir.path(), &arguments);
    assert_eq!(output.status.code(), Some(0), "{text}");
    let report = json(&output);
    let near = |value: &serde_json::Value, expected: f64, tolerance: f64| {
        let value = value.as_f64().unwrap_or(f64::NAN);
        assert!((value - expected).abs() < tolerance, "{value} {expected}");
    };
    assert_eq!(report["passed"], true);
    assert_eq!(report["problems"], serde_json::json!([]));
    near(&report["input"]["left"]["peak_db"], -12.04, 0.01);
    near(&report["output"]["right"]["peak_db"], -18.06, 0.01);
    near(&report["output"]["left"]["loudest_hz"], 1000.0, 1.0);
    let over_time = report["output"]["left"]["rms_db_over_time"].as_array();
    assert_eq!(over_time.unwrap().len(), 10);
    near(&report["net_volts"]["LEVEL"], 1.65, 0.01);
    near(&report["controls"]["RV1"], 0.5, 1e-9);
    assert_eq!(report["pins"]["A0"]["mode"], "adc");

    // Silence has no level and no pitch, and people get text.
    let (output, _) = run(dir.path(), &["inspect", ".", "--json"]);
    let left = &json(&output)["output"]["left"];
    assert!(left["peak_db"].is_null() && left["loudest_hz"].is_null());
    let (output, text) = run(dir.path(), &["inspect", "."]);
    assert_eq!(output.status.code(), Some(0), "{text}");
    assert!(text.contains("LEVEL         1.65 V"), "{text}");

    // Something is wrong with this one.
    let dir = project("9.0f");
    let (output, _) = run(dir.path(), &["inspect", ".", "--input", "noise", "--json"]);
    assert_eq!(output.status.code(), Some(1));
    let report = json(&output);
    assert_eq!(report["passed"], false);
    assert!(
        report["problems"][0].as_str().unwrap().contains("clipped"),
        "{report:#}"
    );
}

#[test]
fn displays_leds_and_tests_can_be_inspected() {
    let demo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../firmware/expression_delay");
    let demo = demo.to_str().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (output, text) = run(
        dir.path(),
        &[
            "inspect", demo, "--test", "toe down", "--save", "out", "--json",
        ],
    );
    assert_eq!(output.status.code(), Some(0), "{text}");
    let report = json(&output);
    assert_eq!(report["controls"]["EXP1"], 1.0);
    let display = &report["displays"]["DS1"];
    assert!(display["lit_pixels"].as_u64().unwrap() > 500);
    let picture = Path::new(display["picture"].as_str().unwrap());
    assert!(picture.is_absolute() && picture.ends_with("out/DS1.png"));
    assert!(fs::read(picture).unwrap().starts_with(b"\x89PNG"));
    assert!(dir.path().join("out/output.wav").exists());
    assert!(report["leds"]["D1"]["ma"].as_f64().unwrap() > 0.1);

    // Without a folder for pictures, displays are drawn with characters.
    let (output, _) = run(dir.path(), &["inspect", demo, "--json"]);
    let report = json(&output);
    let rows = report["displays"]["DS1"]["rows"].as_array().unwrap();
    assert_eq!((rows.len(), rows[0].as_str().unwrap().len()), (64, 128));
}

#[test]
fn text_and_midi_can_be_inspected() {
    let dir = project("knob");
    let echo = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/midi_answer.cpp");
    fs::copy(echo, dir.path().join("main.cpp")).unwrap();
    let arguments = [
        "inspect",
        ".",
        "--midi",
        "0.1 90 3c 64",
        "--midi",
        "0.2 90 40 64",
        "--json",
    ];
    let (output, text) = run(dir.path(), &arguments);
    assert_eq!(output.status.code(), Some(0), "{text}");
    let report = json(&output);
    // libDaisy starts with a greeting.
    let printed = report["printed"].as_array().unwrap();
    assert_eq!(
        printed[printed.len() - 3..],
        ["ready", "note 60", "note 64"]
    );
    assert_eq!(report["midi_messages"], 2);
    assert_eq!(
        report["midi_sent"][1]["bytes"],
        serde_json::json!([144, 76, 100])
    );
    let at = report["midi_sent"][0]["at"].as_f64().unwrap();
    assert!((at - 0.1).abs() < 0.01, "{at}");
}

#[test]
fn firmware_without_audio_runs() {
    let dir = project("0.0f");
    let source = r#"
#include "daisy_seed.h"
using namespace daisy;
DaisySeed hw;
int main()
{
    hw.Init();
    hw.StartLog();
    AdcChannelConfig adc;
    adc.InitSingle(seed::A0);
    hw.adc.Init(&adc, 1);
    hw.adc.Start();
    while(1)
    {
        hw.PrintLine("%d ms, knob %d", static_cast<int>(System::GetNow()),
                     static_cast<int>(hw.adc.GetFloat(0) * 100.0f + 0.5f));
        System::Delay(500);
    }
}
"#;
    fs::write(dir.path().join("main.cpp"), source).unwrap();
    let arguments = ["inspect", ".", "--set", "RV1=0.2", "--seconds", "1.2"];
    let (output, text) = run(dir.path(), &[&arguments[..], &["--json"]].concat());
    assert_eq!(output.status.code(), Some(0), "{text}");
    let report = json(&output);
    assert_eq!(report["plays_audio"], false);
    assert_eq!(
        report["printed"].as_array().unwrap()[2..],
        ["12 ms, knob 20", "512 ms, knob 20", "1012 ms, knob 20"]
    );
    let (_, text) = run(dir.path(), &arguments);
    assert!(text.contains("did not start its audio"), "{text}");

    // Fine, unless a test is about sound.
    let (output, text) = run(dir.path(), &["."]);
    assert_eq!(output.status.code(), Some(0), "{text}");
    assert!(text.contains("Note: the firmware did not start"), "{text}");
    let test = r#"{"baseline": false, "tests": [
        {"name": "level", "checks": [{"measure": "peak_db", "min": -20}]}]}"#;
    fs::write(dir.path().join("tests.json"), test).unwrap();
    let (output, text) = run(dir.path(), &["."]);
    assert_eq!(output.status.code(), Some(1), "{text}");
    assert!(text.contains("  the firmware did not start"), "{text}");
}

#[test]
fn the_sd_card_can_be_inspected() {
    let dir = project("knob");
    let source = fs::read_to_string(dir.path().join("main.cpp")).unwrap();
    let source = source
        .replace("using namespace", "#include \"fatfs.h\"\nusing namespace")
        .replace(
            "void Callback",
            "SdmmcHandler sd;\nFatFSInterface fsi;\nFIL file;\nvoid Callback",
        )
        .replace(
            "    while(1)",
            r#"
    hw.StartLog();
    SdmmcHandler::Config config;
    config.Defaults();
    sd.Init(config);
    fsi.Init(FatFSInterface::Config::MEDIA_SD);
    f_mount(&fsi.GetSDFileSystem(), "/", 1);
    f_mkdir("logs");
    f_open(&file, "logs/count.txt", FA_OPEN_APPEND | FA_WRITE);
    f_puts("one more", &file);
    f_close(&file);
    f_open(&file, "open.txt", FA_CREATE_ALWAYS | FA_WRITE);
    f_puts("lost", &file);
    while(1)"#,
        );
    fs::write(dir.path().join("main.cpp"), source).unwrap();
    let card = dir.path().join("sdcard");
    fs::create_dir_all(card.join("logs")).unwrap();
    fs::write(card.join("logs/count.txt"), "before, ").unwrap();

    // The same each time, as nothing changes the project's files.
    for _ in 0..2 {
        let arguments = ["inspect", ".", "--save", ".", "--seconds", "0.1", "--json"];
        let (output, text) = run(dir.path(), &arguments);
        assert_eq!(output.status.code(), Some(0), "{text}");
        let report: serde_json::Value = serde_json::from_str(&text).unwrap();
        let expected = serde_json::json!([
            { "name": "logs/count.txt", "bytes": 16 },
            { "name": "open.txt", "bytes": 0 },
        ]);
        assert_eq!(report["sd_card"]["files"], expected);
        let printed = report["printed"].as_array().unwrap();
        let last = printed.last().unwrap().as_str().unwrap();
        assert!(last.contains("open.txt was never closed"), "{last}");
        let after = Path::new(report["sd_card"]["saved"].as_str().unwrap());
        assert_eq!(after, dir.path().join("sdcard-after"));
        let text = fs::read_to_string(after.join("logs/count.txt")).unwrap();
        assert_eq!(text, "before, one more");
        let text = fs::read_to_string(card.join("logs/count.txt")).unwrap();
        assert_eq!(text, "before, ");
    }
    let (_, text) = run(dir.path(), &["inspect", "."]);
    assert!(text.contains("logs/count.txt, 16 bytes"), "{text}");

    // Nothing else can be wired to its pins.
    let pins = r#""pins": {"D1": {"mode": "gpio_in", "pull": "up"}, "#;
    let board = BOARD.replace("\"pins\": {\"A0\"", &format!("{pins}\"A0\""));
    fs::write(dir.path().join("board.json"), board).unwrap();
    let (output, text) = run(dir.path(), &["inspect", "."]);
    assert_eq!(output.status.code(), Some(1), "{text}");
    let problem = "D1: gpio_in with pull-up on the board but for the SD card in the firmware";
    assert!(text.contains(problem), "{text}");
}

#[test]
fn memory_that_the_card_cannot_reach_fails_tests() {
    let dir = project("0.0f");
    let source = r#"
#include "daisy_seed.h"
#include "fatfs.h"
using namespace daisy;
DaisySeed hw;
SdmmcHandler sd;
FatFSInterface fsi;
int main()
{
    hw.Init();
    SdmmcHandler::Config config;
    config.Defaults();
    sd.Init(config);
    fsi.Init(FatFSInterface::Config::MEDIA_SD);
    f_mount(&fsi.GetSDFileSystem(), "/", 1);
    FIL file;
    f_open(&file, "new.txt", FA_CREATE_ALWAYS | FA_WRITE);
    f_puts("text", &file);
    f_close(&file);
    // Afterwards.
    while(1)
        System::Delay(1);
}
"#;
    fs::write(dir.path().join("main.cpp"), source).unwrap();
    let test = r#"{"baseline": false, "tests": [{"name": "runs"}]}"#;
    fs::write(dir.path().join("tests.json"), test).unwrap();
    let problem = "on a Daisy, the SD card cannot use a file (FIL) that is a local variable; \
                   make it global or static";
    for arguments in [&["."][..], &["inspect", "."]] {
        let (output, text) = run(dir.path(), arguments);
        assert_eq!(output.status.code(), Some(1), "{text}");
        assert!(text.contains(problem), "{text}");
    }

    // A crash matters more.
    let crash = source.replace(
        "// Afterwards.",
        "*static_cast<volatile int*>(nullptr) = 1;",
    );
    fs::write(dir.path().join("main.cpp"), crash).unwrap();
    let (output, text) = run(dir.path(), &["."]);
    assert_ne!(output.status.code(), Some(0), "{text}");
    assert!(text.contains("crashed before starting its audio"), "{text}");
    assert!(!text.contains("SD card"), "{text}");
}

#[test]
fn a_crash_names_the_line() {
    let dir = project("0.0f");
    let main = dir.path().join("main.cpp");
    let code = fs::read_to_string(&main).unwrap();
    let crash = "*static_cast<volatile int*>(nullptr) = 1;\n";
    // Before the audio starts, and after.
    for before in ["    hw.StartAudio", "    while"] {
        let at = code.rfind(before).unwrap();
        fs::write(&main, [&code[..at], crash, &code[at..]].concat()).unwrap();
        // Visual C++ can be one line off.
        let line = code[..at].lines().count() + 1;
        let places = [line, line + 1].map(|line| format!("at main.cpp, line {line}"));
        for arguments in [&["."][..], &["inspect", ".", "--json"]] {
            let (output, text) = run(dir.path(), arguments);
            assert_eq!(output.status.code(), Some(1), "{text}");
            assert!(
                places.iter().any(|p| text.contains(p)),
                "{places:?}: {text}"
            );
        }
    }
}

#[test]
fn projects_can_be_started() {
    let dir = tempfile::tempdir().unwrap();
    let (output, text) = run(dir.path(), &["new", "synths/first", "--json"]);
    assert_eq!(output.status.code(), Some(0), "{text}");
    let report = json(&output);
    let folder = Path::new(report["folder"].as_str().unwrap());
    for file in report["files"].as_array().unwrap() {
        assert!(folder.join(file.as_str().unwrap()).is_file(), "{file}");
    }
    let (output, text) = run(folder, &["."]);
    assert_eq!(output.status.code(), Some(0), "{text}");
    assert!(text.contains("8 passed, 0 failed"), "{text}");

    let arguments = [
        "new",
        "bare",
        "--bare",
        "--without",
        "guide,completion",
        "--json",
    ];
    let (output, text) = run(dir.path(), &arguments);
    assert_eq!(output.status.code(), Some(0), "{text}");
    let files = &json(&output)["files"];
    assert_eq!(files.as_array().unwrap().len(), 6, "{files}");
    let (output, text) = run(&dir.path().join("bare"), &["."]);
    assert_eq!(output.status.code(), Some(0), "{text}");
}

/// Paths in a new project have to be those of the computer it is made on, not of
/// the one where the program was built.
#[test]
fn it_finds_itself_on_another_computer() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("Someone Else").join("Bench");
    let tools = home.join("target/release");
    fs::create_dir_all(&tools).unwrap();
    let program = tools.join("daisybench-test.exe");
    fs::copy(env!("CARGO_BIN_EXE_daisybench-test"), &program).unwrap();
    let marker = "firmware/shim/include/daisybench_abi.h";
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    fs::create_dir_all(home.join(marker).parent().unwrap()).unwrap();
    fs::copy(repository.join(marker), home.join(marker)).unwrap();

    let output = Command::new(&program)
        .args(["new", "synth"])
        .current_dir(dir.path())
        .env_remove("DAISYBENCH_HOME")
        .env_remove("DAISYBENCH_COMPILER")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let user = std::env::var("USERPROFILE").unwrap();
    let builder = std::path::absolute(&repository).unwrap();
    for (file, variable) in [
        ("AGENTS.md", "%USERPROFILE%"),
        (".vscode/c_cpp_properties.json", "${env:USERPROFILE}"),
    ] {
        let written = |path: &Path| {
            let path = path.display().to_string().replace(&user, variable);
            path.replace('\\', "/")
        };
        let text = fs::read_to_string(dir.path().join("synth").join(file)).unwrap();
        let text = text.replace('\\', "/");
        assert!(text.contains(&written(&home)), "{text}");
        assert!(!text.contains(&written(&builder)), "{text}");
        assert!(!text.contains(&user.replace('\\', "/")), "{text}");
    }
}

#[test]
fn schemas_can_be_printed() {
    let dir = tempfile::tempdir().unwrap();
    for (what, key) in [("tests", "baseline"), ("project", "include_dirs")] {
        let (output, text) = run(dir.path(), &["schema", what]);
        assert_eq!(output.status.code(), Some(0), "{text}");
        assert!(json(&output)["properties"][key].is_object());
    }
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
