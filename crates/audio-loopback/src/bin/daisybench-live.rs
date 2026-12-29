//! Runs firmware live from the command line. See `--help`.

use std::io::BufRead;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use audio_loopback::analysis::decibels;
use audio_loopback::live::{
    AudioSettings, Clip, DeviceInfo, Input, InputChannels, Live, MidiSettings, Output, ScopeFrame,
    audio_devices, midi_ports,
};
use audio_loopback::{Recorder, Signal, load_board};
use mcu_runtime::{BuildState, Fault, LogSource, MidiPort, Project, Toolchain};
use rtrb::Consumer;
use sim_devices::ControlKind;

const HELP: &str = "\
Runs Daisy firmware live, with sound and MIDI, and rebuilds it when you save a file.

Usage:
  daisybench-live <project> [options]
  daisybench-live --list                 show audio devices and MIDI ports

<project> is a folder with C++ source code or a single .cpp file.

Sound:
  --output <device>       default, off, or part of a device's name (default: default)
  --volume <dB>           monitoring volume (default: -12)
  --input <source>        off, sine, noise, impulse, a .wav file, default, or part
                          of a device's name (default: off). Use headphones with a
                          microphone, or it will howl.
  --input-channel <n>     1, 2 or both (default: both)
  --input-gain <dB>       (default: 0)
  --buffer <frames>       buffer size to ask the output device for
  --record <file.wav>     save what the firmware plays

MIDI:
  --midi-in <port>        part of a port's name
  --midi-out <port>
  --midi-din              the firmware listens to the serial port instead of USB
  --midi-loopback         send the firmware's own messages back to it

Board:
  --board <file>          use another board.json
  --set <control>=<value> starting position of a control, e.g. RV1=0.5
  --automation <file>     JSON with curves for controls, as in tests.json

  --seconds <n>           stop after this long
  -h, --help              show this help

While it runs, type:
  RV1=0.5                 move a control
  midi 90 3c 64           send a message to the firmware, in hexadecimal
  volume -20              change the volume
  show                    print controls, LEDs and displays
  status                  print levels, load and dropouts
  rebuild                 rebuild the firmware
  quit

Exit status: 0 if the firmware was running at the end, 1 if it was not or did
something it should not, 2 if nothing could be run.
";

const TICK: Duration = Duration::from_millis(20);
const DEFAULT_VOLUME_DB: f64 = -12.0;

type AnyError = Box<dyn std::error::Error>;

#[derive(Default)]
struct Options {
    list: bool,
    project: Option<PathBuf>,
    board: Option<PathBuf>,
    output: Option<String>,
    input: Option<String>,
    input_channels: InputChannels,
    volume: Option<f64>,
    input_gain: f64,
    buffer_frames: Option<u32>,
    record: Option<PathBuf>,
    midi_in: Option<String>,
    midi_out: Option<String>,
    midi_din: bool,
    midi_loopback: bool,
    controls: Vec<(String, f64)>,
    automation: Option<PathBuf>,
    seconds: Option<f64>,
}

