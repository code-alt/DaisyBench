//! The part of the workbench that runs on the audio thread.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::time::Instant;

use cpal::{FromSample, Sample};
use mcu_runtime::AudioEngine;
use rtrb::{Consumer, Producer, RingBuffer};

use super::feed::Feed;
use crate::Frame;

/// Frames handled at a time.
const CHUNK: usize = 256;
/// Changes of the volume take about this long, to avoid clicks.
const SMOOTHING_SECONDS: f32 = 0.01;
/// Room for this many frames on the way to the scope.
const SCOPE_FRAMES: usize = 1 << 17;

/// A number shared between threads.
#[derive(Debug, Default)]
pub struct SharedF32(AtomicU32);

impl SharedF32 {
    pub fn new(value: f32) -> Self {
        Self(AtomicU32::new(value.to_bits()))
    }

    pub fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Relaxed))
    }

    pub fn set(&self, value: f32) {
        self.0.store(value.to_bits(), Relaxed);
    }

    /// Keeps the larger of the old and the new value.
    fn raise(&self, value: f32) {
        // Without a loop that could spin; losing a race with `take` is harmless.
        if value > self.get() {
            self.set(value);
        }
    }

    /// Returns the value and starts again from zero.
    pub fn take(&self) -> f32 {
        f32::from_bits(self.0.swap(0, Relaxed))
    }
}

/// Settings for the audio thread, as factors.
#[derive(Debug)]
pub struct Levels {
    pub input: SharedF32,
    pub volume: SharedF32,
}

/// Measurements by the audio thread.
#[derive(Debug, Default)]
pub struct Meters {
    /// Highest level of each input and output channel since it was last taken.
    pub input_peaks: [SharedF32; 2],
    pub output_peaks: [SharedF32; 2],
    /// Share of the available time that processing takes, averaged.
    pub load: SharedF32,
    /// The highest load since it was last taken.
    pub load_peak: SharedF32,
    /// Sample rate of the output.
    pub rate: SharedF32,
    /// Sample rate the firmware asks for, or 0 without firmware.
    pub firmware_rate: SharedF32,
    /// Delay from the input device to the firmware, in seconds.
    pub input_latency: SharedF32,
    pub frames: AtomicU64,
    /// Interruptions of the input and the output.
    pub input_dropouts: AtomicU64,
    pub output_dropouts: AtomicU64,
    /// NaN and infinite samples from the firmware, which are played as silence.
    pub invalid_samples: AtomicU64,
    /// Samples beyond full scale, which are cut off as in a converter.
    pub clipped_samples: AtomicU64,
}

/// A frame for the scope: left and right input, then left and right output.
pub type ScopeFrame = [f32; 4];

/// Produces the output, wherever it goes. Never locks, allocates or waits.
pub struct Player {
    engine: AudioEngine,
    feed: Feed,
    feeds: Consumer<Feed>,
    retired: Producer<Feed>,
    scope: Producer<ScopeFrame>,
    levels: Arc<Levels>,
    meters: Arc<Meters>,
    input_gain: f32,
    volume: f32,
    input: [Frame; CHUNK],
    output: [Frame; CHUNK],
}

/// The controlling end.
pub struct PlayerControl {
    feeds: Producer<Feed>,
    retired: Consumer<Feed>,
    pub levels: Arc<Levels>,
    pub meters: Arc<Meters>,
}

/// Also returns what the scope reads from. Frames that find no room are left
/// out, so it need not be read.
pub fn player(engine: AudioEngine) -> (PlayerControl, Player, Consumer<ScopeFrame>) {
    let (feeds, incoming) = RingBuffer::new(4);
    let (retired_in, retired) = RingBuffer::new(4);
    let (scope_in, scope) = RingBuffer::new(SCOPE_FRAMES);
    let levels = Arc::new(Levels {
        input: SharedF32::new(1.0),
        volume: SharedF32::new(1.0),
    });
    let meters = Arc::new(Meters::default());
    let player = Player {
        engine,
        feed: Feed::Silence,
        feeds: incoming,
        retired: retired_in,
        scope: scope_in,
        levels: levels.clone(),
        meters: meters.clone(),
        input_gain: 1.0,
        volume: 0.0,
        input: [[0.0; 2]; CHUNK],
        output: [[0.0; 2]; CHUNK],
    };
    let control = PlayerControl {
        feeds,
        retired,
        levels,
        meters,
    };
    (control, player, scope)
}

impl PlayerControl {
    /// Changes the input. Returns false if the player is not running and
    /// earlier changes are still waiting.
    pub fn set_feed(&mut self, feed: Feed) -> bool {
        self.collect();
        self.feeds.push(feed).is_ok()
    }

    /// Frees inputs the player no longer uses.
    pub fn collect(&mut self) {
        while self.retired.pop().is_ok() {}
    }
}

