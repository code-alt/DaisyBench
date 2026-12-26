//! Sound through real Windows audio devices. Needs VB-CABLE, a free virtual
//! device whose input can be recorded from its output, and plays nothing audible:
//!
//!     cargo test -p audio-loopback --test virtual_cable -- --ignored
//!
//! The cable itself now and then inserts about 10 ms of silence. What Windows
//! sends to it can be recorded as well and must be perfect.

use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use audio_loopback::Signal;
use audio_loopback::analysis::{peak, strongest_frequency};
use audio_loopback::live::{
    Audio, AudioSettings, Clip, Devices, Input, Output, ScopeFrame, audio_devices,
};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use mcu_runtime::{McuIo, Project, Session, Toolchain};

const HALVE: &str = r#"
#include "daisy_seed.h"
using namespace daisy;
DaisySeed hw;
void Callback(AudioHandle::InterleavingInputBuffer in,
              AudioHandle::InterleavingOutputBuffer out, size_t size)
{
    for(size_t i = 0; i < size; i++)
        out[i] = in[i] * 0.5f;
}
int main()
{
    hw.Init();
    hw.StartAudio(Callback);
    while(1) System::Delay(1);
}
"#;

fn cable(devices: &Devices) -> (Input, Output) {
    let find = |list: &[audio_loopback::live::DeviceInfo], name: &str| {
        let device = list.iter().find(|d| d.name.starts_with(name));
        let device = device.unwrap_or_else(|| panic!("no {name} in {list:#?}"));
        device.id.clone()
    };
    (
        Input::Device(find(&devices.inputs, "CABLE Output")),
        Output::Device(find(&devices.outputs, "CABLE Input")),
    )
}

/// Collects what one side of a scope shows for a while.
fn listen(scope: &mut rtrb::Consumer<ScopeFrame>, channel: usize, seconds: f64) -> Vec<f32> {
    while scope.pop().is_ok() {}
    let started = Instant::now();
    let mut signal = Vec::new();
    while started.elapsed().as_secs_f64() < seconds {
        while let Ok(frame) = scope.pop() {
            signal.push(frame[channel]);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    signal
}

/// Records what Windows plays on a device.
fn record_mixer(device: &Output) -> (cpal::Stream, Arc<Mutex<Vec<f32>>>) {
    let Output::Device(id) = device else {
        unreachable!()
    };
    let id = id.parse().unwrap();
    let device = cpal::default_host().device_by_id(&id).unwrap();
    let config = device.default_output_config().unwrap().config();
    assert_eq!(config.sample_rate, 48_000, "set the cable to 48 kHz");
    let channels = usize::from(config.channels);
    let recording = Arc::new(Mutex::new(Vec::new()));
    let shared = recording.clone();
    let callback = move |data: &[f32], _: &cpal::InputCallbackInfo| {
        let left = data.chunks_exact(channels).map(|f| f[0]);
        shared.lock().unwrap().extend(left);
    };
    let on_error = |e| panic!("{e}");
    let stream = device
        .build_input_stream(config, callback, on_error, None)
        .unwrap();
    stream.play().unwrap();
    (stream, recording)
}

/// One engine plays a tone into the cable, and another records it.
#[test]
#[ignore = "needs VB-CABLE"]
fn a_tone_survives_the_trip_through_windows() {
    let (cable_output, cable_input) = cable(&audio_devices());
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("main.cpp"), HALVE).unwrap();
    let project = Project::open(folder.path()).unwrap();
    let toolchain = Toolchain::find().unwrap();
    let (mut session, engine) = Session::new(McuIo::new(3.3), toolchain, project);

    let sine = Signal::Sine {
        hz: 1000.0,
        level: 0.5,
        length: None,
    };
    let clip = Arc::new(Clip::from_signal(&sine, 1.0).unwrap());
    let sender = Audio::spawn(
        engine,
        AudioSettings {
            output: cable_input.clone(),
            input: Input::Clip(clip),
            ..Default::default()
        },
    );
    session.rebuild().unwrap();
    let mut receiver = Audio::spawn(
        mcu_runtime::engine().1,
        AudioSettings {
            output: Output::Off,
            input: cable_output,
            ..Default::default()
        },
    );
    std::thread::sleep(Duration::from_secs(2));
    for audio in [&sender, &receiver] {
        let status = audio.status();
        println!("{status:?}");
        assert_eq!((status.output_error, status.input_error), (None, None));
        audio.meters.load_peak.take();
        audio.meters.input_dropouts.store(0, Relaxed);
        audio.meters.output_dropouts.store(0, Relaxed);
    }

    let (stream, mixer) = record_mixer(&cable_input);
    let mut scope = receiver.take_scope().unwrap();
    let heard = listen(&mut scope, 0, 10.0);
    // Swapping the firmware must not disturb the stream.
    session.rebuild().unwrap();
    std::thread::sleep(Duration::from_secs(2));
    drop(stream);

    let (sent, received) = (&sender.meters, &receiver.meters);
    println!(
        "load {:.1} % (peak {:.1} %), input latency {:.1} ms, dropouts {} and {}",
        100.0 * sent.load.get(),
        100.0 * sent.load_peak.take(),
        1000.0 * received.input_latency.get(),
        sent.output_dropouts.load(Relaxed),
        received.input_dropouts.load(Relaxed),
    );
    assert_eq!(sent.output_dropouts.load(Relaxed), 0);
    // A few are needed to find out how unreliable the cable's timing is.
    assert!(received.input_dropouts.load(Relaxed) <= 3);

    // Over single cycles, so that nothing is averaged away. Not even the change
    // of firmware shows.
    let mixer = mixer.lock().unwrap();
    assert!(mixer.len() > 11 * 48_000);
    for (i, cycle) in mixer.as_chunks::<48>().0.iter().enumerate() {
        let level = peak(cycle);
        assert!((0.248..0.252).contains(&level), "{level} after {i} ms");
    }

    let hz = strongest_frequency(&heard[heard.len() - 65_536..], 48_000.0);
    assert!((hz - 1000.0).abs() < 1.0, "{hz} Hz");
    let cycles: Vec<f64> = heard.as_chunks::<48>().0.iter().map(|c| peak(c)).collect();
    let good = cycles.iter().filter(|l| (0.248..0.252).contains(*l));
    let share = good.count() as f64 / cycles.len() as f64;
    println!("{:.2} % of the cable's output is right", 100.0 * share);
    assert!(share > 0.99);
}
