//! Tests described in `tests.json`.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use board_core::{Board, ErcOptions, ProfileRegistry, ValidatedBoard, validate};
use mcu_runtime::{FaultKind, McuIo, MidiPort, Project};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sim_devices::{Automation, Curve, Panel, Workbench};

use crate::analysis::{decibels, defects, peak, peak_index, rms, strongest_frequency, tone_level};
use crate::render::{MidiMessage, RenderError, Rendered, Scenario, render};
use crate::signal::Signal;

#[derive(Debug, thiserror::Error)]
pub enum SuiteError {
    #[error("cannot read {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{path}: {source}")]
    Parse {
        path: PathBuf,
        source: serde_json::Error,
    },
    #[error("{path}: {message}")]
    Board { path: PathBuf, message: String },
    #[error("no board given: set \"board\" in daisybench.json or use --board")]
    NoBoard,
    #[error("test \"{test}\": {message}")]
    Test { test: String, message: String },
}

/// The contents of `tests.json`.
#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Suite {
    /// Where the JSON Schema for this file is. For editors only.
    #[serde(rename = "$schema", default)]
    pub schema: Option<String>,
    /// Whether to also run the tests that suit any firmware.
    #[serde(default = "yes")]
    pub baseline: bool,
    #[serde(default)]
    pub tests: Vec<TestCase>,
}

fn yes() -> bool {
    true
}

impl Default for Suite {
    fn default() -> Self {
        Self {
            schema: None,
            baseline: true,
            tests: Vec::new(),
        }
    }
}

/// Something a test puts up with that would otherwise make it fail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Allowance {
    Clipping,
    Denormals,
    /// Heap use in the audio callback.
    Allocation,
    /// Waiting in the audio callback.
    Blocking,
    /// Constructors of variables in SDRAM.
    EarlySdram,
    PinMismatch,
}

#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TestCase {
    pub name: String,
    #[serde(default)]
    pub input: Signal,
    #[serde(default = "one_second")]
    pub seconds: f64,
    /// Positions of controls from the start on.
    #[serde(default)]
    pub controls: BTreeMap<String, f64>,
    /// Controls that move.
    #[serde(default)]
    pub automation: BTreeMap<String, Curve>,
    /// MIDI messages for the firmware.
    #[serde(default)]
    pub midi: Vec<MidiInput>,
    #[serde(default)]
    pub allow: Vec<Allowance>,
    #[serde(default)]
    pub checks: Vec<Check>,
    /// Text that must appear in the firmware's log.
    #[serde(default)]
    pub prints: Vec<String>,
    /// Messages that the firmware must send, in this order.
    #[serde(default)]
    pub sends_midi: Vec<Vec<u8>>,
    /// Text that must be on a character display at the end, by the display's name.
    #[serde(default)]
    pub shows: BTreeMap<String, String>,
}

fn one_second() -> f64 {
    1.0
}

#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MidiInput {
    /// Seconds from the start.
    #[serde(default)]
    pub at: f64,
    pub bytes: Vec<u8>,
    /// Use the serial MIDI input instead of USB.
    #[serde(default)]
    pub uart: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    #[default]
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Measure {
    /// Highest level in decibels.
    PeakDb,
    /// Average level in decibels.
    RmsDb,
    /// Level of the sine at frequency `hz`, in decibels.
    ToneDb,
    /// Frequency of the loudest partial.
    Frequency,
    /// When the highest level is reached, in seconds.
    PeakTime,
    /// Average current through the LED `name`, in milliamperes.
    LedMa,
    /// Lit pixels on the display, or lit LEDs on the strip or button grid, `name` at
    /// the end.
    LitPixels,
}

/// A number that has to lie within limits.
#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Check {
    pub measure: Measure,
    /// Part of the run to look at, in seconds.
    #[serde(default)]
    pub from: f64,
    #[serde(default)]
    pub to: Option<f64>,
    #[serde(default)]
    pub channel: Channel,
    #[serde(default)]
    pub hz: Option<f64>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
}

impl Check {
    fn is_about_sound(&self) -> bool {
        !matches!(self.measure, Measure::LedMa | Measure::LitPixels)
    }

