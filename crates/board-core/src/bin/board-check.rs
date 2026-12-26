//! Command-line front end for `board-core`.

use std::fs;
use std::process::ExitCode;

use board_core::erc::ValidationError;
use board_core::{Board, ErcOptions, McuPinKind, ProfileRegistry, kicad, validate};
use serde_json::json;

const USAGE: &str = "\
Usage:
  board-check check <board.json> [--json] [--allow-5v-inputs]
  board-check import <netlist.net> [-o <board.json>]
  board-check pinout [<profile>]
  board-check schema

Exit codes: 0 = passed, 1 = the board has errors, 2 = could not run.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args.as_slice() {
        ["check", rest @ ..] => check(rest),
        ["import", path] => import(path, None),
        ["import", path, "-o", output] | ["import", "-o", output, path] => {
            import(path, Some(output))
        }
        ["pinout"] => pinout("daisy_seed"),
        ["pinout", profile] => pinout(profile),
        ["schema"] => {
            print!("{}", Board::json_schema());
            Ok(ExitCode::SUCCESS)
        }
        ["help" | "--help" | "-h"] => {
            println!("{USAGE}");
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(USAGE.to_owned()),
    };
    result.unwrap_or_else(|message| {
        eprintln!("{message}");
        ExitCode::from(2)
    })
}

fn check(args: &[&str]) -> Result<ExitCode, String> {
    let mut path = None;
    let mut as_json = false;
    let mut options = ErcOptions::default();
    for &arg in args {
        match arg {
            "--json" => as_json = true,
            "--allow-5v-inputs" => options.allow_five_volt_digital_inputs = true,
            _ if arg.starts_with('-') || path.is_some() => return Err(USAGE.to_owned()),
            _ => path = Some(arg),
        }
    }
    let board = match Board::load(path.ok_or(USAGE)?) {
        Ok(board) => board,
        Err(error) => {
            if as_json {
                println!(
                    "{:#}",
                    json!({ "passed": false, "error": error.to_string() })
                );
            }
            return Err(error.to_string());
        }
    };

    let result = validate(board, &ProfileRegistry::default(), options);
    let passed = result.is_ok();
    let (text, mut value) = match result {
        Ok(board) => (board.report().to_string(), json!(board.report())),
        Err(ValidationError::Electrical(report)) => (report.to_string(), json!(report)),
        // The electrical rules cannot run until every name resolves.
        Err(ValidationError::Structure(errors)) => {
            let lines: Vec<_> = errors.iter().map(ToString::to_string).collect();
            let text = ValidationError::Structure(errors).to_string();
            (text, json!({ "structure_errors": lines }))
        }
    };
    if as_json {
        value["passed"] = json!(passed);
        println!("{value:#}");
    } else {
        println!("{text}");
    }
    Ok(if passed {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    })
}

fn import(path: &str, output: Option<&str>) -> Result<ExitCode, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("cannot read {path}: {e}"))?;
    let import = kicad::import_netlist(&text, &ProfileRegistry::default())
        .map_err(|e| format!("{path}: {e}"))?;
    for note in &import.notes {
        eprintln!("note: {note}");
    }
    let json = import.board.to_json();
    match output {
        Some(output) => {
            fs::write(output, json).map_err(|e| format!("cannot write {output}: {e}"))?;
        }
        None => print!("{json}"),
    }
    Ok(ExitCode::SUCCESS)
}

fn pinout(profile: &str) -> Result<ExitCode, String> {
    let registry = ProfileRegistry::default();
    let profile = registry.get(profile).ok_or_else(|| {
        let known: Vec<_> = registry.ids().collect();
        format!("unknown profile {profile}; available: {}", known.join(", "))
    })?;
    println!("{}", profile.display_name());
    for pin in profile.pins() {
        let kind = match pin.kind {
            McuPinKind::Io {
                max_volts,
                five_volt_tolerant,
            } => {
                let tolerant = if five_volt_tolerant {
                    ", 5 V tolerant"
                } else {
                    ""
                };
                format!("I/O 0 to {max_volts} V{tolerant}")
            }
            McuPinKind::AudioIn { max_abs_volts } => format!("audio in, +/-{max_abs_volts} V"),
            McuPinKind::AudioOut { .. } => "audio out".to_owned(),
            McuPinKind::PowerIn {
                min_volts,
                max_volts,
            } => {
                format!("supply in, {min_volts} to {max_volts} V")
            }
            McuPinKind::PowerOut { volts } => format!("supply out, {volts} V"),
            McuPinKind::Ground => "ground".to_owned(),
        };
        let functions: Vec<_> = pin.functions.iter().map(ToString::to_string).collect();
        println!(
            "{:>3}  {:<12} {:<12} {:<28} {}",
            pin.pad,
            pin.name,
            pin.aliases.join(" "),
            kind,
            functions.join(" ")
        );
    }
    Ok(ExitCode::SUCCESS)
}
