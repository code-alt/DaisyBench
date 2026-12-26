//! Where the emulated audio input gets its signal.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use rtrb::{Consumer, Producer, RingBuffer};

use super::resample::{Resampler, convert_loop};
use crate::Frame;
use crate::signal::{Signal, SignalError};
use crate::wav::{WavError, read_wav};

/// A recording that is played in a loop.
#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    pub frames: Vec<Frame>,
    pub rate: f64,
}

impl Clip {
    pub fn from_wav(path: impl AsRef<Path>) -> Result<Self, WavError> {
        let (frames, rate) = read_wav(path)?;
        Ok(Self {
            frames,
            rate: rate.into(),
        })
    }

    /// The loop is seamless if a whole number of cycles fits in `seconds`.
    pub fn from_signal(signal: &Signal, seconds: f64) -> Result<Self, SignalError> {
        let rate = 96_000.0;
        let count = (seconds * rate).round() as usize;
        let frames = signal.frames(count, rate, Path::new("."))?;
        Ok(Self { frames, rate })
    }
}

/// Room for this much input. Far more than needed, so that a stall of either
/// side does not lose track of time.
const RING_SECONDS: f64 = 1.0;
/// Extra delay that absorbs irregular timing, as a share of the size of the
/// packets in which the input arrives. It grows by the same amount whenever it
/// turns out to be too short, up to a limit.
const MARGIN: f64 = 0.5;
const MAX_MARGIN: f64 = 4.0;
/// Skip ahead if this much more than intended has piled up.
const TOLERANCE_SECONDS: f64 = 0.05;
/// Largest correction of the speed. Clocks differ by far less, and 0.5 % is a
/// change in pitch of 9 cents.
const MAX_CORRECTION: f64 = 0.005;
/// How fast deviations are corrected, per second. The integral part is chosen
/// for critical damping.
const PROPORTIONAL: f64 = 0.2;
const INTEGRAL: f64 = PROPORTIONAL * PROPORTIONAL / 4.0;
/// Averaging time for the fill level, which jumps with every packet.
const AVERAGE_SECONDS: f64 = 0.5;

/// The end of the connection that belongs to the input device's thread.
pub struct DeviceInput {
    ring: Producer<Frame>,
    packet: Arc<AtomicUsize>,
}

/// The end that belongs to the output device's thread. The two devices run on
/// different clocks, so the speed is adjusted to keep the ring about equally
/// full.
pub struct DeviceFeed {
    ring: Consumer<Frame>,
    /// Largest number of frames that have arrived at once.
    packet: Arc<AtomicUsize>,
    resampler: Resampler,
    input_rate: f64,
    output_rate: f64,
    /// Whether enough has arrived to begin.
    running: bool,
    /// In packets; see [`MARGIN`].
    margin: f64,
    /// Deviation of the fill level from the target in seconds, averaged.
    deviation: f64,
    integral: f64,
    correction: f64,
}

pub fn device_feed(input_rate: f64, output_rate: f64) -> (DeviceInput, DeviceFeed) {
    let (producer, consumer) = RingBuffer::new((input_rate * RING_SECONDS) as usize);
    let packet = Arc::new(AtomicUsize::new(0));
    let input = DeviceInput {
        ring: producer,
        packet: packet.clone(),
    };
    let feed = DeviceFeed {
        ring: consumer,
        packet,
        resampler: Resampler::new(input_rate / output_rate),
        input_rate,
        output_rate,
        running: false,
        margin: MARGIN,
        deviation: 0.0,
        integral: 0.0,
        correction: 0.0,
    };
    (input, feed)
}

impl DeviceInput {
    /// RT. Adds what the device has recorded. Frames that do not fit are lost;
    /// the other end notices the gap in time.
    pub fn push(&mut self, frames: impl ExactSizeIterator<Item = Frame>) {
        self.packet.fetch_max(frames.len(), Relaxed);
        for frame in frames {
            let _ = self.ring.push(frame);
        }
    }
}