    fn problem(&self) -> Option<&'static str> {
        if self.min.is_none() && self.max.is_none() {
            Some("a check needs \"min\" or \"max\"")
        } else if !self.is_about_sound() && self.name.is_none() {
            Some("this measure needs the \"name\" of a part")
        } else if self.measure == Measure::ToneDb && self.hz.is_none() {
            Some("tone_db needs \"hz\"")
        } else {
            None
        }
    }

    fn measure(&self, run: &Rendered) -> Result<f64, String> {
        let window = |rate: f64, length: usize| {
            let index = |time: f64| ((time * rate).round().max(0.0) as usize).min(length);
            let start = index(self.from);
            start..self.to.map_or(length, index).max(start)
        };
        let rate = f64::from(run.format.sample_rate);
        let channel = run.channel(self.channel as usize);
        let range = window(rate, channel.len());
        let start = range.start;
        let samples = &channel[range];
        let name = self.name.as_deref().unwrap_or_default();
        Ok(match self.measure {
            Measure::PeakDb => decibels(peak(samples)),
            Measure::RmsDb => decibels(rms(samples)),
            Measure::ToneDb => decibels(tone_level(samples, self.hz.unwrap_or_default(), rate)),
            Measure::Frequency => strongest_frequency(samples, rate),
            Measure::PeakTime => match peak_index(samples) {
                Some(index) => (start + index) as f64 / rate,
                None => return Err("the part of the run to look at is empty".to_owned()),
            },
            Measure::LedMa => {
                let led = run.leds.iter().find(|(led, _)| led == name);
                let (_, trace) = led.ok_or_else(|| format!("there is no LED called {name}"))?;
                let samples = &trace[window(1000.0, trace.len())];
                let sum: f64 = samples.iter().map(|&a| f64::from(a)).sum();
                1000.0 * sum / samples.len().max(1) as f64
            }
            Measure::LitPixels => {
                let display = run.displays.iter().find(|(display, _)| display == name);
                let strip = run.lights.iter().find(|(strip, _)| strip == name);
                let lit = match (display, strip) {
                    (Some((_, frame)), _) => frame.lit(),
                    (_, Some((_, colors))) => colors.iter().filter(|&&c| c != [0; 3]).count(),
                    _ => return Err(format!("there is no display called {name}")),
                };
                lit as f64
            }
        })
    }

    /// Describes what is wrong, if anything is.
    fn failure(&self, run: &Rendered) -> Option<String> {
        let label = serde_json::to_value(self.measure).unwrap_or_default();
        let label = label.as_str().unwrap_or_default();
        let value = match self.measure(run) {
            Ok(value) => value,
            Err(message) => return Some(format!("{label}: {message}")),
        };
        let inside =
            self.min.is_none_or(|min| value >= min) && self.max.is_none_or(|max| value <= max);
        if inside {
            return None;
        }
        let limits = match (self.min, self.max) {
            (Some(min), Some(max)) => format!("between {min} and {max}"),
            (Some(min), None) => format!("at least {min}"),
            (None, Some(max)) => format!("at most {max}"),
            (None, None) => String::new(),
        };
        let mut text = format!("{label} is {value:.4}, but should be {limits}");
        if self.from > 0.0 || self.to.is_some() {
            let _ = write!(text, " (from {} s", self.from);
            if let Some(to) = self.to {
                let _ = write!(text, " to {to} s");
            }
            text.push(')');
        }
        Some(text)
    }
}

/// What to say about firmware that never calls `StartAudio`.
pub const NO_AUDIO: &str = "the firmware did not start its audio";

/// How a test went.
#[derive(Debug)]
pub struct Outcome {
    pub name: String,
    /// Empty if the test passed.
    pub failures: Vec<String>,
    /// Present unless the firmware could not be run at all.
    pub run: Option<Rendered>,
}

impl Outcome {
    pub fn passed(&self) -> bool {
        self.failures.is_empty()
    }
}

/// Loads and validates the board a project belongs to, or another one.
pub fn load_board(project: &Project, other: Option<&Path>) -> Result<ValidatedBoard, SuiteError> {
    let path = match other {
        Some(path) => path.to_owned(),
        None => project.board().ok_or(SuiteError::NoBoard)?,
    };
    let error = |message: String| SuiteError::Board {
        path: path.clone(),
        message,
    };
    let board = Board::load(&path).map_err(|e| error(e.to_string()))?;
    let registry = ProfileRegistry::default();
    validate(board, &registry, ErcOptions::default()).map_err(|e| error(e.to_string()))
}

impl Suite {
    pub const FILE: &str = "tests.json";

    /// JSON Schema for `tests.json`, committed as `schemas/tests.schema.json`.
    pub fn json_schema() -> String {
        let schema = schemars::schema_for!(Self);
        serde_json::to_string_pretty(&schema).expect("schema serialises to JSON") + "\n"
    }

