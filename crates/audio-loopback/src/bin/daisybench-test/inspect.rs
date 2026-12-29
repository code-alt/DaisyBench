//! `daisybench-test inspect`: what the firmware did, for those who cannot see
//! the window.

use std::path::{Path, PathBuf};

use audio_loopback::analysis::{decibels, peak, rms, strongest_frequency};
use audio_loopback::{
    MidiInput, NO_AUDIO, Outcome, Rendered, Signal, Suite, TestCase, load_board, save_display,
    write_wav,
};
use mcu_runtime::{Build, MidiPort, Project, Toolchain};
use serde_json::{Map, Value, json};

use crate::{AnyError, Options, diagnostics, file_name, finite, print_json};

/// How many lines or messages are shown at most.
const MOST: usize = 200;
/// Into how many parts the run is divided to show how the level develops.
const PARTS: usize = 10;

/// Reads the value of `--input`.
pub fn signal(text: &str) -> Result<Signal, String> {
    let (level, length) = (0.25, None);
    Ok(match text {
        "off" => Signal::Silence,
        "sine" => Signal::Sine {
            hz: 440.0,
            level,
            length,
        },
        "noise" => Signal::Noise { level, length },
        "impulse" => Signal::Impulse {
            at: 0.0,
            level: 0.9,
        },
        // Its length is set once that of the run is known.
        "sweep" => Signal::Sweep {
            from_hz: 20.0,
            to_hz: 20_000.0,
            level,
            length: f64::NAN,
        },
        _ => {
            if let Some(hz) = text.strip_prefix("sine:") {
                let hz = hz.parse().ok().filter(|&hz: &f64| hz > 0.0);
                let hz = hz.ok_or_else(|| format!("--input: bad frequency in {text:?}"))?;
                Signal::Sine { hz, level, length }
            } else if text.to_ascii_lowercase().ends_with(".wav") {
                // Absolute, because names in tests are relative to the project.
                Signal::Wav(std::path::absolute(text).map_err(|e| e.to_string())?)
            } else {
                return Err(format!(
                    "--input: expected off, sine, sine:<hz>, noise, impulse, sweep or a \
                     .wav file, not {text:?}"
                ));
            }
        }
    })
}

/// Reads the value of `--midi`, such as `0.1 90 3c 64`.
pub fn midi(text: &str, uart: bool) -> Result<MidiInput, String> {
    let mut words = text.split_whitespace();
    let at = words.next().and_then(|w| w.parse().ok());
    let bytes: Option<Vec<u8>> = words.map(|w| u8::from_str_radix(w, 16).ok()).collect();
    match (at, bytes) {
        (Some(at), Some(bytes)) if !bytes.is_empty() => Ok(MidiInput { at, bytes, uart }),
        _ => Err(format!(
            "--midi: expected seconds and hexadecimal bytes, such as \"0.1 90 3c 64\", not {text:?}"
        )),
    }
}

pub fn run(options: &Options) -> Result<bool, AnyError> {
    let project = Project::open(&options.subject)?;
    let board = load_board(&project, options.board.as_deref())?;
    let mut test = match &options.test {
        Some(text) => {
            let mut tests = Suite::load(&project)?.all_tests(&board).into_iter();
            let test = tests.find(|t| t.name.contains(text));
            test.ok_or_else(|| format!("no test has a name with {text:?}"))?
        }
        None => TestCase::new("inspect"),
    };
    if let Some(seconds) = options.seconds {
        test.seconds = seconds;
    }
    if let Some(signal) = &options.signal {
        test.input = signal.clone();
        if let Signal::Sweep { length, .. } = &mut test.input {
            *length = test.seconds;
        }
    }
    for (control, value) in &options.controls {
        test.automation.remove(control);
        test.controls.insert(control.clone(), *value);
    }
    test.midi.extend(options.midi.iter().cloned());

    let build = Toolchain::find()?.build(&project)?;
    let outcome = test.run(build.dll(), &board, project.directory())?;
    let saved = match (&options.save, &outcome.run) {
        (Some(folder), Some(run)) => save(folder, run)?,
        _ => Saved::default(),
    };
    let report = report(&project, &test, &build, &outcome, &saved);
    if options.json {
        print_json(&report);
    } else {
        print_text(&report);
    }
    Ok(outcome.passed())
}

#[derive(Default)]
struct Saved {
    audio: Option<PathBuf>,
    /// In the order of the displays.
    displays: Vec<PathBuf>,
    card: Option<PathBuf>,
}

