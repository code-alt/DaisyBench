//! Firmware, board, sound and MIDI in real time, on the silent output.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

use audio_loopback::analysis::{strongest_frequency, tone_level};
use audio_loopback::live::{
    AudioSettings, Clip, Input, Live, MidiSettings, Output, Probe, ScopeFrame,
};
use audio_loopback::{Signal, load_board};
use board_core::{Board, ErcOptions, ProfileRegistry, ValidatedBoard, validate};
use mcu_runtime::{BuildState, Project, Toolchain};

/// Turns down the input by RV1, answers notes and blinks an LED at RATE.
const FIRMWARE: &str = r#"
#include "daisy_seed.h"
using namespace daisy;
DaisySeed hw;
MidiUsbHandler midi;
void Callback(AudioHandle::InterleavingInputBuffer in,
              AudioHandle::InterleavingOutputBuffer out, size_t size)
{
    const float level = hw.adc.GetFloat(0);
    for(size_t i = 0; i < size; i++)
        out[i] = in[i] * level * GAIN;
}
int main()
{
    hw.Init();
    hw.SetAudioSampleRate(SaiHandle::Config::SampleRate::RATE);
    AdcChannelConfig adc;
    adc.InitSingle(seed::A0);
    hw.adc.Init(&adc, 1);
    hw.adc.Start();
    MidiUsbHandler::Config config;
    midi.Init(config);
    midi.StartReceive();
    hw.StartAudio(Callback);
    while(1)
    {
        midi.Listen();
        while(midi.HasEvents())
        {
            MidiEvent event = midi.PopEvent();
            if(event.type == NoteOn)
            {
                uint8_t answer[] = {0x91, event.data[0], event.data[1]};
                midi.SendMessage(answer, 3);
            }
        }
        System::Delay(1);
    }
}
"#;

const BOARD: &str = r#"{
  "schema_version": 1,
  "name": "live",
  "mcu": {"ref": "U1", "profile": "daisy_seed", "pins": {"PIN": {"mode": "adc"}}},
  "components": [{"ref": "RV1", "type": "potentiometer"}],
  "nets": [
    {"name": "GND", "rail_volts": 0, "pins": ["U1.DGND", "U1.AGND", "RV1.a"]},
    {"name": "VIN", "rail_volts": 9, "pins": ["U1.VIN"]},
    {"name": "3V3A", "pins": ["U1.3V3A", "RV1.b"]},
    {"name": "LEVEL", "pins": ["RV1.wiper", "U1.PIN"]}
  ]
}"#;

fn source(gain: &str, rate: &str) -> String {
    FIRMWARE.replace("GAIN", gain).replace("RATE", rate)
}

fn board(pin: &str) -> ValidatedBoard {
    let board = Board::from_json(&BOARD.replace("PIN", pin)).unwrap();
    validate(board, &ProfileRegistry::default(), ErcOptions::default()).unwrap()
}

fn sine(hz: f64) -> Input {
    let signal = Signal::Sine {
        hz,
        level: 0.5,
        length: None,
    };
    Input::Clip(Arc::new(Clip::from_signal(&signal, 1.0).unwrap()))
}

