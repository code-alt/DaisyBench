//! Command-line test runner. See `--help`.

mod inspect;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use audio_loopback::analysis::{decibels, peak, rms};
use audio_loopback::{
    NO_AUDIO, NewProject, Outcome, Rendered, Signal, Starter, Suite, TestCase, load_board,
    read_wav, write_wav,
};
use mcu_runtime::{BuildError, Diagnostic, DiagnosticLevel, Project, ProjectConfig, Toolchain};
use serde_json::{Value, json};

const HELP: &str = "\
Compiles Daisy firmware for the desktop, runs it on test signals and checks the result.
Plays nothing and needs no audio device.

Usage:
  daisybench-test <project> [options]              run the project's tests
  daisybench-test inspect <project> [options]      run once and show what happened:
                                                   levels, displays, LEDs, voltages,
                                                   pins, printed text, MIDI and files
                                                   on the SD card
  daisybench-test render <project> --in <wav> --out <wav> [options]
                                                   process a file
  daisybench-test new <folder> [options]           start a project
  daisybench-test schema tests|project             print the JSON Schema of tests.json
                                                   or daisybench.json

<project> is a folder with C++ source code or a single .cpp file. Tests are read
from tests.json in that folder; the board comes from daisybench.json.

Options:
  --board <file>          use another board.json
  --json                  print the result as JSON, also if there is an error
  -h, --help              show this help

For new:
  --starter <name>        what to start with:
                            volume     a volume knob (default)
                            bare       only the Daisy
                            tone       a tone with two knobs and a button
                            synth      four voices, played by USB MIDI
                            delay      echoes
                            drums      a drum machine
                            looper     records what is plugged in
                            pod        a tour of the Daisy Pod
                            pod-bare   the Daisy Pod, without a program
                            pod-synth  a synth for the Daisy Pod
  --bare                  the same as --starter bare
  --without <list>        leave out some of tests, guide (AGENTS.md), completion (for
                          VS Code), makefile and gitignore, separated by commas

For tests:
  --filter <text>         run only tests whose name contains the text
  --save <folder>         write the output of every test as a WAV file

For inspect:
  --set <control>=<value> position of a control, e.g. RV1=0.5; can be repeated
  --seconds <n>           length of the run (default 1)
  --input <signal>        off, sine, sine:<hz>, noise, impulse, sweep or a .wav file
                          (default: off)
  --midi \"<s> <bytes>\"    send a message to the USB port after this many seconds, in
                          hexadecimal, e.g. \"0.1 90 3c 64\"; can be repeated
  --midi-din \"<s> <bytes>\"
                          the same for the serial port
  --test <text>           do what the first test whose name contains the text does,
                          and apply the other options on top
  --save <folder>         write the output as output.wav, each display as a PNG and
                          the SD card's files to sdcard-after

For render:
  --set <control>=<value> as above
  --tail <seconds>        continue after the input ends (default 2)

Exit status: 0 if everything is fine, 1 if a test failed or the firmware did
something wrong, 2 if nothing could be run.
";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Task {
    #[default]
    Test,
    Inspect,
    Render,
    New,
    Schema,
}

#[derive(Default)]
struct Options {
    task: Task,
    /// The project, or what else the task is about.
    subject: PathBuf,
    board: Option<PathBuf>,
    json: bool,
    controls: Vec<(String, f64)>,
    filter: Option<String>,
    save: Option<PathBuf>,
    // For `inspect`.
    seconds: Option<f64>,
    signal: Option<Signal>,
    midi: Vec<audio_loopback::MidiInput>,
    test: Option<String>,
    // For `new`.
    new: NewProject,
    // For `render`.
    input: Option<PathBuf>,
    output: Option<PathBuf>,
    tail: Option<f64>,
}