impl DeviceFeed {
    /// RT. Fills `output` and returns how often the signal was interrupted.
    pub fn read(&mut self, output: &mut [Frame]) -> u64 {
        let seconds = output.len() as f64 / self.output_rate;
        let step = self.input_rate / self.output_rate;
        let needed = (output.len() as f64 * step * (1.0 + MAX_CORRECTION)).ceil() as usize + 1;
        let packet = self.packet.load(Relaxed);
        let target = needed + (packet as f64 * (1.0 + self.margin)) as usize;
        let available = self.ring.slots();

        if !self.running {
            if packet == 0 || available < target {
                output.fill([0.0; 2]);
                return 0;
            }
            self.running = true;
            self.deviation = 0.0;
        }
        if available < needed {
            self.running = false;
            self.margin = (self.margin + MARGIN).min(MAX_MARGIN);
            output.fill([0.0; 2]);
            return 1;
        }
        let mut interruptions = 0;
        let surplus = available.saturating_sub(target);
        if surplus as f64 > TOLERANCE_SECONDS * self.input_rate + packet as f64 {
            for _ in 0..surplus {
                let _ = self.ring.pop();
            }
            self.deviation = 0.0;
            interruptions = 1;
        }

        let deviation = (self.ring.slots() as f64 - target as f64) / self.input_rate;
        self.deviation += (deviation - self.deviation) * (1.0 - (-seconds / AVERAGE_SECONDS).exp());
        let limit = MAX_CORRECTION;
        self.integral += self.deviation * INTEGRAL * seconds;
        self.integral = self.integral.clamp(-limit, limit);
        self.correction = (self.deviation * PROPORTIONAL + self.integral).clamp(-limit, limit);

        let step = step * (1.0 + self.correction);
        for frame in output {
            let ring = &mut self.ring;
            *frame = self.resampler.next(step, || ring.pop().unwrap_or_default());
        }
        interruptions
    }

    /// RT. Delay added between the devices, in seconds.
    pub fn latency(&self) -> f64 {
        (self.ring.slots() + self.resampler.delay()) as f64 / self.input_rate
    }
}

/// What the player reads its input from.
pub enum Feed {
    Silence,
    Clip { frames: Vec<Frame>, position: usize },
    Device(Box<DeviceFeed>),
}

impl Feed {
    /// Prepares a clip for playback at `rate`.
    pub fn clip(clip: &Clip, rate: f64) -> Self {
        Self::Clip {
            frames: convert_loop(&clip.frames, clip.rate, rate),
            position: 0,
        }
    }