fn wait_for(what: &str, mut condition: impl FnMut() -> bool) {
    let started = Instant::now();
    while !condition() {
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "waiting for {what}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

struct Rig {
    live: Live,
    scope: rtrb::Consumer<ScopeFrame>,
    folder: tempfile::TempDir,
}

impl Rig {
    fn start(source: &str, input: Input) -> Self {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("main.cpp"), source).unwrap();
        let settings = AudioSettings {
            output: Output::Off,
            input,
            ..Default::default()
        };
        let project = Project::open(folder.path()).unwrap();
        let mut live = Live::start(project, Toolchain::find().unwrap(), &board("A0"), settings);
        let scope = live.audio.take_scope().unwrap();
        assert!(live.audio.take_scope().is_none());
        let rig = Self {
            live,
            scope,
            folder,
        };
        rig.wait_for_swap(1);
        rig
    }

    fn wait_for_swap(&self, count: u32) {
        wait_for("the firmware", || {
            let status = self.live.firmware.status();
            assert_ne!(status.build, BuildState::Failed, "{:?}", status.error);
            status.swaps >= count
        });
        std::thread::sleep(Duration::from_millis(100));
    }

    /// The left output from now on.
    fn listen(&mut self, frames: usize) -> Vec<f32> {
        while self.scope.pop().is_ok() {}
        wait_for("sound", || self.scope.slots() >= frames);
        (0..frames).map(|_| self.scope.pop().unwrap()[2]).collect()
    }

    fn status_rate(&self) -> f64 {
        self.live.audio.status().rate.into()
    }
}

#[test]
fn knobs_boards_and_new_code_take_effect_while_playing() {
    let mut rig = Rig::start(&source("1.f", "SAI_48KHZ"), sine(1000.0));
    let panel = rig.live.panel();
    let knob = panel.find("RV1").unwrap();
    for position in [0.5, 1.0, 0.25] {
        panel.set(knob, position);
        std::thread::sleep(Duration::from_millis(50));
        let level = tone_level(&rig.listen(9600), 1000.0, 48_000.0);
        assert!(
            (level - 0.5 * position).abs() < 0.005,
            "{position}: {level}"
        );
    }

    // Saving a file is enough to replace the code.
    let main = rig.folder.path().join("main.cpp");
    std::fs::write(&main, source("2.f", "SAI_48KHZ")).unwrap();
    rig.wait_for_swap(2);
    let level = tone_level(&rig.listen(9600), 1000.0, 48_000.0);
    assert!((level - 0.25).abs() < 0.005, "{level}");

    // Rewire the knob to a pin that the firmware does not read. It ignores the
    // knob from then on, as the pin it does read is not connected to anything.
    let panel = rig.live.set_board(&board("A1"));
    assert_eq!(panel.value(panel.find("RV1").unwrap()), 0.25);
    std::thread::sleep(Duration::from_millis(50));
    let level = tone_level(&rig.listen(9600), 1000.0, 48_000.0);
    assert!(level < 0.001, "{level}");
    let panel = rig.live.set_board(&board("A0"));
    panel.set(panel.find("RV1").unwrap(), 0.5);
    std::thread::sleep(Duration::from_millis(50));
    let level = tone_level(&rig.listen(9600), 1000.0, 48_000.0);
    assert!((level - 0.5).abs() < 0.005, "{level}");

    // Pin A0 is on the net of the wiper, and nothing is connected to PA2.
    let net = 3;
    rig.live
        .set_probes([Some(Probe::Net(net)), None, Some(Probe::Gpio(2)), None]);
    std::thread::sleep(Duration::from_millis(300));
    let samples = rig.live.probe_samples(0.1);
    let time = samples.last().unwrap().seconds - samples[0].seconds;
    assert!((0.08..=0.1).contains(&time), "{time}");
    assert!(samples.len() > 30, "{}", samples.len());
    for sample in &samples {
        assert!((sample.volts[0] - 1.65).abs() < 0.01, "{sample:?}");
        assert!(sample.volts[1..].iter().all(|v| v.is_nan()), "{sample:?}");
    }

    let curves = serde_json::from_str(r#"{"RV1": {"hold": 0.1}}"#).unwrap();
    rig.live.automate(&curves).unwrap();
    std::thread::sleep(Duration::from_millis(50));
    let level = tone_level(&rig.listen(9600), 1000.0, 48_000.0);
    assert!((level - 0.1).abs() < 0.005, "{level}");

    let meters = &rig.live.audio.meters;
    assert_eq!(meters.invalid_samples.load(Relaxed), 0);
    assert_eq!(meters.clipped_samples.load(Relaxed), 0);
    assert_eq!(rig.live.firmware.status().faults, []);
}

#[test]
fn the_output_follows_the_firmware_to_another_sample_rate() {
    let mut rig = Rig::start(&source("1.f", "SAI_48KHZ"), sine(1000.0));
    assert_eq!(rig.status_rate(), 48_000.0);
    let main = rig.folder.path().join("main.cpp");
    std::fs::write(&main, source("1.f", "SAI_96KHZ")).unwrap();
    rig.wait_for_swap(2);
    wait_for("the new rate", || rig.status_rate() == 96_000.0);
    std::thread::sleep(Duration::from_millis(200));
    let output = rig.listen(48_000);
    assert!((strongest_frequency(&output, 96_000.0) - 1000.0).abs() < 1.0);
    // Real time: half a second of sound takes half a second.
    let before = (Instant::now(), rig.live.audio.meters.frames.load(Relaxed));
    std::thread::sleep(Duration::from_millis(500));
    let frames = rig.live.audio.meters.frames.load(Relaxed) - before.1;
    let speed = frames as f64 / before.0.elapsed().as_secs_f64() / 96_000.0;
    assert!((speed - 1.0).abs() < 0.05, "{speed}");
}

#[test]
fn midi_goes_in_and_comes_out() {
    let rig = Rig::start(&source("1.f", "SAI_48KHZ"), Input::Silence);
    let midi = &rig.live.midi;
    // A busy PC holds up an answer now and then, so the fastest of a few counts.
    let delays = (1..=10).map(|count: u8| {
        let note = 60 + count;
        midi.send(&[0x90, note, 100]);
        let messages = 2 * usize::from(count);
        wait_for("an answer", || midi.history_since(0).len() == messages);
        let history = midi.history_since(0);
        let (sent, answer) = (&history[messages - 2], &history[messages - 1]);
        assert!(!sent.from_firmware && answer.from_firmware);
        assert_eq!(answer.bytes, [0x91, note, 100]);
        answer.time - sent.time
    });
    let delay = delays.min().unwrap();
    assert!(delay < Duration::from_millis(50), "{delay:?}");

    // With loopback, the firmware answers its own answers.
    midi.configure(MidiSettings {
        loopback: true,
        ..Default::default()
    })
    .unwrap();
    let before = midi.history_since(0).len();
    midi.send(&[0x90, 60, 100]);
    wait_for("an echo", || midi.history_since(0).len() > before + 10);
}

#[test]
fn a_missing_device_is_reported_and_replaced_by_silence() {
    let rig = Rig::start(&source("1.f", "SAI_48KHZ"), Input::Silence);
    rig.live.audio.configure(AudioSettings {
        output: Output::Device("wasapi:no such device".to_owned()),
        input: Input::Device("nonsense".to_owned()),
        ..Default::default()
    });
    wait_for("errors", || {
        let status = rig.live.audio.status();
        status.output_error.is_some() && status.input_error.is_some()
    });
    let status = rig.live.audio.status();
    assert_eq!((status.output, status.input), (None, None));
    // The firmware goes on.
    let frames = &rig.live.audio.meters.frames;
    let before = frames.load(Relaxed);
    wait_for("progress", || frames.load(Relaxed) > before + 4800);
    rig.live.audio.configure(AudioSettings {
        output: Output::Off,
        ..Default::default()
    });
    wait_for("recovery", || {
        let status = rig.live.audio.status();
        status.output_error.is_none() && status.input_error.is_none()
    });
}

#[test]
fn the_demo_runs_live() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../firmware/expression_delay");
    let project = Project::open(path).unwrap();
    let board = load_board(&project, None).unwrap();
    let settings = AudioSettings {
        output: Output::Off,
        input: sine(440.0),
        ..Default::default()
    };
    let live = Live::start(project, Toolchain::find().unwrap(), &board, settings);
    wait_for("the display", || {
        let panel = live.panel();
        let lit = panel.displays().next().unwrap().1.frame().lit();
        lit > 100
    });
    let output = &live.audio.meters.output_peaks[0];
    wait_for("sound", || output.take() > 0.1);
    assert_eq!(live.firmware.status().faults, []);
}
