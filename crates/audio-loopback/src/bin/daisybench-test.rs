//! Command-line test runner. See `--help`.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use audio_loopback::analysis::{decibels, peak, rms};
use audio_loopback::{Outcome, Rendered, Signal, Suite, TestCase, load_board, read_wav, write_wav};
use mcu_runtime::{Project, Toolchain};
use serde_json::json;

const HELP: &str = "\
Compiles Daisy firmware for the desktop, runs it on test signals and checks the result.

Usage:
  daisybench-test <project> [options]              run the project's tests
  daisybench-test render <project> --in <wav> --out <wav> [options]
                                                   process a file

<project> is a folder with C++ source code or a single .cpp file. Tests are read
from tests.json in that folder; the board comes from daisybench.json.

Options:
  --board <file>          use another board.json
  --set <control>=<value> position of a control when rendering, e.g. RV1=0.5
  --filter <text>         run only tests whose name contains the text
  --save <folder>         write the output of every test as a WAV file
  --tail <seconds>        when rendering, continue after the input ends (default 2)
  --json                  print the results as JSON
  -h, --help              show this help

Exit status: 0 if everything passed, 1 if a test failed, 2 if nothing could be run.
";

#[derive(Default)]
struct Options {
    render: bool,
    project: Option<PathBuf>,
    board: Option<PathBuf>,
    input: Option<PathBuf>,
    output: Option<PathBuf>,
    controls: Vec<(String, f64)>,
    filter: Option<String>,
    save: Option<PathBuf>,
    tail: Option<f64>,
    json: bool,
}

fn parse(arguments: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut options = Options::default();
    let mut arguments = arguments.peekable();
    options.render = arguments.next_if(|a| a == "render").is_some();
    while let Some(argument) = arguments.next() {
        let mut value = || {
            let next = arguments.next();
            next.ok_or_else(|| format!("{argument} needs a value"))
        };
        match argument.as_str() {
            "--board" => options.board = Some(value()?.into()),
            "--in" => options.input = Some(value()?.into()),
            "--out" => options.output = Some(value()?.into()),
            "--filter" => options.filter = Some(value()?),
            "--save" => options.save = Some(value()?.into()),
            "--json" => options.json = true,
            "--tail" => {
                let text = value()?;
                let seconds = text.parse().ok().filter(|s: &f64| *s >= 0.0);
                options.tail = Some(seconds.ok_or(format!("--tail: bad number {text:?}"))?);
            }
            "--set" => {
                let text = value()?;
                let setting = text
                    .split_once('=')
                    .and_then(|(name, value)| Some((name.to_owned(), value.parse().ok()?)));
                options
                    .controls
                    .push(setting.ok_or(format!("--set: expected CONTROL=NUMBER, not {text:?}"))?);
            }
            _ if argument.starts_with('-') => return Err(format!("unknown option {argument}")),
            _ if options.project.is_none() => options.project = Some(argument.into()),
            _ => return Err(format!("unexpected argument {argument}")),
        }
    }
    if options.project.is_none() {
        return Err("no project given".to_owned());
    }
    if options.render && (options.input.is_none() || options.output.is_none()) {
        return Err("render needs --in and --out".to_owned());
    }
    Ok(options)
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if arguments.iter().any(|a| a == "-h" || a == "--help") {
        print!("{HELP}");
        return ExitCode::SUCCESS;
    }
    let options = match parse(arguments.into_iter()) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("error: {message}\n\n{HELP}");
            return ExitCode::from(2);
        }
    };
    let result = if options.render {
        render_file(&options)
    } else {
        run_tests(&options)
    };
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::from(2)
        }
    }
}

type AnyError = Box<dyn std::error::Error>;

fn open(options: &Options) -> Result<Project, AnyError> {
    let path = options.project.as_deref().unwrap_or(Path::new("."));
    Ok(Project::open(path)?)
}

fn run_tests(options: &Options) -> Result<bool, AnyError> {
    let project = open(options)?;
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
            save(folder, &outcome.name, run)?;
        }
        outcomes.push(outcome);
    }
    if outcomes.is_empty() {
        return Err("no test matches the filter".into());
    }

    let failed = outcomes.iter().filter(|o| !o.passed()).count();
    if options.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&report(&project, &outcomes))?
        );
    } else {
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

fn save(folder: &Path, name: &str, run: &Rendered) -> Result<(), AnyError> {
    let is_plain = |c: char| c.is_alphanumeric() || " -_.".contains(c);
    let name: String = name
        .chars()
        .map(|c| if is_plain(c) { c } else { '_' })
        .collect();
    let rate = run.format.sample_rate as u32;
    write_wav(folder.join(name + ".wav"), &run.output, rate)?;
    Ok(())
}

fn report(project: &Project, outcomes: &[Outcome]) -> serde_json::Value {
    let finite = |level: f64| level.is_finite().then_some(level);
    let tests: Vec<_> = outcomes
        .iter()
        .map(|outcome| {
            let run = outcome.run.as_ref().map(|run| {
                let samples = run.output.as_flattened();
                json!({
                    "sample_rate": run.format.sample_rate,
                    "block_size": run.format.block_size,
                    "peak_db": finite(decibels(peak(samples))),
                    "rms_db": finite(decibels(rms(samples))),
                    "load": run.load,
                    "main_loop_spins": run.main_loop_spins,
                })
            });
            json!({
                "name": outcome.name,
                "passed": outcome.passed(),
                "failures": outcome.failures,
                "run": run,
            })
        })
        .collect();
    json!({
        "project": project.name(),
        "passed": outcomes.iter().all(Outcome::passed),
        "tests": tests,
    })
}

fn render_file(options: &Options) -> Result<bool, AnyError> {
    let project = open(options)?;
    let board = load_board(&project, options.board.as_deref())?;
    let (Some(input), Some(output)) = (&options.input, &options.output) else {
        unreachable!("checked while parsing");
    };
    // Absolute, because names in tests are relative to the project.
    let input = std::path::absolute(input)?;
    let (frames, rate) = read_wav(&input)?;
    let tail = options.tail.unwrap_or(2.0);
    let test = TestCase {
        name: "render".to_owned(),
        input: Signal::Wav(input),
        seconds: frames.len() as f64 / f64::from(rate) + tail,
        controls: options.controls.iter().cloned().collect(),
        automation: Default::default(),
        midi: Vec::new(),
        allow: Vec::new(),
        checks: Vec::new(),
        prints: Vec::new(),
        sends_midi: Vec::new(),
    };
    let build = Toolchain::find()?.build(&project)?;
    let outcome = test.run(build.dll(), &board, project.directory())?;
    for failure in &outcome.failures {
        eprintln!("warning: {failure}");
    }
    let Some(run) = &outcome.run else {
        return Ok(false);
    };
    write_wav(output, &run.output, run.format.sample_rate as u32)?;
    println!("wrote {}", output.display());
    Ok(true)
}
