//! MIDI through real Windows ports. Needs loopMIDI, a free program that creates
//! virtual ports, with a port called "loopMIDI Port", the name it suggests:
//!
//!     cargo test -p audio-loopback --test virtual_midi -- --ignored

use std::time::{Duration, Instant};

use audio_loopback::live::{AudioSettings, Live, MidiEvent, MidiSettings, Output};
use board_core::{Board, ErcOptions, ProfileRegistry, validate};
use mcu_runtime::{Project, Toolchain};

const PORT: &str = "loopMIDI Port";

/// Answers each note with a controller message that nothing listens to and a
/// long system exclusive message with the ID for private use.
const FIRMWARE: &str = r#"
#include "daisy_seed.h"
using namespace daisy;
DaisySeed hw;
MidiUsbHandler midi;
int main()
{
    hw.Init();
    MidiUsbHandler::Config config;
    midi.Init(config);
    midi.StartReceive();
    while(1)
    {
        midi.Listen();
        while(midi.HasEvents())
        {
            MidiEvent event = midi.PopEvent();
            if(event.type == NoteOn)
            {
                uint8_t answer[] = {0xbf, 119, event.data[0]};
                midi.SendMessage(answer, 3);
                uint8_t sysex[100] = {0xf0, 0x7d};
                for(uint8_t i = 2; i < 99; i++)
                    sysex[i] = i;
                sysex[99] = 0xf7;
                midi.SendMessage(sysex, 100);
            }
        }
        System::Delay(1);
    }
}
"#;

const BOARD: &str = r#"{
  "schema_version": 1,
  "name": "midi",
  "mcu": {"ref": "U1", "profile": "daisy_seed", "pins": {}},
  "components": [],
  "nets": [
    {"name": "GND", "rail_volts": 0, "pins": ["U1.DGND", "U1.AGND"]},
    {"name": "VIN", "rail_volts": 9, "pins": ["U1.VIN"]}
  ]
}"#;

#[test]
#[ignore = "needs loopMIDI"]
fn messages_survive_the_trip_through_windows() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("main.cpp"), FIRMWARE).unwrap();
    let board = Board::from_json(BOARD).unwrap();
    let board = validate(board, &ProfileRegistry::default(), ErcOptions::default()).unwrap();
    let audio = AudioSettings {
        output: Output::Off,
        ..Default::default()
    };
    let project = Project::open(folder.path()).unwrap();
    let live = Live::start(project, Toolchain::find().unwrap(), &board, audio);
    live.midi
        .configure(MidiSettings {
            input: Some(PORT.to_owned()),
            output: Some(PORT.to_owned()),
            ..Default::default()
        })
        .unwrap();
    let started = Instant::now();
    while live.firmware.status().swaps == 0 {
        assert!(started.elapsed() < Duration::from_secs(30));
        std::thread::sleep(Duration::from_millis(10));
    }
    std::thread::sleep(Duration::from_millis(100));

    let mut slowest = Duration::ZERO;
    for note in 0..100 {
        let from = live
            .midi
            .history_since(0)
            .last()
            .map_or(0, |e| e.sequence + 1);
        live.midi.send(&[0x90, note, 1]);
        std::thread::sleep(Duration::from_millis(30));
        // The note, both answers on their way out, and both coming back.
        let history = live.midi.history_since(from);
        let (out, back): (Vec<MidiEvent>, _) =
            history.into_iter().skip(1).partition(|e| e.from_firmware);
        assert_eq!((out.len(), back.len()), (2, 2), "{out:?} {back:?}");
        assert_eq!(out[0].bytes, [0xbf, 119, note]);
        assert_eq!(out[1].bytes.len(), 100);
        for (out, back) in out.iter().zip(&back) {
            assert_eq!(out.bytes, back.bytes);
            slowest = slowest.max(back.time.saturating_sub(out.time));
        }
    }
    println!("slowest round trip {slowest:?}");
}