    /// RT. Fills `output` and returns how often the signal was interrupted.
    pub fn read(&mut self, output: &mut [Frame]) -> u64 {
        match self {
            Self::Clip { frames, position } if !frames.is_empty() => {
                for frame in output {
                    *frame = frames[*position];
                    *position = (*position + 1) % frames.len();
                }
                0
            }
            Self::Silence | Self::Clip { .. } => {
                output.fill([0.0; 2]);
                0
            }
            Self::Device(feed) => feed.read(output),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use super::*;
    use crate::analysis::{rms, strongest_frequency, tone_level};

    /// Runs both ends on simulated clocks. The input clock is fast by `drift`.
    struct Rig {
        input: DeviceInput,
        feed: DeviceFeed,
        input_rate: f64,
        /// Frames sent so far, and how many are sent and received at a time.
        sent: usize,
        packet: usize,
        block: usize,
        time: f64,
        interruptions: u64,
    }

    impl Rig {
        fn new(nominal: f64, output_rate: f64, drift: f64, packet: usize, block: usize) -> Self {
            let (input, feed) = device_feed(nominal, output_rate);
            Self {
                input,
                feed,
                input_rate: nominal * (1.0 + drift),
                sent: 0,
                packet,
                block,
                time: 0.0,
                interruptions: 0,
            }
        }

        /// Plays a 1 kHz tone, by the input's own clock.
        fn run(&mut self, seconds: f64) -> Vec<f32> {
            let mut output = Vec::new();
            let mut block = vec![[0.0; 2]; self.block];
            let end = self.time + seconds;
            let nominal = self.feed.input_rate;
            while self.time < end {
                self.time += self.block as f64 / self.feed.output_rate;
                while (self.sent + self.packet) as f64 <= self.time * self.input_rate {
                    let sent = self.sent;
                    self.input.push((0..self.packet).map(|i| {
                        let s = 0.5 * (TAU * 1000.0 * (sent + i) as f64 / nominal).sin();
                        [s as f32; 2]
                    }));
                    self.sent += self.packet;
                }
                self.interruptions += self.feed.read(&mut block);
                output.extend(block.iter().map(|f| f[0]));
            }
            output
        }
    }

    #[test]
    fn follows_a_clock_that_drifts() {
        for drift in [-0.001, 0.0, 0.0003, 0.002] {
            for (nominal, rate) in [
                (48_000.0, 48_000.0),
                (44_100.0, 48_000.0),
                (48_000.0, 96_000.0),
            ] {
                let mut rig = Rig::new(nominal, rate, drift, 480, 512);
                rig.run(60.0);
                assert_eq!(rig.interruptions, 0, "drift {drift}, {nominal} to {rate}");
                assert!(
                    (rig.feed.correction - drift).abs() < 3e-4,
                    "{}",
                    rig.feed.correction
                );
                // Settled at the intended delay, whatever the drift. Packets make
                // it jump by their length.
                let packet = 480.0 / nominal;
                let target = packet * (1.0 + MARGIN) + 24.0 / nominal;
                assert!(
                    (rig.feed.latency() - target).abs() < packet,
                    "{}",
                    rig.feed.latency()
                );

                let output = rig.run(1.0);
                let hz = 1000.0 * (1.0 + drift);
                assert!((strongest_frequency(&output, rate) - hz).abs() < 0.2);
                assert!((tone_level(&output, hz, rate) - 0.5).abs() < 0.01);
            }
        }
    }

    #[test]
    fn recovers_from_a_pause_and_a_pile_up() {
        let mut rig = Rig::new(48_000.0, 48_000.0, 0.0, 480, 480);
        rig.run(1.0);
        // The input device stalls.
        let mut block = vec![[0.0; 2]; 480];
        for _ in 0..10 {
            rig.interruptions += rig.feed.read(&mut block);
        }
        assert_eq!(rig.interruptions, 1, "a pause counts once");
        assert_eq!(block, vec![[0.0; 2]; 480]);
        // The speed is still being corrected, so do not look for an exact pitch.
        let tone = 0.5_f64.sqrt() * 0.5;
        assert!((rms(&rig.run(1.0)[24_000..]) - tone).abs() < 0.001);
        assert_eq!(rig.interruptions, 1);

        // The output device stalls.
        rig.time += 0.3;
        rig.run(1.0);
        assert_eq!(rig.interruptions, 2);
        assert!(rig.feed.latency() < 0.05);
    }

    #[test]
    fn the_delay_grows_until_late_packets_do_not_matter() {
        // Every now and then, nothing arrives for three blocks.
        let (mut input, mut feed) = device_feed(48_000.0, 48_000.0);
        let mut block = vec![[0.0; 2]; 480];
        let mut late = 0;
        let mut interruptions = Vec::new();
        for i in 0..10_000 {
            late += 1;
            if i % 100 < 97 {
                for _ in 0..std::mem::take(&mut late) {
                    input.push([[0.1; 2]; 480].into_iter());
                }
            }
            if feed.read(&mut block) > 0 {
                interruptions.push(i);
            }
        }
        assert!((1..=6).contains(&interruptions.len()), "{interruptions:?}");
        assert!(interruptions.iter().all(|&i| i < 2000), "{interruptions:?}");
        assert!(feed.latency() < 0.06);
    }

    #[test]
    fn nothing_is_heard_until_enough_has_arrived() {
        let (mut input, mut feed) = device_feed(48_000.0, 48_000.0);
        let mut block = [[1.0; 2]; 64];
        assert_eq!(feed.read(&mut block), 0);
        assert_eq!(block, [[0.0; 2]; 64]);
        input.push([[0.5; 2]; 64].into_iter());
        assert_eq!(feed.read(&mut block), 0);
        assert_eq!(block, [[0.0; 2]; 64]);
    }

    #[test]
    fn clips_repeat_at_the_right_speed() {
        let sine = Signal::Sine {
            hz: 1000.0,
            level: 0.5,
            length: None,
        };
        let clip = Clip::from_signal(&sine, 0.1).unwrap();
        let mut feed = Feed::clip(&clip, 48_000.0);
        let mut output = vec![[0.0; 2]; 48_000];
        for block in output.chunks_mut(100) {
            assert_eq!(feed.read(block), 0);
        }
        let left: Vec<f32> = output.iter().map(|f| f[0]).collect();
        assert!((tone_level(&left, 1000.0, 48_000.0) - 0.5).abs() < 0.005);
        assert_eq!(output[..4800], output[4800..9600]);

        let mut empty = Feed::clip(
            &Clip {
                frames: vec![],
                rate: 48_000.0,
            },
            48_000.0,
        );
        empty.read(&mut output);
        assert!(output.iter().all(|f| *f == [0.0; 2]));
    }
}
