//! Firmware that uses a bit of everything, on its board.

use std::path::Path;
use std::sync::OnceLock;

use audio_loopback::{DisplayFrame, Outcome, Rendered, Suite, TestCase, load_board};
use board_core::ValidatedBoard;
use mcu_runtime::{Build, MainState, Project, Toolchain};

struct Bench {
    project: Project,
    board: ValidatedBoard,
    build: Build,
}

fn bench() -> &'static Bench {
    static BENCH: OnceLock<Bench> = OnceLock::new();
    BENCH.get_or_init(|| {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/bench");
        let project = Project::open(path).unwrap();
        let toolchain = Toolchain::find().unwrap();
        Bench {
            board: load_board(&project, None).unwrap(),
            build: toolchain.build(&project).unwrap_or_else(|e| panic!("{e}")),
            project,
        }
    })
}

fn run(test: &TestCase) -> Outcome {
    let bench = bench();
    let folder = bench.project.directory();
    test.run(bench.build.dll(), &bench.board, folder)
        .unwrap_or_else(|e| panic!("{e}"))
}

fn render(json: &str) -> Rendered {
    run(&serde_json::from_str(json).unwrap()).run.unwrap()
}

#[test]
fn passes_its_own_tests() {
    assert_eq!(bench().build.warnings, []);
    let suite = Suite::load(&bench().project).unwrap();
    for outcome in suite.all_tests(&bench().board).iter().map(run) {
        assert!(outcome.passed(), "{}: {:?}", outcome.name, outcome.failures);
    }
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
fn the_display_follows_the_controls() {
    let picture = |automation: &str| {
        let json = format!(r#"{{"name": "x", "seconds": 0.8, "automation": {automation}}}"#);
        render(&json).displays.remove(0).1
    };
    let at_rest = picture("{}");
    let pressed = picture(r#"{"SW1": {"steps": {"values": [0, 1, 0], "every": 0.1}}}"#);
    let turned = picture(r#"{"ENC1": {"ramp": {"from": 0, "to": 3, "duration": 0.3}}}"#);
    let row_differs = |b: &DisplayFrame, mut rows: std::ops::Range<usize>| {
        rows.any(|y| (0..128).any(|x| at_rest.get(x, y) != b.get(x, y)))
    };
    assert!(row_differs(&pressed, 0..12) && !row_differs(&pressed, 12..64));
    assert!(row_differs(&turned, 12..26) && !row_differs(&turned, 26..64));
}
