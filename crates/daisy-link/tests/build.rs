//! Builds programs with the real compiler for the Daisy. Without it, that is, before
//! `scripts/daisy-kit.ps1` ran, these tests do nothing.

use std::path::Path;

use daisy_link::{FLASH, Failure, Kit, Program, build, build_blink};
use mcu_runtime::Project;

/// `DAISYBENCH_KIT` says that there has to be one.
fn kit() -> Option<Kit> {
    match Kit::find() {
        Ok(kit) => Some(kit),
        Err(error) if std::env::var_os("DAISYBENCH_KIT").is_some() => panic!("{error}"),
        Err(_) => {
            eprintln!("skipped: there is no compiler for the Daisy");
            None
        }
    }
}

const MAIN: &str = r#"#include "daisy_seed.h"
#include "daisysp.h"
#include "tone.h"

daisy::DaisySeed hw;
daisysp::Oscillator osc;

void Audio(daisy::AudioHandle::InputBuffer, daisy::AudioHandle::OutputBuffer out, size_t size)
{
    for(size_t i = 0; i < size; i++)
        out[0][i] = out[1][i] = Tone(osc.Process());
}

int main()
{
    hw.Init();
    osc.Init(hw.AudioSampleRate());
    hw.StartAudio(Audio);
    while(true) {}
}
"#;

const TONE: &str = "#include \"tone.h\"\nfloat Tone(float x) { return x * LEVEL; }\n";

const MAKEFILE: &str = "TARGET = synth
CPP_SOURCES = $(wildcard *.cpp)
CPP_STANDARD = -std=gnu++20 -Wno-volatile
LIBDAISY_DIR = ../nowhere/libDaisy
DAISYSP_DIR = ../nowhere/DaisySP
SYSTEM_FILES_DIR = $(LIBDAISY_DIR)/core
include $(SYSTEM_FILES_DIR)/Makefile
";

fn write(folder: &Path, files: &[(&str, &str)]) {
    std::fs::create_dir_all(folder).unwrap();
    for (name, text) in files {
        std::fs::write(folder.join(name), text).unwrap();
    }
}

fn make(kit: &Kit, folder: &Path) -> Result<Program, Failure> {
    build(kit, &Project::open(folder).unwrap())
}

#[test]
fn projects_become_programs_wherever_they_are() {
    let Some(kit) = kit() else { return };
    let dir = tempfile::tempdir().unwrap();
    let settings = r#"{ "defines": ["LEVEL=0.5f"] }"#;
    for (name, has_makefile) in [("synth", true), ("Blåbær & 音楽 (1)", true), ("a b", false)] {
        let folder = dir.path().join(name);
        write(
            &folder,
            &[
                ("main.cpp", MAIN),
                ("tone.cpp", TONE),
                ("tone.h", "float Tone(float x);\n"),
                ("daisybench.json", settings),
            ],
        );
        if has_makefile {
            write(&folder, &[("Makefile", MAKEFILE)]);
        }
        let program = make(&kit, &folder).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert_eq!(program.address, FLASH);
        assert_eq!(program.warnings, []);
        assert!(program.path.is_file(), "{}", program.path.display());
        assert_eq!(program.path.starts_with(&folder), has_makefile);
        let flash = program.memory.iter().find(|r| r.name == "FLASH").unwrap();
        assert!((20_000..131_072).contains(&flash.used), "{flash:?}");
        assert_eq!(flash.size, 128 << 10);

        // Nothing to do, but the same result.
        assert_eq!(make(&kit, &folder).unwrap(), program);

        // The setting is not in any file that make knows of.
        let louder = settings.replace("0.5", "0.75");
        write(&folder, &[("daisybench.json", &louder)]);
        assert_ne!(make(&kit, &folder).unwrap().data, program.data);

        // Mistakes are where the user made them, whatever make calls the folder.
        write(&folder, &[("tone.cpp", &TONE.replace("return", "retrun"))]);
        let failure = make(&kit, &folder).unwrap_err();
        let first = &failure.diagnostics[0];
        assert_eq!(first.file.as_deref(), Some(&*folder.join("tone.cpp")));
        assert_eq!(first.line, Some(2));
        write(&folder, &[("tone.cpp", TONE)]);
        make(&kit, &folder).unwrap();
    }
}