fn parse(mut arguments: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut options = Options::default();
    while let Some(argument) = arguments.next() {
        let mut value = || {
            let next = arguments.next();
            next.ok_or_else(|| format!("{argument} needs a value"))
        };
        let number = |text: String| -> Result<f64, String> {
            let number = text.parse().ok().filter(|n: &f64| n.is_finite());
            number.ok_or(format!("{argument}: bad number {text:?}"))
        };
        match argument.as_str() {
            "--list" => options.list = true,
            "--board" => options.board = Some(value()?.into()),
            "--output" => options.output = Some(value()?),
            "--input" => options.input = Some(value()?),
            "--input-channel" => {
                options.input_channels = match value()?.as_str() {
                    "1" => InputChannels::First,
                    "2" => InputChannels::Second,
                    "both" => InputChannels::Stereo,
                    other => return Err(format!("--input-channel: 1, 2 or both, not {other:?}")),
                }
            }
            "--volume" => options.volume = Some(number(value()?)?),
            "--input-gain" => options.input_gain = number(value()?)?,
            "--buffer" => {
                let text = value()?;
                let frames = text.parse().ok().filter(|n| (16..=8192).contains(n));
                options.buffer_frames =
                    Some(frames.ok_or(format!("--buffer: 16 to 8192 frames, not {text:?}"))?);
            }
            "--record" => options.record = Some(value()?.into()),
            "--midi-in" => options.midi_in = Some(value()?),
            "--midi-out" => options.midi_out = Some(value()?),
            "--midi-din" => options.midi_din = true,
            "--midi-loopback" => options.midi_loopback = true,
            "--set" => {
                let text = value()?;
                let setting = assignment(&text);
                options
                    .controls
                    .push(setting.ok_or(format!("--set: expected CONTROL=NUMBER, not {text:?}"))?);
            }
            "--automation" => options.automation = Some(value()?.into()),
            "--seconds" => options.seconds = Some(number(value()?)?),
            _ if argument.starts_with('-') => return Err(format!("unknown option {argument}")),
            _ if options.project.is_none() => options.project = Some(argument.into()),
            _ => return Err(format!("unexpected argument {argument}")),
        }
    }
    if options.project.is_none() && !options.list {
        return Err("no project given".to_owned());
    }
    Ok(options)
}

/// Reads `RV1=0.5`.
fn assignment(text: &str) -> Option<(String, f64)> {
    let (name, value) = text.split_once('=')?;
    let value = value.trim().parse().ok().filter(|v: &f64| v.is_finite())?;
    Some((name.trim().to_owned(), value))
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
    if options.list {
        list();
        return ExitCode::SUCCESS;
    }
    match run(&options) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::from(2)
        }
    }
}

fn list() {
    let print = |title: &str, names: Vec<String>| {
        println!("{title}:");
        if names.is_empty() {
            println!("  none");
        }
        for name in names {
            println!("  {name}");
        }
    };
    let devices = audio_devices();
    let names = |devices: Vec<DeviceInfo>, default: Option<String>| {
        let mark = |name: String| match &default {
            Some(default) if *default == name => format!("{name} (default)"),
            _ => name,
        };
        devices.into_iter().map(|d| mark(d.name)).collect()
    };
    print(
        "Audio outputs",
        names(devices.outputs, devices.default_output),
    );
    print("Audio inputs", names(devices.inputs, devices.default_input));
    let ports = midi_ports();
    print("MIDI inputs", ports.inputs);
    print("MIDI outputs", ports.outputs);
}

/// Finds the one name that contains `part`, ignoring case. An exact match wins.
fn choose(what: &str, part: &str, names: &[&str]) -> Result<usize, String> {
    if let Some(exact) = names.iter().position(|n| *n == part) {
        return Ok(exact);
    }
    let part_lower = part.to_lowercase();
    let matching = |n: &&str| n.to_lowercase().contains(&part_lower);
    let found: Vec<usize> = (0..names.len()).filter(|&i| matching(&names[i])).collect();
    match found[..] {
        [one] => Ok(one),
        [] => Err(format!(
            "no {what} is called {part:?}; there is {}",
            names.join(", ")
        )),
        _ => {
            let found: Vec<&str> = found.iter().map(|&i| names[i]).collect();
            Err(format!("{part:?} could be any of {}", found.join(", ")))
        }
    }
}

fn choose_device(what: &str, part: &str, devices: &[DeviceInfo]) -> Result<String, String> {
    let names: Vec<&str> = devices.iter().map(|d| d.name.as_str()).collect();
    choose(what, part, &names).map(|i| devices[i].id.clone())
}