impl Player {
    /// RT. Fills an output buffer with interleaved `channels`. Stereo goes to the
    /// first two; a single channel gets the average.
    pub fn render<T: Sample + FromSample<f32>>(
        &mut self,
        rate: f32,
        channels: usize,
        data: &mut [T],
    ) {
        let started = Instant::now();
        self.meters.rate.set(rate);
        let channels = channels.max(1);
        for block in data.chunks_mut(CHUNK * channels) {
            let count = block.len() / channels;
            self.process(rate, count);
            for (frame, [left, right]) in block.chunks_exact_mut(channels).zip(self.output) {
                match frame {
                    [mono] => *mono = T::from_sample((left + right) * 0.5),
                    [l, r, rest @ ..] => {
                        *l = T::from_sample(left);
                        *r = T::from_sample(right);
                        rest.fill(T::EQUILIBRIUM);
                    }
                    [] => {}
                }
            }
        }
        let frames = data.len() / channels;
        let meters = &self.meters;
        meters.frames.fetch_add(frames as u64, Relaxed);
        if frames > 0 {
            let load = started.elapsed().as_secs_f32() * rate / frames as f32;
            meters.load_peak.raise(load);
            let average = meters.load.get();
            meters.load.set(average + (load - average) * 0.05);
        }
    }

    /// Produces `count` frames in `self.output`.
    fn process(&mut self, rate: f32, count: usize) {
        // There must be a place to put the old feed, as freeing it could block.
        if !self.feeds.is_empty()
            && !self.retired.is_full()
            && let Ok(feed) = self.feeds.pop()
        {
            let old = std::mem::replace(&mut self.feed, feed);
            let _ = self.retired.push(old);
        }
        let input = &mut self.input[..count];
        let output = &mut self.output[..count];
        let meters = &self.meters;

        let interruptions = self.feed.read(input);
        meters.input_dropouts.fetch_add(interruptions, Relaxed);
        meters.input_latency.set(match &self.feed {
            Feed::Device(feed) => feed.latency() as f32,
            _ => 0.0,
        });
        let smoothing = (1.0 / (SMOOTHING_SECONDS * rate)).min(1.0);
        let gain = self.levels.input.get();
        for frame in &mut *input {
            self.input_gain += (gain - self.input_gain) * smoothing;
            *frame = frame.map(|s| s * self.input_gain);
        }

        self.engine
            .process(input.as_flattened(), output.as_flattened_mut());
        meters
            .firmware_rate
            .set(self.engine.firmware_rate().unwrap_or(0.0));

        let (mut invalid, mut clipped) = (0, 0);
        for sample in output.as_flattened_mut() {
            if !sample.is_finite() {
                *sample = 0.0;
                invalid += 1;
            } else if sample.abs() > 1.0 {
                *sample = sample.clamp(-1.0, 1.0);
                clipped += 1;
            }
        }
        if invalid > 0 {
            meters.invalid_samples.fetch_add(invalid, Relaxed);
        }
        if clipped > 0 {
            meters.clipped_samples.fetch_add(clipped, Relaxed);
        }

        for (peaks, frames) in [
            (&meters.input_peaks, &*input),
            (&meters.output_peaks, &*output),
        ] {
            for (channel, peak) in peaks.iter().enumerate() {
                peak.raise(frames.iter().fold(0.0, |p, f| p.max(f[channel].abs())));
            }
        }
        for (i, o) in input.iter().zip(&*output) {
            let _ = self.scope.push([i[0], i[1], o[0], o[1]]);
        }
        let volume = self.levels.volume.get();
        for frame in output {
            self.volume += (volume - self.volume) * smoothing;
            *frame = frame.map(|s| s * self.volume);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::feed::Clip;

    fn constant(level: f32) -> Feed {
        let clip = Clip {
            frames: vec![[level, level / 2.0]; 10],
            rate: 48_000.0,
        };
        Feed::clip(&clip, 48_000.0)
    }

    #[test]
    fn measures_and_shows_the_signal_without_firmware() {
        let (_, engine) = mcu_runtime::engine();
        let (mut control, mut player, mut scope) = player(engine);
        assert!(control.set_feed(constant(0.5)));
        let mut data = [1.0_f32; 3 * 1000];
        player.render(48_000.0, 3, &mut data);
        assert_eq!(data, [0.0; 3000], "no firmware, no sound");

        let meters = &control.meters;
        assert_eq!(meters.frames.load(Relaxed), 1000);
        assert_eq!(meters.input_peaks[0].take(), 0.5);
        assert_eq!(meters.input_peaks[1].take(), 0.25);
        assert_eq!(meters.input_peaks[0].take(), 0.0, "taken");
        assert_eq!(meters.firmware_rate.get(), 0.0);
        assert!(meters.load.get() > 0.0);
        assert_eq!(scope.slots(), 1000);
        assert_eq!(scope.pop().unwrap(), [0.5, 0.25, 0.0, 0.0]);

        // Old feeds come back to be freed.
        assert_eq!(control.retired.slots(), 1);
        assert!(control.set_feed(Feed::Silence));
        player.render(48_000.0, 2, &mut [0_i16; 20]);
        assert_eq!(control.retired.slots(), 1);
        control.collect();
        assert_eq!(control.retired.slots(), 0);
    }

    #[test]
    fn a_full_scope_does_not_stop_the_sound() {
        let (_, engine) = mcu_runtime::engine();
        let (_control, mut player, scope) = player(engine);
        let mut data = vec![0.0_f32; 2 * SCOPE_FRAMES + 2000];
        player.render(48_000.0, 2, &mut data);
        assert_eq!(scope.slots(), SCOPE_FRAMES);
    }
}
