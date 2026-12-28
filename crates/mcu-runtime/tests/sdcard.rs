//! The SD card, which is a folder of this PC.

mod common;

use std::path::Path;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use common::Rig;
use mcu_runtime::{Build, FaultKind, LogSource, MainState, McuIo, PinUse, Project, Toolchain};

const A0: u16 = 2 * 16;
const D1: u16 = 2 * 16 + 11;
const D4: u16 = 2 * 16 + 8;
const D6: u16 = 2 * 16 + 12;
const D7: u16 = 6 * 16 + 10;

fn with_card(folder: &Path) -> std::sync::Arc<McuIo> {
    let io = McuIo::new(3.3);
    io.insert_card(folder.to_owned());
    io
}

/// Compares what a firmware prints with what it prints together with FatFs.
fn compare(rig: &Rig, expected: &str) {
    let mut printed = rig.printed();
    // About files that could not be closed.
    printed.retain(|line| !line.starts_with("SD card: "));
    let expected: Vec<_> = expected.lines().collect();
    for (number, (line, expected)) in printed[2..].iter().zip(&expected).enumerate() {
        assert_eq!(line, expected, "line {}", number + 1);
    }
    assert_eq!(printed.len() - 2, expected.len());
}

#[test]
fn results_are_those_of_the_real_library() {
    let dir = tempfile::tempdir().unwrap();
    let rig = Rig::start(&common::build("sdcard.cpp"), with_card(dir.path()));
    compare(&rig, include_str!("firmware/sdcard.txt"));
    assert_eq!(rig.main_loop.faults(), []);
    for (pin, expected) in [
        (D1, PinUse::SdCard),
        (D6, PinUse::SdCard),
        (D7, PinUse::Unused),
    ] {
        assert_eq!(rig.io.pin_use(pin).0, expected);
    }
}

#[test]
fn transfers_fail_with_local_variables() {
    let dir = tempfile::tempdir().unwrap();
    let rig = Rig::start(&common::build("sdcard_memory.cpp"), with_card(dir.path()));
    compare(&rig, include_str!("firmware/sdcard_memory.txt"));
    let faults = rig.main_loop.faults();
    assert_eq!(faults.len(), 1, "{faults:?}");
    assert_eq!(faults[0].kind, FaultKind::CardMemory);
    assert_eq!(
        faults[0].to_string(),
        "on a Daisy, the SD card cannot use a file (FIL) that is a local variable; \
         make it global or static"
    );
}

/// Runs `sdcard_places.cpp` with this line in its Makefile and expects these problems.
fn check_places(app_type: &str, expected: [Option<(&str, &str)>; 10]) {
    let project = tempfile::tempdir().unwrap();
    let code = include_str!("firmware/sdcard_places.cpp");
    std::fs::write(project.path().join("main.cpp"), code).unwrap();
    std::fs::write(project.path().join("Makefile"), app_type).unwrap();
    let project = Project::open(project.path()).unwrap();
    let build = Toolchain::find().unwrap().build(&project).unwrap();
    for (number, expected) in expected.into_iter().enumerate() {
        let card = tempfile::tempdir().unwrap();
        let io = with_card(card.path());
        io.set_input(A0, number as f64 * 0.1);
        let rig = Rig::start(&build, io);
        let faults = rig.main_loop.faults();
        assert!(faults.len() <= 1, "{number}: {faults:?}");
        let (results, problem) = expected.unwrap_or(("0 0 0 0", ""));
        assert_eq!(rig.printed()[2], results, "{app_type}, {number}");
        let first = faults.first().map_or("", |f| f.first.as_str());
        assert_eq!(first, problem, "{app_type}, {number}");
    }
}

#[test]
fn the_card_reaches_most_memory() {
    // Visual C++ has no such sections.
    let is_clang = std::env::var_os("DAISYBENCH_COMPILER").is_some();
    let sections = "a buffer in DMA_BUFFER_MEM_SECTION or DTCM_MEM_SECTION; leave that out";
    let sections = is_clang.then_some(("0 0 1 0", sections));
    let address = "a buffer at an address that is not a multiple of 4; \
                   add alignas(4) to arrays of bytes";
    let position = "a buffer for transfers that start at a position in the file that is not \
                    a multiple of 4";
    let expected = [
        None,
        None,
        None,
        None,
        None,
        None,
        sections,
        Some(("0 0 0 0", address)),
        Some(("0 0 0 0", position)),
        None,
    ];
    check_places("", expected);
    check_places("APP_TYPE = BOOT_QSPI\n", expected);
}

#[test]
fn the_card_does_not_reach_variables_of_boot_sram() {
    let global = "that is a global variable in a program with APP_TYPE = BOOT_SRAM; \
                  use BOOT_QSPI, or DSY_SDRAM_BSS";
    let file_system = format!("a FatFSInterface or FATFS {global}");
    let file = format!("a file (FIL) {global}");
    let buffer = format!("a buffer {global}");
    let heap = "a buffer from new or malloc in a program with APP_TYPE = BOOT_SRAM; use BOOT_QSPI";
    let position = "a buffer for transfers that start at a position in the file that is not \
                    a multiple of 4";
    let is_clang = std::env::var_os("DAISYBENCH_COMPILER").is_some();
    let sections = "a buffer in DMA_BUFFER_MEM_SECTION or DTCM_MEM_SECTION; leave that out";
    check_places(
        "APP_TYPE = BOOT_SRAM\n",
        [
            None,
            Some(("1 1 9 9", &file_system)),
            Some(("0 0 0 1", &file)),
            Some(("0 0 1 0", &buffer)),
            Some(("0 0 1 0", heap)),
            None,
            Some(("0 0 1 0", if is_clang { sections } else { &buffer })),
            Some(("0 0 1 0", &buffer)),
            Some(("0 0 0 0", position)),
            Some(("0 0 1 0", &buffer)),
        ],
    );
}