fn save(folder: &Path, run: &Rendered) -> Result<Saved, AnyError> {
    let folder = std::path::absolute(folder)?;
    std::fs::create_dir_all(&folder)?;
    let audio = folder.join("output.wav");
    write_wav(&audio, &run.output, run.format.sample_rate as u32)?;
    let mut displays = Vec::new();
    for (name, frame) in &run.displays {
        let path = folder.join(file_name(name) + ".png");
        save_display(&path, frame)?;
        displays.push(path);
    }
    // Not "sdcard", as this may be the project's folder.
    let card = run.card.as_ref().map(|card| {
        let folder = folder.join("sdcard-after");
        card.save(&folder).map(|()| folder)
    });
    Ok(Saved {
        audio: Some(audio),
        displays,
        card: card.transpose()?,
    })
}

/// Enough digits to be useful.
fn tidy(value: f64) -> Option<f64> {
    finite((value * 1e4).round() / 1e4)
}

fn level(samples: &[f32], rate: f64) -> Value {
    let part = samples.len().div_ceil(PARTS).max(1);
    let is_silent = peak(samples) < 1e-6;
    json!({
        "peak_db": tidy(decibels(peak(samples))),
        "rms_db": tidy(decibels(rms(samples))),
        "loudest_hz": if is_silent { None } else { tidy(strongest_frequency(samples, rate)) },
        "rms_db_over_time": samples
            .chunks(part)
            .map(|part| tidy(decibels(rms(part))))
            .collect::<Vec<_>>(),
    })
}

fn last<T>(all: &[T]) -> &[T] {
    &all[all.len().saturating_sub(MOST)..]
}

fn report(
    project: &Project,
    test: &TestCase,
    build: &Build,
    outcome: &Outcome,
    saved: &Saved,
) -> Value {
    let mut report = json!({
        "project": project.name(),
        "passed": outcome.passed(),
        "problems": outcome.failures,
        "warnings": diagnostics(&build.warnings),
        "seconds": test.seconds,
    });
    let Some(run) = &outcome.run else {
        return report;
    };
    let rate = f64::from(run.format.sample_rate);
    let side = |frames: &[audio_loopback::Frame], index: usize| {
        let samples: Vec<f32> = frames.iter().map(|f| f[index]).collect();
        level(&samples, rate)
    };
    let sides = |frames: &[audio_loopback::Frame]| json!({ "left": side(frames, 0), "right": side(frames, 1) });
    let controls: Map<String, Value> = (run.controls.iter())
        .map(|(name, value)| (name.clone(), json!(tidy(*value))))
        .collect();
    let leds: Map<String, Value> = (run.leds.iter())
        .map(|(name, trace)| {
            let sum: f64 = trace.iter().map(|&a| f64::from(a)).sum();
            let last = trace.last().map_or(0.0, |&a| f64::from(a));
            let mean = sum / trace.len().max(1) as f64;
            let entry = json!({ "ma": tidy(1e3 * last), "average_ma": tidy(1e3 * mean) });
            (name.clone(), entry)
        })
        .collect();
    let displays: Map<String, Value> = (run.displays.iter().enumerate())
        .map(|(index, (name, frame))| {
            let mut entry = json!({
                "width": frame.width,
                "height": frame.height,
                "lit_pixels": frame.lit(),
            });
            match saved.displays.get(index) {
                Some(path) => entry["picture"] = json!(path),
                None => entry["rows"] = frame.to_string().lines().collect(),
            }
            (name.clone(), entry)
        })
        .collect();
    let texts: Map<String, Value> = (run.texts.iter())
        .map(|(name, lines)| (name.clone(), json!(lines)))
        .collect();
    let lights: Map<String, Value> = (run.lights.iter())
        .map(|(name, colors)| {
            let hex = colors
                .iter()
                .map(|[r, g, b]| format!("#{r:02x}{g:02x}{b:02x}"));
            (name.clone(), hex.collect())
        })
        .collect();
    let volts: Map<String, Value> = (run.nets.iter())
        .map(|(name, volts)| (name.clone(), json!(volts.and_then(tidy))))
        .collect();
    let pins: Map<String, Value> = (run.pins.iter())
        .map(|pin| {
            let entry = json!({
                "label": pin.label,
                "mode": pin.mode,
                "pull": pin.pull,
                "volts": pin.volts.and_then(tidy),
            });
            (pin.pin.clone(), entry)
        })
        .collect();
    let midi: Vec<Value> = (last(&run.midi).iter())
        .map(|message| {
            let port = match message.port {
                MidiPort::Usb => "usb",
                MidiPort::Uart => "uart",
            };
            json!({ "at": tidy(message.at), "port": port, "bytes": message.bytes })
        })
        .collect();
    let card = run.card.as_ref().map(|card| card.files());
    let files = card.iter().flatten().take(MOST);
    let files: Vec<_> = files
        .map(|file| json!({ "name": file.name, "bytes": file.bytes }))
        .collect();
    let rest = json!({
        "plays_audio": run.plays_audio,
        "sample_rate": run.format.sample_rate,
        "block_size": run.format.block_size,
        "input": sides(&run.input),
        "output": sides(&run.output),
        "saved_audio": saved.audio,
        "controls": controls,
        "leds": leds,
        "displays": displays,
        "text_displays": texts,
        "lights": lights,
        "net_volts": volts,
        "pins": pins,
        "printed": last(&run.printed),
        "printed_lines": run.printed.len(),
        "midi_sent": midi,
        "midi_messages": run.midi.len(),
        "sd_card": card.as_ref().map(|all| json!({
            "files": files,
            "file_count": all.len(),
            "saved": saved.card,
        })),
    });
    let (Value::Object(all), Value::Object(rest)) = (&mut report, rest) else {
        unreachable!("both are objects");
    };
    all.extend(rest);
    report
}