    /// Reads `tests.json` in a project's folder. Without one, only the baseline
    /// tests are run.
    pub fn load(project: &Project) -> Result<Self, SuiteError> {
        let path = project.directory().join(Self::FILE);
        if !path.exists() {
            return Ok(Self::default());
        }
        let json = std::fs::read_to_string(&path).map_err(|source| SuiteError::Read {
            path: path.clone(),
            source,
        })?;
        serde_json::from_str(json.trim_start_matches('\u{feff}'))
            .map_err(|source| SuiteError::Parse { path, source })
    }

    /// The baseline tests for a board followed by the described ones.
    pub fn all_tests(&self, board: &ValidatedBoard) -> Vec<TestCase> {
        let mut tests = Vec::new();
        if self.baseline {
            let bench = Workbench::new(board, McuIo::new(board.board().profile().logic_volts()));
            tests.extend(baseline(bench.panel()));
        }
        tests.extend(self.tests.iter().cloned());
        tests
    }
}

/// Tests that any well-behaved firmware passes: typical signals, with all knobs
/// centred, down and up, plus a button press or encoder turn along the way.
fn baseline(panel: &Panel) -> Vec<TestCase> {
    use sim_devices::ControlKind::{Button, Encoder, Knob, Range, Toggle};

    let positions = |value: f64| -> BTreeMap<String, f64> {
        let knobs = panel
            .controls()
            .filter(|c| matches!(c.kind, Knob | Range { .. }));
        knobs.map(|c| (c.name.clone(), value)).collect()
    };
    let sweep = Signal::Sweep {
        from_hz: 20.0,
        to_hz: 20_000.0,
        level: 0.25,
        length: 1.5,
    };
    let case = |name: &str, input: Signal, knobs: Option<f64>| TestCase {
        name: format!("baseline: {name}"),
        input,
        seconds: 2.0,
        controls: knobs.map(positions).unwrap_or_default(),
        ..TestCase::new("")
    };
    let impulse = Signal::Impulse {
        at: 0.0,
        level: 0.9,
    };
    let noise = Signal::Noise {
        level: 0.25,
        length: Some(1.0),
    };
    let mut tests = vec![
        case("silence", Signal::Silence, None),
        case("impulse", impulse, None),
        case("sweep", sweep.clone(), None),
        case("sweep with all knobs down", sweep.clone(), Some(0.0)),
        case("sweep with all knobs up", sweep, Some(1.0)),
    ];

    let mut busy = case("noise while everything moves", noise, None);
    for (index, control) in panel.controls().enumerate() {
        let index = index as f64;
        let curve = match control.kind {
            Knob | Range { .. } => Curve::Lfo {
                waveform: Default::default(),
                hz: 0.7 + 0.31 * index,
                from: 0.0,
                to: 1.0,
                phase: 0.0,
            },
            Button => Curve::Steps {
                values: vec![0.0, 1.0],
                every: 0.11 + 0.02 * index,
                repeat: true,
            },
            Toggle { .. } => Curve::Steps {
                values: vec![0.0, 0.5, 1.0],
                every: 0.23 + 0.02 * index,
                repeat: true,
            },
            Encoder => Curve::Ramp {
                from: 0.0,
                to: 20.0,
                start: 0.0,
                duration: 2.0,
            },
        };
        busy.automation.insert(control.name.clone(), curve);
    }
    tests.push(busy);
    tests
}