/// Make alone would keep what it has for a file that looks older than that.
#[test]
fn every_change_counts_whatever_its_time() {
    let Some(kit) = kit() else { return };
    let dir = tempfile::tempdir().unwrap();
    let header = "#define LEVEL 0.5f\nfloat Tone(float x);\n";
    let folder = dir.path();
    write(
        folder,
        &[
            (
                "main.cpp",
                &MAIN.replace("#include \"tone.h\"", "float Tone(float x);"),
            ),
            ("tone.cpp", TONE),
            ("tone.h", header),
            ("Makefile", MAKEFILE),
        ],
    );
    let time = |name: &str| std::fs::metadata(folder.join(name)).unwrap().modified();
    let replace = |name: &str, text: &str| {
        write(folder, &[(name, text)]);
        let file = std::fs::File::options().write(true).open(folder.join(name));
        let yesterday = std::time::SystemTime::now() - std::time::Duration::from_secs(86_400);
        file.unwrap().set_modified(yesterday).unwrap();
    };
    let first = make(&kit, folder).unwrap().data;
    let main = time("build/main.o").unwrap();

    replace("tone.h", &header.replace("0.5", "0.25"));
    let quiet = make(&kit, folder).unwrap().data;
    assert_ne!(quiet, first);
    replace("tone.cpp", &TONE.replace("x *", "x + x *"));
    let other = make(&kit, folder).unwrap().data;
    assert_ne!(other, quiet);
    // What has nothing to do with it is not compiled again.
    assert_eq!(time("build/main.o").unwrap(), main);

    // A program that does not compile leaves none behind that could be sent.
    replace("tone.cpp", "mistake");
    make(&kit, folder).unwrap_err();
    assert!(!folder.join("build/synth.bin").exists());
    make(&kit, folder).unwrap_err();
    replace("tone.cpp", TONE);
    replace("tone.h", header);
    let last = make(&kit, folder).unwrap();
    assert_eq!(last.data, first);
    assert!(!last.memory.is_empty());

    replace(
        "Makefile",
        &MAKEFILE.replace("gnu++20", "gnu++20 -DLEVEL=1"),
    );
    let again = make(&kit, folder).unwrap();
    assert_ne!(time("build/main.o").unwrap(), main);
    assert!(!again.warnings.is_empty(), "LEVEL is defined twice");
}

/// Records a reverb. Neither is there unless one asks for it.
const RECORDER: &str = r#"#include "daisy_seed.h"
#include "daisysp.h"
#include "fatfs.h"

using namespace daisy;

DaisySeed hw;
SdmmcHandler sd;
FatFSInterface fsi;
WavWriter<16384> writer;
daisysp::ReverbSc verb;

int main()
{
    hw.Init();
    SdmmcHandler::Config config;
    config.Defaults();
    sd.Init(config);
    fsi.Init(FatFSInterface::Config::MEDIA_SD);
    f_mount(&fsi.GetSDFileSystem(), fsi.GetSDPath(), 1);
    verb.Init(hw.AudioSampleRate());
    float sound[2] = {1.0f, 1.0f};
    writer.Init({hw.AudioSampleRate(), 2, 16});
    writer.OpenFile("verb.wav");
    while(true)
    {
        verb.Process(sound[0], sound[1], &sound[0], &sound[1]);
        writer.Sample(sound);
        writer.Write();
    }
}
"#;

#[test]
fn optional_parts_are_there_when_needed() {
    let Some(kit) = kit() else { return };
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    write(folder, &[("main.cpp", RECORDER), ("Makefile", MAKEFILE)]);
    let program = make(&kit, folder).unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(program.warnings, []);

    // The same as with the lines that Electrosmith's examples have.
    let lines = "USE_DAISYSP_LGPL = 1\nUSE_FATFS = 1\n";
    let makefile = MAKEFILE.replace("include ", &format!("{lines}include "));
    write(folder, &[("Makefile", &makefile)]);
    assert_eq!(make(&kit, folder).unwrap().data, program.data);

    // Without a Makefile, and after a program that did not need them.
    std::fs::remove_file(folder.join("Makefile")).unwrap();
    write(
        folder,
        &[("main.cpp", "#include \"daisy_seed.h\"\nint main() {}\n")],
    );
    make(&kit, folder).unwrap();
    write(folder, &[("main.cpp", RECORDER)]);
    make(&kit, folder).unwrap_or_else(|e| panic!("{e:?}"));
}

#[test]
fn files_that_the_makefile_forgets_are_named() {
    let Some(kit) = kit() else { return };
    let dir = tempfile::tempdir().unwrap();
    let makefile = MAKEFILE.replace("$(wildcard *.cpp)", "main.cpp");
    write(
        dir.path(),
        &[
            ("main.cpp", MAIN),
            ("tone.cpp", TONE),
            ("tone.h", "float Tone(float x);\n"),
            ("Makefile", &makefile),
        ],
    );
    let failure = make(&kit, dir.path()).unwrap_err();
    assert!(failure.message.contains("tone.cpp"), "{failure:?}");
    assert!(!failure.diagnostics.is_empty());
}

#[test]
fn programs_that_do_not_fit_are_refused() {
    let Some(kit) = kit() else { return };
    let dir = tempfile::tempdir().unwrap();
    let table = "const int table[40000] = {1};\n";
    let use_it = "int main() { hw.Init(); hw.SetLed(table[hw.system.GetNow() % 40000]); }";
    let large = format!("#include \"daisy_seed.h\"\n{table}daisy::DaisySeed hw;\n{use_it}\n");
    write(dir.path(), &[("main.cpp", &large)]);
    let failure = make(&kit, dir.path()).unwrap_err();
    let message = &failure.message;
    assert!(message.contains("too large for the Daisy"), "{failure:?}");

    let buffer = large.replace("const int table[40000] = {1}", "float table[200000]");
    write(dir.path(), &[("main.cpp", &buffer)]);
    let failure = make(&kit, dir.path()).unwrap_err();
    assert!(failure.message.contains("DSY_SDRAM_BSS"), "{failure:?}");
}

#[test]
fn the_blink_test_is_a_program() {
    let Some(kit) = kit() else { return };
    let program = build_blink(&kit).unwrap();
    assert_eq!(program.address, FLASH);
    assert_eq!(program.warnings, []);
}