/// The same report for people.
fn print_text(report: &Value) {
    let entries = |name: &str| {
        let entries = report[name].as_object();
        entries.into_iter().flatten().filter(|(_, v)| !v.is_null())
    };
    let number = |value: &Value, unit: &str| match value.as_f64() {
        Some(number) => format!("{number:.2} {unit}"),
        None => "none".to_owned(),
    };
    let texts = |name: &str| report[name].as_array().into_iter().flatten();

    println!(
        "{}: ran for {} s",
        report["project"].as_str().unwrap_or_default(),
        report["seconds"]
    );
    for problem in texts("problems") {
        println!("  PROBLEM: {}", problem.as_str().unwrap_or_default());
    }
    for warning in texts("warnings") {
        println!(
            "  warning: {}({}): {}",
            warning["file"].as_str().unwrap_or_default(),
            warning["line"],
            warning["message"].as_str().unwrap_or_default()
        );
    }
    if report["output"].is_null() {
        return;
    }
    println!("\nLevels");
    for direction in ["input", "output"] {
        for side in ["left", "right"] {
            let level = &report[direction][side];
            println!(
                "  {:<12}  peak {}, average {}, loudest at {}",
                format!("{direction} {side}"),
                number(&level["peak_db"], "dB"),
                number(&level["rms_db"], "dB"),
                number(&level["loudest_hz"], "Hz")
            );
        }
    }
    if report["plays_audio"] == false {
        println!("  {NO_AUDIO}");
    }
    println!("\nControls and LEDs");
    for (name, value) in entries("controls") {
        println!("  {name:<12}  {value}");
    }
    for (name, led) in entries("leds") {
        println!("  {name:<12}  {}", number(&led["ma"], "mA"));
    }
    for (name, colors) in entries("lights") {
        let colors = colors.as_array().into_iter().flatten();
        let colors: Vec<_> = colors.filter_map(Value::as_str).collect();
        println!("  {name:<12}  {}", colors.join(" "));
    }
    println!("\nPins");
    for (name, pin) in entries("pins") {
        println!(
            "  {name:<12}  {}, {}  {}",
            pin["mode"].as_str().unwrap_or_default(),
            number(&pin["volts"], "V"),
            pin["label"].as_str().unwrap_or_default()
        );
    }
    println!("\nNets");
    for (name, volts) in entries("net_volts") {
        println!("  {name:<12}  {}", number(volts, "V"));
    }
    for (name, lines) in entries("text_displays") {
        println!("\nDisplay {name}");
        for line in lines.as_array().into_iter().flatten() {
            println!("  {}", line.as_str().unwrap_or_default());
        }
    }
    for (name, display) in entries("displays") {
        println!("\nDisplay {name}: {} pixels lit", display["lit_pixels"]);
        for row in display["rows"].as_array().into_iter().flatten() {
            println!("  {}", row.as_str().unwrap_or_default());
        }
        if let Some(path) = display["picture"].as_str() {
            println!("  saved as {path}");
        }
    }
    if let Some(path) = report["saved_audio"].as_str() {
        println!("\nAudio saved as {path}");
    }
    let card = &report["sd_card"];
    if !card.is_null() {
        println!("\nSD card");
        for file in card["files"].as_array().into_iter().flatten() {
            let name = file["name"].as_str().unwrap_or_default();
            println!("  {name}, {} bytes", file["bytes"]);
        }
        if let Some(path) = card["saved"].as_str() {
            println!("  saved as {path}");
        }
    }
    if report["printed_lines"] != 0 {
        println!("\nPrinted ({} lines)", report["printed_lines"]);
        for line in texts("printed") {
            println!("  {}", line.as_str().unwrap_or_default());
        }
    }
    if report["midi_messages"] != 0 {
        println!("\nMIDI sent ({} messages)", report["midi_messages"]);
        for message in texts("midi_sent") {
            let bytes = message["bytes"].as_array().into_iter().flatten();
            let bytes: String = bytes
                .map(|b| format!(" {:02x}", b.as_u64().unwrap_or_default()))
                .collect();
            println!(
                "  {} s  {} {bytes}",
                message["at"],
                message["port"].as_str().unwrap_or_default()
            );
        }
    }
}