#[test]
fn sound_can_be_recorded_and_played() {
    let dir = tempfile::tempdir().unwrap();
    let card = dir.path().join("My card ä");
    std::fs::create_dir(&card).unwrap();
    std::fs::write(card.join("notes.txt"), "not a sound").unwrap();
    let mut rig = Rig::start(&common::build("wav.cpp"), with_card(&card));
    let output = rig.blocks(300);
    assert_eq!(rig.main_loop.faults(), []);
    assert_eq!(
        rig.printed()[2..],
        [
            "mount 0",
            "ramp.wav, 12044 bytes",
            "table 0",
            "middle 500",
            "play 0"
        ]
    );

    let wav = std::fs::read(card.join("ramp.wav")).unwrap();
    let samples: Vec<_> = wav[44..].as_chunks::<2>().0.to_vec();
    let samples: Vec<_> = samples.into_iter().map(i16::from_le_bytes).collect();
    assert_eq!(samples.len(), 6000);
    let is_ramp = |samples: &[f32]| {
        let steps = samples.windows(2).map(|w| w[1] - w[0]);
        steps.fold(0.0_f32, |most, s| most.max((s - 1.0 / 6000.0).abs())) < 1e-4
    };
    let recorded: Vec<_> = samples.iter().map(|&s| f32::from(s) / 32768.0).collect();
    assert!(is_ramp(&recorded));

    let left: Vec<_> = output.iter().step_by(2).copied().collect();
    let first = left.iter().position(|&s| s > 0.0).unwrap();
    assert!(first >= 6000, "recorded first");
    assert!(is_ramp(&left[first..first + 5990]));
    assert_eq!(*left.last().unwrap(), 0.0, "it stops at the end");
}

fn habit(number: u32, card: &Path) -> Rig {
    static BUILD: OnceLock<Build> = OnceLock::new();
    let build = BUILD.get_or_init(|| common::build("sdcard_habits.cpp"));
    let io = with_card(card);
    io.set_input(A0, f64::from(number) * 0.1);
    Rig::start(build, io)
}

fn size_of(card: &Path) -> u64 {
    std::fs::metadata(card.join("notes.txt")).unwrap().len()
}

#[test]
fn what_was_not_saved_is_lost() {
    for (number, state) in [
        (0, MainState::Stopped),
        (1, MainState::Returned),
        (2, MainState::Crashed),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut rig = habit(number, dir.path());
        rig.blocks(5);
        if number == 0 {
            assert_eq!(size_of(dir.path()), 32868);
        }
        rig.main_loop.stop();
        assert_eq!(rig.main_loop.state(), state);
        assert_eq!(size_of(dir.path()), 32768, "{state:?}");
        let last = rig.printed().pop().unwrap();
        assert!(last.contains("notes.txt was never closed"), "{last}");
        // The old firmware is still in memory, but the file is free.
        std::fs::remove_file(dir.path().join("notes.txt")).unwrap();
    }
}

#[test]
fn the_callback_may_not_use_the_card() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = habit(3, dir.path());
    rig.blocks(2);
    let faults = rig.main_loop.faults();
    assert_eq!(faults.len(), 1, "{faults:?}");
    assert_eq!(
        (faults[0].kind, faults[0].first.as_str(), faults[0].count),
        (FaultKind::Blocking, "SD card access", 2)
    );
}

#[test]
fn firmware_stops_in_the_middle_of_writing() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = habit(4, dir.path());
    rig.blocks(50);
    let started = Instant::now();
    rig.main_loop.stop();
    assert_eq!(rig.main_loop.state(), MainState::Stopped);
    assert!(started.elapsed() < Duration::from_millis(400));
    // 10 MB per second, for 50 ms.
    let size = std::fs::metadata(dir.path().join("notes.txt"))
        .unwrap()
        .len();
    assert_eq!(size, 32768, "it was never closed");
}

#[test]
fn transfers_take_their_time() {
    let dir = tempfile::tempdir().unwrap();
    // 100 MHz and 400 kHz, with one bit at a time. Up to a millisecond of what came
    // before counts, too.
    for (number, expected) in [(6, 3_400..4_500), (7, 819_000..821_000)] {
        let rig = habit(number, dir.path());
        let printed = rig.printed();
        let time = printed.iter().find_map(|l| l.strip_suffix(" us")).unwrap();
        assert!(expected.contains(&time.parse().unwrap()), "{time}");
        assert_eq!(rig.io.pin_use(D4).0, PinUse::SdCard);
        assert_eq!(rig.io.pin_use(D1).0, PinUse::Unused, "one bit");
    }
}

#[test]
fn mounting_fails_without_a_card() {
    let build = common::build("sdcard_habits.cpp");
    let rig = Rig::start(&build, McuIo::new(3.3));
    assert_eq!(rig.printed()[2], "mount 3");

    let dir = tempfile::tempdir().unwrap();
    let rig = habit(5, dir.path());
    assert_eq!(rig.printed()[2], "mount 3", "SdmmcHandler is not set up");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn the_log_tells_where_the_card_is() {
    let dir = tempfile::tempdir().unwrap();
    let card = dir.path().join("sdcard");
    let rig = habit(0, &card);
    let lines = rig.io.log_since(0).into_iter();
    let info: Vec<_> = lines.filter(|l| l.source == LogSource::Info).collect();
    assert_eq!(info.len(), 1);
    assert!(info[0].text.ends_with(&card.display().to_string()));
    assert!(card.join("notes.txt").is_file());
}