fn parse(arguments: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut arguments = arguments.peekable();
    let task = match arguments.peek().map(String::as_str) {
        Some("inspect") => Task::Inspect,
        Some("render") => Task::Render,
        Some("new") => Task::New,
        Some("schema") => Task::Schema,
        _ => Task::Test,
    };
    if task != Task::Test {
        arguments.next();
    }
    let mut options = Options {
        task,
        ..Default::default()
    };
    let mut subject = None;
    while let Some(argument) = arguments.next() {
        let tasks: &[Task] = match argument.as_str() {
            "--json" => &[Task::Test, Task::Inspect, Task::Render, Task::New],
            "--board" => &[Task::Test, Task::Inspect, Task::Render],
            "--filter" => &[Task::Test],
            "--save" => &[Task::Test, Task::Inspect],
            "--set" => &[Task::Inspect, Task::Render],
            "--seconds" | "--input" | "--midi" | "--midi-din" | "--test" => &[Task::Inspect],
            "--in" | "--out" | "--tail" => &[Task::Render],
            "--bare" | "--starter" | "--without" => &[Task::New],
            _ if argument.starts_with('-') => return Err(format!("unknown option {argument}")),
            _ if subject.is_none() => {
                subject = Some(argument);
                continue;
            }
            _ => return Err(format!("unexpected argument {argument}")),
        };
        if !tasks.contains(&task) {
            return Err(format!("{argument} does not apply here"));
        }
        if argument == "--json" {
            options.json = true;
            continue;
        }
        if argument == "--bare" {
            options.new.starter = Starter::Bare;
            continue;
        }
        let value = arguments
            .next()
            .ok_or_else(|| format!("{argument} needs a value"))?;
        let number = |least: f64| {
            let number = value.parse().ok().filter(|n: &f64| *n >= least);
            number.ok_or_else(|| format!("{argument}: bad number {value:?}"))
        };
        match argument.as_str() {
            "--board" => options.board = Some(value.into()),
            "--filter" => options.filter = Some(value),
            "--save" => options.save = Some(value.into()),
            "--set" => {
                let setting = value
                    .split_once('=')
                    .and_then(|(name, value)| Some((name.to_owned(), value.parse().ok()?)));
                options
                    .controls
                    .push(setting.ok_or(format!("--set: expected CONTROL=NUMBER, not {value:?}"))?);
            }
            "--seconds" => options.seconds = Some(number(0.0)?),
            "--input" => options.signal = Some(inspect::signal(&value)?),
            "--midi" => options.midi.push(inspect::midi(&value, false)?),
            "--midi-din" => options.midi.push(inspect::midi(&value, true)?),
            "--test" => options.test = Some(value),
            "--in" => options.input = Some(value.into()),
            "--out" => options.output = Some(value.into()),
            "--tail" => options.tail = Some(number(0.0)?),
            "--starter" => {
                let found = Starter::ALL.into_iter().find(|s| s.id() == value);
                options.new.starter = found.ok_or_else(|| {
                    let names = Starter::ALL.map(Starter::id).join(", ");
                    format!("--starter: there is no {value:?}; there is {names}")
                })?;
            }
            "--without" => {
                for part in value.split(',') {
                    let new = &mut options.new;
                    *match part.trim() {
                        "tests" => &mut new.tests,
                        "guide" => &mut new.guide,
                        "completion" => &mut new.completion,
                        "makefile" => &mut new.makefile,
                        "gitignore" => &mut new.gitignore,
                        other => return Err(format!("--without: there is no part {other:?}")),
                    } = false;
                }
            }
            _ => unreachable!("only known options get here"),
        }
    }
    options.subject = match (subject, task) {
        (Some(subject), _) => subject.into(),
        (None, Task::New) => return Err("no folder given".to_owned()),
        (None, Task::Schema) => return Err("schema of what? tests or project".to_owned()),
        (None, _) => return Err("no project given".to_owned()),
    };
    if task == Task::Render && (options.input.is_none() || options.output.is_none()) {
        return Err("render needs --in and --out".to_owned());
    }
    Ok(options)
}

type AnyError = Box<dyn std::error::Error>;

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if arguments.iter().any(|a| a == "-h" || a == "--help") {
        print!("{HELP}");
        return ExitCode::SUCCESS;
    }
    let as_json = arguments.iter().any(|a| a == "--json");
    let result = match parse(arguments.into_iter()) {
        Ok(options) => run(&options),
        Err(message) => {
            eprintln!("error: {message}\n\n{HELP}");
            if as_json {
                print_json(&json!({ "passed": false, "error": message, "diagnostics": [] }));
            }
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("error: {error}");
            if as_json {
                let build = error.downcast_ref::<BuildError>();
                print_json(&json!({
                    "passed": false,
                    "error": error.to_string(),
                    "diagnostics": diagnostics(build.map_or(&[], BuildError::diagnostics)),
                }));
            }
            ExitCode::from(2)
        }
    }
}

fn run(options: &Options) -> Result<bool, AnyError> {
    match options.task {
        Task::Test => run_tests(options),
        Task::Inspect => inspect::run(options),
        Task::Render => render_file(options),
        Task::New => start_project(options),
        Task::Schema => {
            print!(
                "{}",
                match options.subject.to_str() {
                    Some("tests") => Suite::json_schema(),
                    Some("project") => ProjectConfig::json_schema(),
                    _ => return Err("there are schemas for: tests, project".into()),
                }
            );
            Ok(true)
        }
    }
}

fn print_json(value: &Value) {
    println!("{value:#}");
}

fn diagnostics(messages: &[Diagnostic]) -> Vec<Value> {
    let describe = |message: &Diagnostic| {
        json!({
            "level": match message.level {
                DiagnosticLevel::Warning => "warning",
                DiagnosticLevel::Error => "error",
            },
            "file": message.file,
            "line": message.line,
            "message": message.message,
        })
    };
    messages.iter().map(describe).collect()
}

fn finite(level: f64) -> Option<f64> {
    level.is_finite().then_some(level)
}

