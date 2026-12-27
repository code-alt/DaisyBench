//! Builds programs for a real Daisy and puts them there. See `--help`.

use std::io::ErrorKind;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use daisy_link::{
    Board, Failure, Hardware, Job, Lines, Need, Program, Progress, Step, Usb, driver, run,
};
use mcu_runtime::{Diagnostic, DiagnosticLevel};
use serde_json::{Value, json};

const HELP: &str = "\
Builds firmware for a real Daisy Seed and puts it there by USB. Needs no other software.

Usage:
  daisybench-flash build <project>     build a project for the Daisy, and show how much
                                       memory it takes; needs no Daisy
  daisybench-flash send <project>      build it and put it on the Daisy
  daisybench-flash send <file.bin>     put a finished program on the Daisy
  daisybench-flash save <file.bin>     copy the program that is on the Daisy to a file
  daisybench-flash blink               put a program there that blinks the light
  daisybench-flash bootloader          put Electrosmith's bootloader there, for programs
                                       of more than 128 KB
  daisybench-flash status              show whether a Daisy is connected
  daisybench-flash driver              let Windows talk to the Daisy; necessary once, and
                                       Windows asks for permission
  daisybench-flash listen              show what the program on the Daisy prints

<project> is a folder with C++ source code or a single .cpp file.

The Daisy has to wait for the program: hold its BOOT button, press and release RESET,
then release BOOT. send, save, blink and bootloader wait for that.

Options:
  --wait <seconds>        how long to wait for the Daisy (default 60)
  --seconds <n>           listen for this long (default: until Ctrl+C)
  --json                  print the result as JSON, also if there is an error
  -h, --help              show this help

Exit status: 0 if it worked, 1 if the program does not compile or fit, 2 if anything
else went wrong.
";

enum Task {
    Job(Job),
    Status,
    Driver,
    Listen,
}

struct Options {
    task: Task,
    json: bool,
    wait: Duration,
    seconds: Option<Duration>,
}

fn parse(arguments: &[String]) -> Result<Options, String> {
    let mut words = Vec::new();
    let mut json = false;
    let mut wait = Duration::from_secs(60);
    let mut seconds = None;
    let mut rest = arguments.iter();
    while let Some(argument) = rest.next() {
        let mut number = || {
            let number = rest.next().and_then(|v| v.parse().ok());
            let time = number.and_then(|n| Duration::try_from_secs_f64(n).ok());
            time.ok_or_else(|| format!("{argument} needs a number of seconds"))
        };
        match argument.as_str() {
            "--json" => json = true,
            "--wait" => wait = number()?,
            "--seconds" => seconds = Some(number()?),
            _ if argument.starts_with('-') => return Err(format!("unknown option {argument}")),
            word => words.push(word),
        }
    }
    let is_program = |path: &str| {
        let extension = PathBuf::from(path)
            .extension()
            .map(|e| e.to_ascii_lowercase());
        extension.is_some_and(|e| e == "bin")
    };
    let task = match *words.as_slice() {
        ["build", project] => Task::Job(Job::Build(project.into())),
        ["send", file] if is_program(file) => Task::Job(Job::SendFile(file.into())),
        ["send", project] => Task::Job(Job::Send(project.into())),
        ["save", file] => Task::Job(Job::Save(file.into())),
        ["blink"] => Task::Job(Job::Blink),
        ["bootloader"] => Task::Job(Job::Bootloader),
        ["status"] => Task::Status,
        ["driver"] => Task::Driver,
        ["listen"] => Task::Listen,
        [] => return Err("nothing to do".to_owned()),
        ["build" | "send"] => return Err("no project given".to_owned()),
        ["save"] => return Err("no file given".to_owned()),
        _ => return Err(format!("cannot understand {:?}", words.join(" "))),
    };
    Ok(Options {
        task,
        json,
        wait,
        seconds,
    })
}

fn main() -> ExitCode {
    driver::install_if_asked();
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if arguments.iter().any(|a| a == "-h" || a == "--help") {
        print!("{HELP}");
        return ExitCode::SUCCESS;
    }
    let as_json = arguments.iter().any(|a| a == "--json");
    let options = match parse(&arguments) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("error: {message}\n\n{HELP}");
            if as_json {
                print_json(&failure(&message.into()));
            }
            return ExitCode::from(2);
        }
    };
    let result = match &options.task {
        Task::Job(job) => work(job, &options),
        Task::Status => {
            show_status(options.json);
            Ok(())
        }
        Task::Driver => install_driver(options.json),
        Task::Listen => listen(&options),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            for diagnostic in &error.diagnostics {
                eprintln!("{diagnostic}");
            }
            eprintln!("error: {}", error.message);
            if options.json {
                print_json(&failure(&error));
            }
            let is_about_program = !error.diagnostics.is_empty()
                || error.message.contains("too large")
                || error.message.contains(" KB more ");
            ExitCode::from(if is_about_program { 1 } else { 2 })
        }
    }
}