fn audio_settings(options: &Options) -> Result<AudioSettings, AnyError> {
    let output = match options.output.as_deref() {
        None | Some("default") => Output::Default,
        Some("off") => Output::Off,
        Some(name) => Output::Device(choose_device(
            "audio output",
            name,
            &audio_devices().outputs,
        )?),
    };
    let generated = |signal| -> Result<Input, AnyError> {
        Ok(Input::Clip(Arc::new(Clip::from_signal(&signal, 1.0)?)))
    };
    let (level, length) = (0.25, None);
    let input = match options.input.as_deref() {
        None | Some("off") => Input::Silence,
        Some("default") => Input::Default,
        Some("sine") => generated(Signal::Sine {
            hz: 440.0,
            level,
            length,
        })?,
        Some("noise") => generated(Signal::Noise { level, length })?,
        // One every second.
        Some("impulse") => generated(Signal::Impulse {
            at: 0.0,
            level: 0.9,
        })?,
        Some(path) if path.to_lowercase().ends_with(".wav") => {
            Input::Clip(Arc::new(Clip::from_wav(path)?))
        }
        Some(name) => Input::Device(choose_device("audio input", name, &audio_devices().inputs)?),
    };
    Ok(AudioSettings {
        output,
        input,
        input_channels: options.input_channels,
        buffer_frames: options.buffer_frames,
    })
}

fn midi_settings(options: &Options) -> Result<MidiSettings, AnyError> {
    let ports = midi_ports();
    let find = |what: &str, part: &Option<String>, ports: &[String]| {
        let Some(part) = part else {
            return Ok(None);
        };
        let names: Vec<&str> = ports.iter().map(String::as_str).collect();
        choose(what, part, &names).map(|i| Some(ports[i].clone()))
    };
    Ok(MidiSettings {
        input: find("MIDI input", &options.midi_in, &ports.inputs)?,
        output: find("MIDI output", &options.midi_out, &ports.outputs)?,
        port: if options.midi_din {
            MidiPort::Uart
        } else {
            MidiPort::Usb
        },
        loopback: options.midi_loopback,
    })
}

fn factor(decibels: f64) -> f32 {
    10.0_f64.powf(decibels.min(24.0) / 20.0) as f32
}

fn run(options: &Options) -> Result<bool, AnyError> {
    let project = options.project.as_deref().expect("checked while parsing");
    let project = Project::open(project)?;
    let board = load_board(&project, options.board.as_deref())?;
    let audio = audio_settings(options)?;
    let midi = midi_settings(options)?;
    let curves = match &options.automation {
        Some(path) => {
            let describe = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
            let json = std::fs::read_to_string(path).map_err(|e| describe(&e))?;
            serde_json::from_str(&json).map_err(|e| describe(&e))?
        }
        None => Default::default(),
    };
    let toolchain = Toolchain::find()?;

    let mut live = Live::start(project, toolchain, &board, audio);
    let volume = options.volume.unwrap_or(DEFAULT_VOLUME_DB);
    live.audio.levels.volume.set(factor(volume));
    live.audio.levels.input.set(factor(options.input_gain));
    let panel = live.panel();
    for (name, value) in &options.controls {
        panel.set(panel.find(name)?, *value);
    }
    live.automate(&curves)?;
    live.midi.configure(midi)?;

    let scope = live.audio.take_scope().expect("not taken before");
    let mut console = Console {
        live,
        recording: Recording {
            scope,
            path: options.record.clone(),
            recorder: None,
        },
        next_log: 0,
        next_midi: 0,
        said: String::new(),
        faults: Vec::new(),
        failed: false,
    };
    console.run(options.seconds.map(Duration::from_secs_f64))
}

/// Everything typed, line by line.
fn typed_lines() -> Receiver<String> {
    let (lines, typed) = channel();
    let read = move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { return };
            if lines.send(line).is_err() {
                return;
            }
        }
    };
    // Never joined, as nothing can interrupt it.
    std::thread::spawn(read);
    typed
}

struct Console {
    live: Live,
    recording: Recording,
    next_log: u64,
    next_midi: u64,
    /// The last line about devices.
    said: String,
    faults: Vec<Fault>,
    /// Whether any firmware has misbehaved.
    failed: bool,
}