fn start_project(options: &Options) -> Result<bool, AnyError> {
    let folder = std::path::absolute(&options.subject)?;
    let files = options.new.create(&folder)?;
    if options.json {
        print_json(&json!({ "passed": true, "folder": folder, "files": files }));
    } else {
        println!("Created {} with {}", folder.display(), files.join(", "));
    }
    Ok(true)
}

fn run_tests(options: &Options) -> Result<bool, AnyError> {
    let project = Project::open(&options.subject)?;
    let board = load_board(&project, options.board.as_deref())?;
    let suite = Suite::load(&project)?;
    if let Some(folder) = &options.save {
        std::fs::create_dir_all(folder)?;
    }

    let build = Toolchain::find()?.build(&project)?;
    if !options.json {
        for warning in &build.warnings {
            println!("{warning}");
        }
        println!(
            "{}: built in {:.1} s",
            project.name(),
            build.duration.as_secs_f64()
        );
    }

    let mut outcomes = Vec::new();
    for test in suite.all_tests(&board) {
        let wanted = options
            .filter
            .as_ref()
            .is_none_or(|f| test.name.contains(f));
        if !wanted {
            continue;
        }
        let outcome = test.run(build.dll(), &board, project.directory())?;
        if !options.json {
            print_outcome(&outcome);
        }
        if let (Some(folder), Some(run)) = (&options.save, &outcome.run) {
            let path = folder.join(file_name(&outcome.name) + ".wav");
            write_wav(path, &run.output, run.format.sample_rate as u32)?;
        }
        outcomes.push(outcome);
    }
    if outcomes.is_empty() {
        return Err("no test matches the filter".into());
    }

    let failed = outcomes.iter().filter(|o| !o.passed()).count();
    if options.json {
        print_json(&json!({
            "project": project.name(),
            "passed": failed == 0,
            "warnings": diagnostics(&build.warnings),
            "tests": outcomes.iter().map(report).collect::<Vec<_>>(),
        }));
    } else {
        let mut runs = outcomes.iter().filter_map(|o| o.run.as_ref());
        if runs.any(|run| !run.plays_audio) {
            println!("Note: {NO_AUDIO}");
        }
        println!("{} passed, {failed} failed", outcomes.len() - failed);
    }
    Ok(failed == 0)
}

fn print_outcome(outcome: &Outcome) {
    let verdict = if outcome.passed() { "ok    " } else { "FAILED" };
    println!("  {verdict}  {}", outcome.name);
    for failure in &outcome.failures {
        println!("            {failure}");
    }
}

/// Replaces what Windows does not want in the name of a file.
fn file_name(name: &str) -> String {
    let is_plain = |c: char| c.is_alphanumeric() || " -_.".contains(c);
    name.chars()
        .map(|c| if is_plain(c) { c } else { '_' })
        .collect()
}

fn report(outcome: &Outcome) -> Value {
    let describe = |run: &Rendered| {
        let samples = run.output.as_flattened();
        json!({
            "plays_audio": run.plays_audio,
            "sample_rate": run.format.sample_rate,
            "block_size": run.format.block_size,
            "peak_db": finite(decibels(peak(samples))),
            "rms_db": finite(decibels(rms(samples))),
            "load": run.load,
            "main_loop_spins": run.main_loop_spins,
        })
    };
    json!({
        "name": outcome.name,
        "passed": outcome.passed(),
        "failures": outcome.failures,
        "run": outcome.run.as_ref().map(describe),
    })
}

fn render_file(options: &Options) -> Result<bool, AnyError> {
    let project = Project::open(&options.subject)?;
    let board = load_board(&project, options.board.as_deref())?;
    let (Some(input), Some(output)) = (&options.input, &options.output) else {
        unreachable!("checked while parsing");
    };
    // Absolute, because names in tests are relative to the project.
    let input = std::path::absolute(input)?;
    let (frames, rate) = read_wav(&input)?;
    let tail = options.tail.unwrap_or(2.0);
    let test = TestCase {
        input: Signal::Wav(input),
        seconds: frames.len() as f64 / f64::from(rate) + tail,
        controls: options.controls.iter().cloned().collect(),
        ..TestCase::new("render")
    };
    let build = Toolchain::find()?.build(&project)?;
    let outcome = test.run(build.dll(), &board, project.directory())?;
    if let Some(run) = &outcome.run {
        write_wav(output, &run.output, run.format.sample_rate as u32)?;
    }
    if options.json {
        print_json(&json!({
            "project": project.name(),
            "passed": outcome.run.is_some(),
            "output": outcome.run.as_ref().map(|_| std::path::absolute(output)).transpose()?,
            "problems": outcome.failures,
        }));
        return Ok(outcome.run.is_some());
    }
    for failure in &outcome.failures {
        eprintln!("warning: {failure}");
    }
    if outcome.run.is_some() {
        println!("wrote {}", Path::new(output).display());
    }
    Ok(outcome.run.is_some())
}