fn work(job: &Job, options: &Options) -> Result<(), Failure> {
    let deadline = Instant::now() + options.wait;
    let mut last = String::new();
    let mut missing = None;
    let done = run(job, &Usb, &mut |step| {
        let text = match step {
            Step::Building => "Building".to_owned(),
            Step::Waiting(need) => {
                missing = Some(need);
                let driver = match need {
                    Need::Driver => " Run: daisybench-flash driver",
                    _ => "",
                };
                format!("{}{driver}", need.advice())
            }
            Step::Working(progress) => {
                missing = None;
                match progress {
                    Progress::Erasing(_) => "Erasing",
                    Progress::Writing(_) => "Writing",
                    Progress::Checking(_) => "Checking",
                    Progress::Reading(_) => "Reading",
                }
                .to_owned()
            }
        };
        if text != last {
            eprintln!("{text}");
            last = text;
        }
        !matches!(step, Step::Waiting(_)) || Instant::now() < deadline
    });
    let done = done.map_err(|error| match missing {
        Some(need) if error.is_cancelled() => {
            format!("no Daisy was ready in time. {}", need.advice()).into()
        }
        _ => error,
    })?;
    if options.json {
        let mut value = json!({ "passed": true, "message": done.message });
        if let Some(program) = &done.program {
            value["program"] = describe(program);
        }
        print_json(&value);
        return Ok(());
    }
    if let Some(program) = &done.program {
        for warning in &program.warnings {
            println!("{warning}");
        }
        for region in program.memory.iter().filter(|r| r.used > 0) {
            println!(
                "  {:<18} {:>8.1} of {} KB, {:.0} %",
                region.title(),
                region.used as f64 / 1024.0,
                region.size >> 10,
                region.used as f64 * 100.0 / region.size.max(1) as f64
            );
        }
        println!("  {}", program.path.display());
    }
    println!("{}", done.message);
    Ok(())
}

fn show_status(as_json: bool) {
    let board = Usb.look();
    let (state, text) = match &board {
        Board::Absent => (
            "absent",
            "No Daisy to be seen. One that runs a program without USB cannot be seen \
             either."
                .to_owned(),
        ),
        Board::Printing { port } => ("printing", format!("A Daisy runs and prints to {port}.")),
        Board::NeedsDriver => ("needs_driver", Need::Driver.advice().to_owned()),
        Board::Ready => ("ready", "The Daisy waits for a program.".to_owned()),
    };
    if as_json {
        let port = match &board {
            Board::Printing { port } => Some(port),
            _ => None,
        };
        print_json(&json!({ "passed": true, "board": state, "port": port, "message": text }));
    } else {
        println!("{text}");
    }
}

fn install_driver(as_json: bool) -> Result<(), Failure> {
    let message = match Usb.look() {
        Board::Ready => "The driver is installed already.",
        Board::NeedsDriver => {
            Usb.install_driver()?;
            "The driver is installed."
        }
        _ => {
            let advice = Need::UpdateMode.advice();
            return Err(format!("the Daisy has to be ready for that. {advice}").into());
        }
    };
    if as_json {
        print_json(&json!({ "passed": true, "message": message }));
    } else {
        println!("{message}");
    }
    Ok(())
}

/// Shows what the Daisy prints, also when it comes back after a reset.
fn listen(options: &Options) -> Result<(), Failure> {
    let deadline = options.seconds.map(|time| Instant::now() + time);
    let is_over = || deadline.is_some_and(|deadline| Instant::now() >= deadline);
    let mut all = Vec::new();
    let mut found = false;
    while !is_over() {
        let Board::Printing { port } = Usb.look() else {
            std::thread::sleep(Duration::from_millis(200));
            continue;
        };
        let mut source = Usb.listen(&port)?;
        if !found {
            eprintln!("Listening to {port}");
        }
        found = true;
        let mut lines = Lines::default();
        let mut buffer = [0; 1024];
        while !is_over() {
            match source.read(&mut buffer) {
                Ok(length) => {
                    for line in lines.add(&buffer[..length]) {
                        if options.json {
                            all.push(line);
                        } else {
                            println!("{line}");
                        }
                    }
                }
                Err(error) if error.kind() == ErrorKind::TimedOut => {}
                Err(_) => break,
            }
        }
    }
    if !found {
        let message = "no Daisy printed anything; its program has to call hw.StartLog()";
        return Err(message.to_owned().into());
    }
    if options.json {
        print_json(&json!({ "passed": true, "printed": all }));
    }
    Ok(())
}

fn print_json(value: &Value) {
    println!("{value:#}");
}

fn failure(error: &Failure) -> Value {
    json!({
        "passed": false,
        "error": error.message,
        "diagnostics": diagnostics(&error.diagnostics),
    })
}

fn describe(program: &Program) -> Value {
    let region = |r: &daisy_link::Region| json!({ "name": r.name, "used": r.used, "size": r.size });
    json!({
        "name": program.name,
        "file": program.path,
        "bytes": program.data.len(),
        "address": format!("{:#010x}", program.address),
        "memory": program.memory.iter().map(region).collect::<Vec<_>>(),
        "warnings": diagnostics(&program.warnings),
    })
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