impl Console {
    fn run(&mut self, limit: Option<Duration>) -> Result<bool, AnyError> {
        let typed = typed_lines();
        let mut typing = true;
        let started = Instant::now();
        loop {
            if limit.is_some_and(|limit| started.elapsed() >= limit) {
                break;
            }
            if typing {
                match typed.recv_timeout(TICK) {
                    Ok(line) if line.trim() == "quit" => break,
                    Ok(line) => self.command(line.trim()),
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) if limit.is_none() => break,
                    Err(RecvTimeoutError::Disconnected) => typing = false,
                }
            } else {
                std::thread::sleep(TICK);
            }
            self.report();
            let rate = self.live.audio.status().rate;
            let firmware_runs = self.live.audio.meters.firmware_rate.get() > 0.0;
            self.recording.update(rate, firmware_runs)?;
        }
        self.report();
        self.recording.finish()?;
        self.print_status();
        let running = self.live.firmware.status().build == BuildState::Current;
        let invalid = self.live.audio.meters.invalid_samples.load(Relaxed);
        Ok(running && !self.failed && invalid == 0)
    }

    /// Prints what is new.
    fn report(&mut self) {
        for line in self.live.io().log_since(self.next_log) {
            self.next_log = line.sequence + 1;
            match line.source {
                LogSource::Firmware => println!("firmware: {}", line.text),
                LogSource::Info => println!("{}", line.text),
                LogSource::Error => println!("error: {}", line.text),
            }
        }
        for event in self.live.midi.history_since(self.next_midi) {
            self.next_midi = event.sequence + 1;
            let direction = if event.from_firmware { "out" } else { "in" };
            let bytes: Vec<String> = event.bytes.iter().map(|b| format!("{b:02x}")).collect();
            println!("midi {direction}: {}", bytes.join(" "));
        }

        let faults = self.live.firmware.status().faults;
        for fault in &faults {
            // Counts go up all the time; once is enough.
            if !self.faults.iter().any(|f| f.kind == fault.kind) {
                println!("warning: {fault}");
                self.failed = true;
            }
        }
        self.faults = faults;

        let audio = self.live.audio.status();
        if audio.buffer_frames == 0 {
            return;
        }
        let milliseconds = 1000.0 * f64::from(audio.buffer_frames) / f64::from(audio.rate);
        let mut now = match (&audio.output, &audio.output_error) {
            (Some(name), _) => format!(
                "Playing on {name} at {} Hz in blocks of {milliseconds:.0} ms",
                audio.rate
            ),
            (None, Some(error)) => format!("No sound: {error}; trying again"),
            (None, None) => format!("Running silently at {} Hz", audio.rate),
        };
        if let Some(name) = &audio.input {
            now += &format!("; listening to {name}");
        }
        if let Some(error) = &audio.input_error {
            now += &format!("; no input: {error}; trying again");
        }
        if now != self.said {
            println!("{now}");
            self.said = now;
        }
    }

    fn command(&mut self, line: &str) {
        let mut words = line.split_whitespace();
        let result = match words.next() {
            None => Ok(()),
            Some("rebuild") => {
                self.live.firmware.rebuild();
                Ok(())
            }
            Some("status") => {
                self.print_status();
                Ok(())
            }
            Some("show") => {
                self.show();
                Ok(())
            }
            Some("volume") => match words.next().map(str::parse) {
                Some(Ok(decibels)) => {
                    self.live.audio.levels.volume.set(factor(decibels));
                    Ok(())
                }
                _ => Err("expected a volume in decibels, e.g. volume -20".to_owned()),
            },
            Some("midi") => self.send_midi(words),
            Some(_) => self.set_control(line),
        };
        if let Err(message) = result {
            println!("{message}");
        }
    }

    fn send_midi<'a>(&self, words: impl Iterator<Item = &'a str>) -> Result<(), String> {
        let bytes: Result<Vec<u8>, _> = words.map(|w| u8::from_str_radix(w, 16)).collect();
        match bytes {
            Ok(bytes) if bytes.first().is_some_and(|b| *b >= 0x80) => {
                self.live.midi.send(&bytes);
                Ok(())
            }
            _ => Err("expected a message in hexadecimal, e.g. midi 90 3c 64".to_owned()),
        }
    }

    fn set_control(&self, line: &str) -> Result<(), String> {
        let (name, value) = assignment(line).ok_or_else(|| {
            format!("{line:?} is not a command; try RV1=0.5, midi, volume, show, status, rebuild or quit")
        })?;
        let panel = self.live.panel();
        let control = panel.find(&name).map_err(|e| e.to_string())?;
        panel.set(control, value);
        Ok(())
    }

    fn show(&self) {
        let panel = self.live.panel();
        for (index, control) in panel.controls().enumerate() {
            let value = panel.value(index);
            let value = match control.kind {
                ControlKind::Button if value >= 0.5 => "pressed".to_owned(),
                ControlKind::Button => "released".to_owned(),
                ControlKind::Encoder => format!("{value:.0}"),
                ControlKind::Range { min, max, unit } => {
                    format!("{value:.3} ({:.2} {unit})", min + value * (max - min))
                }
                _ => format!("{value:.3}"),
            };
            println!("{} = {value}", control.name);
        }
        for (name, amps) in panel.leds() {
            println!("{name}: {:.1} mA", 1000.0 * amps);
        }
        for (name, lights) in panel.lights() {
            println!("{name}: {} of {} lit", lights.lit(), lights.colors().len());
        }
        for (name, lcd) in panel.texts() {
            println!("{name}:\n{}", lcd.lines().join("\n"));
        }
        for (name, display) in panel.displays() {
            let frame = display.frame();
            if frame.lit() == 0 {
                println!("{name}: blank");
            } else {
                println!("{name}:\n{frame}");
            }
        }
    }

    fn print_status(&self) {
        let meters = &self.live.audio.meters;
        let level = |peaks: &[audio_loopback::live::SharedF32; 2]| {
            let peak = peaks[0].take().max(peaks[1].take());
            if peak == 0.0 {
                "silent".to_owned()
            } else {
                format!("{:.1} dB", decibels(peak.into()))
            }
        };
        println!(
            "input {}, output {}, load {:.1} % (peak {:.1} %), dropouts: {} in, {} out",
            level(&meters.input_peaks),
            level(&meters.output_peaks),
            100.0 * meters.load.get(),
            100.0 * meters.load_peak.take(),
            meters.input_dropouts.load(Relaxed),
            meters.output_dropouts.load(Relaxed),
        );
        let clipped = meters.clipped_samples.load(Relaxed);
        if clipped > 0 {
            println!("{clipped} samples clipped");
        }
        let invalid = meters.invalid_samples.load(Relaxed);
        if invalid > 0 {
            println!("{invalid} samples were NaN or infinite and played as silence");
        }
    }
}