impl TestCase {
    /// A second of silence with everything at rest.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            input: Signal::default(),
            seconds: one_second(),
            controls: BTreeMap::new(),
            automation: BTreeMap::new(),
            midi: Vec::new(),
            allow: Vec::new(),
            checks: Vec::new(),
            prints: Vec::new(),
            sends_midi: Vec::new(),
            shows: BTreeMap::new(),
        }
    }

    /// Runs the test. An error means that the test itself is wrong.
    pub fn run(
        &self,
        dll: &Path,
        board: &ValidatedBoard,
        folder: &Path,
    ) -> Result<Outcome, SuiteError> {
        let mistake = |message: String| SuiteError::Test {
            test: self.name.clone(),
            message,
        };
        if let Some(problem) = self.checks.iter().find_map(Check::problem) {
            return Err(mistake(problem.to_owned()));
        }
        if !(self.seconds > 0.0 && self.seconds <= 3600.0) {
            return Err(mistake(
                "\"seconds\" must be above 0 and at most 3600".to_owned(),
            ));
        }
        let bench = Workbench::new(board, McuIo::new(board.board().profile().logic_volts()));
        let panel = bench.panel();
        let controls: Vec<_> = self
            .controls
            .iter()
            .map(|(name, &value)| Ok((panel.find(name)?, value)))
            .collect::<Result<_, sim_devices::UnknownControl>>()
            .map_err(|e| mistake(e.to_string()))?;
        let automation =
            Automation::new(&self.automation, panel).map_err(|e| mistake(e.to_string()))?;
        let mut midi: Vec<_> = self
            .midi
            .iter()
            .map(|m| MidiMessage {
                at: m.at,
                port: if m.uart {
                    MidiPort::Uart
                } else {
                    MidiPort::Usb
                },
                bytes: m.bytes.clone(),
            })
            .collect();
        midi.sort_by(|a, b| a.at.total_cmp(&b.at));

        let scenario = Scenario {
            board,
            input: &self.input,
            folder,
            seconds: self.seconds,
            controls: &controls,
            automation: &automation,
            midi: &midi,
        };
        let (failures, run) = match render(dll, &scenario) {
            Ok(run) => (self.failures(&run), Some(run)),
            Err(RenderError::Signal(e)) => return Err(mistake(e.to_string())),
            Err(e) => (vec![e.to_string()], None),
        };
        Ok(Outcome {
            name: self.name.clone(),
            failures,
            run,
        })
    }

    fn failures(&self, run: &Rendered) -> Vec<String> {
        let allowed = |allowance| self.allow.contains(&allowance);
        let mut failures = Vec::new();

        if !run.plays_audio && self.checks.iter().any(Check::is_about_sound) {
            failures.push(NO_AUDIO.to_owned());
        }
        let found = defects(run.output.as_flattened());
        let kinds = [
            (found.nans, "NaN", false),
            (found.infinities, "infinite", false),
            (found.denormals, "denormal", allowed(Allowance::Denormals)),
            (found.clipped, "clipped", allowed(Allowance::Clipping)),
        ];
        let when = found.first.unwrap_or(0) as f64 / 2.0 / f64::from(run.format.sample_rate);
        for (count, kind, allowed) in kinds {
            if count > 0 && !allowed {
                let first = if found.first.is_some() {
                    format!("; trouble starts at {when:.4} s")
                } else {
                    String::new()
                };
                failures.push(format!("{count} {kind} output samples{first}"));
            }
        }
        for fault in &run.faults {
            let allowed = match fault.kind {
                FaultKind::Allocation => allowed(Allowance::Allocation),
                FaultKind::Blocking => allowed(Allowance::Blocking),
                FaultKind::Crash | FaultKind::CardMemory => false,
                FaultKind::EarlySdram => allowed(Allowance::EarlySdram),
            };
            if !allowed {
                failures.push(fault.to_string());
            }
        }
        if !allowed(Allowance::PinMismatch) {
            failures.extend(run.pin_mismatches.iter().map(ToString::to_string));
        }
        failures.extend(self.checks.iter().filter_map(|check| check.failure(run)));
        for text in &self.prints {
            if !run.printed.iter().any(|line| line.contains(text)) {
                failures.push(format!("never printed {text:?}"));
            }
        }
        let mut sent = run.midi.iter();
        for (name, expected) in &self.shows {
            match run.texts.iter().find(|(display, _)| display == name) {
                None => failures.push(format!("there is no character display called {name}")),
                Some((_, lines)) if !lines.iter().any(|line| line.contains(expected)) => {
                    failures.push(format!("{name} does not show {expected:?}, but {lines:?}"));
                }
                Some(_) => {}
            }
        }
        for expected in &self.sends_midi {
            if !sent.any(|message| message.bytes == *expected) {
                failures.push(format!(
                    "never sent MIDI {expected:?}, or not in this order"
                ));
            }
        }
        failures
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_test_needs_only_a_name() {
        let suite: Suite = serde_json::from_str(r#"{"tests": [{"name": "x"}]}"#).unwrap();
        assert!(suite.baseline);
        assert_eq!(suite.tests[0].input, Signal::Silence);
        assert_eq!(suite.tests[0].seconds, 1.0);
    }

    #[test]
    fn misspelt_fields_are_rejected() {
        for json in [
            r#"{"test": []}"#,
            r#"{"tests": [{"name": "x", "second": 1}]}"#,
            r#"{"tests": [{"name": "x", "checks": [{"measure": "loudness"}]}]}"#,
        ] {
            assert!(serde_json::from_str::<Suite>(json).is_err(), "{json}");
        }
    }

    #[test]
    fn incomplete_checks_are_explained() {
        let check = |json| serde_json::from_str::<Check>(json).unwrap().problem();
        assert!(check(r#"{"measure": "peak_db"}"#).is_some());
        assert!(check(r#"{"measure": "tone_db", "max": 0}"#).is_some());
        assert!(check(r#"{"measure": "led_ma", "min": 1}"#).is_some());
        assert_eq!(check(r#"{"measure": "peak_db", "max": 0}"#), None);
    }
}
