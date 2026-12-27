//! Firmware that does things it should not, and some it may.

mod common;

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use common::Rig;
use mcu_runtime::{Build, Fault, FaultKind, MainState, McuIo};

const A0: u16 = 2 * 16; // PC0
const D0: u16 = 16 + 12; // PB12

fn rig(behaviour: u32) -> Rig {
    static BUILD: OnceLock<Build> = OnceLock::new();
    let build = BUILD.get_or_init(|| common::build("behaviours.cpp"));
    let io = McuIo::new(3.3);
    io.set_input(A0, f64::from(behaviour) * 0.1);
    let rig = Rig::start(build, io);
    let expected = [
        "Daisy is online".to_owned(),
        "===============".to_owned(),
        format!("behaviour {behaviour}"),
    ];
    assert_eq!(rig.printed(), expected);
    rig
}

fn only_fault(rig: &Rig) -> Fault {
    let mut faults = rig.main_loop.faults();
    assert_eq!(faults.len(), 1, "{faults:?}");
    faults.remove(0)
}

#[test]
fn normal_firmware_has_no_faults() {
    let mut rig = rig(0);
    assert_eq!(rig.audio.format().block_size, 48);
    assert_eq!(rig.audio.format().sample_rate, 48000.0);
    let output = rig.blocks(100);
    assert_eq!(output.len(), 100 * 96);
    assert!(output.iter().all(|&s| s == 0.5));
    assert_eq!(rig.main_loop.state(), MainState::Running);
    assert_eq!(rig.main_loop.faults(), []);
}

#[test]
fn both_kinds_of_callback_work() {
    let mut rig = rig(15);
    let output = rig.audio.process(|block| {
        for (i, frame) in block.chunks_mut(2).enumerate() {
            frame.copy_from_slice(&[i as f32, 100.0 + i as f32]);
        }
    });
    for (i, frame) in output.chunks(2).enumerate() {
        assert_eq!(frame, [100.0 + i as f32, -(i as f32)]);
    }
}

#[test]
fn heap_use_in_the_callback_is_reported() {
    let mut rig = rig(1);
    assert_eq!(rig.main_loop.faults(), [], "allocating in main is fine");
    rig.blocks(3);
    let fault = only_fault(&rig);
    assert_eq!(fault.kind, FaultKind::Allocation);
    assert_eq!(fault.first, "operator new");
    assert_eq!(fault.count, 6, "new and delete, three times");
}

#[test]
fn blocking_in_the_callback_is_reported() {
    for (behaviour, name) in [(2, "delay"), (3, "logging")] {
        let mut rig = rig(behaviour);
        assert_eq!(rig.block(1.0)[0], 0.5, "the callback still completes");
        let fault = only_fault(&rig);
        assert_eq!(
            (fault.kind, fault.first.as_str()),
            (FaultKind::Blocking, name)
        );
        assert_eq!(
            rig.printed().len(),
            3,
            "nothing is printed from the callback"
        );
    }
}

#[test]
fn a_crash_in_the_callback_silences_only_the_firmware() {
    for (behaviour, reason) in [(4, "access violation"), (5, "uncaught C++ exception")] {
        let mut rig = rig(behaviour);
        assert!(!rig.audio.has_crashed());
        assert!(rig.blocks(3).iter().all(|&s| s == 0.0));
        assert!(rig.audio.has_crashed());
        let fault = only_fault(&rig);
        assert_eq!((fault.kind, fault.count), (FaultKind::Crash, 1));
        assert!(fault.first.contains(reason), "{fault}");
    }
}

#[test]
fn a_crash_in_main_is_contained() {
    for (behaviour, reason) in [
        (6, "access violation"),
        (7, "division by zero"),
        (8, "stack overflow"),
    ] {
        let rig = rig(behaviour);
        assert_eq!(rig.main_loop.state(), MainState::Crashed);
        let fault = only_fault(&rig);
        assert_eq!(fault.kind, FaultKind::Crash);
        assert!(fault.first.contains(reason), "{fault}");
    }
}

#[test]
fn an_empty_main_loop_does_not_hold_up_the_audio() {
    let mut rig = rig(9);
    let started = Instant::now();
    assert!(rig.blocks(1000).iter().all(|&s| s == 0.5));
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(rig.main_loop.state(), MainState::Running);

    rig.main_loop.stop();
    assert_eq!(rig.main_loop.state(), MainState::Killed);
    // The process is unharmed, and so is the audio callback.
    let _ = vec![0; 100_000];
    assert_eq!(rig.block(1.0)[0], 0.5);
}

#[test]
fn audio_goes_on_after_main_returns() {
    let mut rig = rig(10);
    assert_eq!(rig.main_loop.state(), MainState::Returned);
    assert_eq!(rig.block(1.0)[0], 0.5);
}

#[test]
fn there_is_silence_until_audio_is_started() {
    let mut rig = rig(11);
    assert!(!rig.audio.format().running);
    assert!(rig.blocks(10).iter().all(|&s| s == 0.0));
}

#[test]
fn polling_the_clock_costs_nothing_and_keeps_time() {
    for behaviour in [0, 12] {
        let mut rig = rig(behaviour);
        // The LED toggles every 10 ms, so it is on during the second interval.
        for block in 0..60 {
            let expected = f64::from(block / 10 % 2);
            assert_eq!(
                rig.io.output(D0),
                expected,
                "behaviour {behaviour}, {block} ms"
            );
            rig.block(0.0);
        }
    }
}

#[test]
fn the_block_size_can_change_while_running() {
    let mut rig = rig(13);
    let sizes: Vec<_> = (0..40).map(|_| rig.block(1.0).len() / 2).collect();
    assert_eq!(sizes[0], 48);
    assert_eq!(*sizes.last().unwrap(), 7);
}

#[test]
fn a_sleeping_main_loop_stops_at_once() {
    let rig = rig(14);
    let started = Instant::now();
    rig.main_loop.stop();
    assert_eq!(rig.main_loop.state(), MainState::Stopped);
    assert!(started.elapsed() < Duration::from_millis(400));
}

#[test]
fn sdram_starts_with_noise_and_ignores_constructors() {
    let printed = ["0 zeros, plain is 5", "stored 25"];
    let rig = Rig::start(&common::build("sdram.cpp"), McuIo::new(3.3));
    assert_eq!(rig.printed()[2..], printed);
    assert_eq!(rig.main_loop.faults(), []);

    let rig = Rig::start(&common::build("sdram_early.cpp"), McuIo::new(3.3));
    assert_eq!(rig.printed()[2..], printed);
    assert_eq!(only_fault(&rig).kind, FaultKind::EarlySdram);
}

#[test]
fn instances_of_one_build_do_not_share_variables() {
    let (mut a, mut b) = (rig(4), rig(0));
    a.block(1.0);
    assert!(a.audio.has_crashed());
    assert_eq!(b.block(1.0)[0], 0.5);
}

#[test]
fn habits_from_the_official_examples_work() {
    let card = tempfile::tempdir().unwrap();
    let io = McuIo::new(3.3);
    io.insert_card(card.path().to_owned());
    let rig = Rig::start(&common::build("examples.cpp"), io);
    let expected = [
        "10 ticks",
        // The first two of newlib.
        "rand 1481765933 1085377743",
        "same, up to 2147483647",
        "heap is fine",
        "5 written, 5 read",
    ];
    assert_eq!(rig.printed()[2..], expected);
    let fault = only_fault(&rig);
    assert_eq!(fault.kind, FaultKind::Crash);
    assert!(fault.first.contains("breakpoint"), "{fault}");
}