/// Saves the output from the moment the firmware starts.
struct Recording {
    scope: Consumer<ScopeFrame>,
    path: Option<PathBuf>,
    recorder: Option<Recorder>,
}

impl Recording {
    fn update(&mut self, rate: u32, firmware_runs: bool) -> Result<(), AnyError> {
        if self.recorder.as_ref().is_some_and(|r| r.rate() != rate) {
            println!("the sample rate has changed");
            return self.finish();
        }
        if let (None, Some(path), true) = (&self.recorder, &self.path, firmware_runs) {
            self.recorder = Some(Recorder::create(path, rate)?);
            self.path = None;
        }
        // Take what is there now, as more keeps coming.
        let count = self.scope.slots();
        let chunk = self.scope.read_chunk(count)?;
        match &mut self.recorder {
            Some(recorder) => {
                let frames = chunk.into_iter();
                recorder.write(frames.map(|[_, _, left, right]| [left, right]))?;
            }
            None => chunk.commit_all(),
        }
        Ok(())
    }

    fn finish(&mut self) -> Result<(), AnyError> {
        if let Some(recorder) = self.recorder.take() {
            let (seconds, path) = (recorder.seconds(), recorder.path().display().to_string());
            recorder.finish()?;
            println!("recorded {seconds:.1} s to {path}");
        }
        Ok(())
    }
}
