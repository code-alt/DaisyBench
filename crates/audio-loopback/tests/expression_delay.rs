//! The demo firmware on its board.

use std::path::Path;
use std::sync::OnceLock;

use audio_loopback::{Outcome, Rendered, Suite, TestCase, load_board};
use board_core::ValidatedBoard;
use mcu_runtime::{Build, MainState, Project, Toolchain};

struct Demo {
    project: Project,
    board: ValidatedBoard,
    build: Build,
}

fn demo() -> &'static Demo {
    static DEMO: OnceLock<Demo> = OnceLock::new();
    DEMO.get_or_init(|| {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../firmware/expression_delay");
        let project = Project::open(path).unwrap();
        let toolchain = Toolchain::find().unwrap();
        Demo {
            board: load_board(&project, None).unwrap(),
            build: toolchain.build(&project).unwrap_or_else(|e| panic!("{e}")),
            project,
        }
    })
}

fn run(test: &TestCase) -> Outcome {
    let demo = demo();
    let folder = demo.project.directory();
    test.run(demo.build.dll(), &demo.board, folder)
        .unwrap_or_else(|e| panic!("{e}"))
}

fn render(json: &str) -> Rendered {
    run(&serde_json::from_str(json).unwrap()).run.unwrap()
}

#[test]
fn builds_without_warnings() {
    assert_eq!(demo().build.warnings, []);
}

#[test]
fn passes_its_own_tests() {
    let suite = Suite::load(&demo().project).unwrap();
    assert!(suite.tests.len() >= 10);
    let outcomes: Vec<_> = suite.all_tests(&demo().board).iter().map(run).collect();
    let failed: Vec<_> = outcomes
        .iter()
        .filter(|o| !o.passed())
        .map(|o| (&o.name, &o.failures))
        .collect();
    assert!(failed.is_empty(), "{failed:#?}");
}

#[test]
fn every_run_is_the_same_to_the_last_bit() {
    let test = r#"{
        "name": "x", "seconds": 1, "input": {"noise": {}},
        "automation": {
            "EXP1": {"lfo": {"hz": 3}},
            "SW1": {"steps": {"values": [0, 1], "every": 0.1, "repeat": true}},
            "ENC1": {"ramp": {"from": 0, "to": 9, "duration": 1}}
        }
    }"#;
    let (first, second) = (render(test), render(test));
    assert!(!first.main_loop_spins);
    assert_eq!(first.main_state, MainState::Running);
    let bits = |run: &Rendered| -> Vec<u32> {
        let samples = run.output.as_flattened().iter();
        samples.map(|s| s.to_bits()).collect()
    };
    assert!(bits(&first) == bits(&second), "outputs differ");
    assert_eq!(first.leds, second.leds);
    assert_eq!(first.displays, second.displays);
}

#[test]
fn the_display_shows_the_scene() {
    let picture = |automation: &str| {
        let json = format!(r#"{{"name": "x", "seconds": 0.8, "automation": {automation}}}"#);
        render(&json).displays.remove(0).1
    };
    let scene_a = picture("{}");
    let press = r#"{"steps": {"values": [0, 1, 0], "every": 0.1}}"#;
    let scene_b = picture(&format!(r#"{{"SW1": {press}}}"#));
    let bypassed = picture(&format!(r#"{{"ENC1.switch": {press}}}"#));
    println!("{scene_a}\n{scene_b}\n{bypassed}");

    let row_differs = |a: &audio_loopback::DisplayFrame, b, rows: std::ops::Range<usize>| {
        let b: &audio_loopback::DisplayFrame = b;
        rows.flat_map(|y| (0..128).map(move |x| (x, y)))
            .any(|(x, y)| a.get(x, y) != b.get(x, y))
    };
    assert!(row_differs(&scene_a, &scene_b, 0..10), "the letter");
    assert!(row_differs(&scene_a, &scene_b, 13..23), "the delay time");
    assert!(row_differs(&scene_a, &bypassed, 0..10), "BYPASS");
    assert!(!row_differs(&scene_a, &bypassed, 13..64));
}
