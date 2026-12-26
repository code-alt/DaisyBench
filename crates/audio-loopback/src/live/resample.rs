//! Band-limited sample rate conversion whose ratio may change while it runs.

use std::f64::consts::PI;

use crate::Frame;

/// Positions between two input samples for which the filter is tabulated.
/// Linear interpolation between them keeps errors near -100 dB.
const PHASES: usize = 256;
/// Length of the filter in samples of the lower of the two rates.
const TAPS: usize = 48;
/// Cut-off relative to the lower rate's Nyquist frequency. At 48 kHz the
/// response is flat to 20 kHz and mirrored frequencies are inaudible.
const CUTOFF: f64 = 0.954;
/// Shape of the Kaiser window, for about 90 dB of rejection.
const BETA: f64 = 9.0;

/// Converts between rates by windowed-sinc interpolation. Creating one
/// allocates; using it does not.
pub struct Resampler {
    taps: usize,
    /// One filter per phase, and one more so that every phase has a successor.
    filters: Vec<f32>,
    /// The latest `taps` input frames, stored twice so that they are always
    /// available in one piece, starting at `oldest`.
    window: Vec<Frame>,
    oldest: usize,
    /// Time since the frame in the middle of the window, in input samples.
    fraction: f64,
}

impl Resampler {
    /// `step` is the typical number of input frames per output frame.
    pub fn new(step: f64) -> Self {
        let scale = step.max(1.0);
        let taps = ((TAPS as f64 * scale).ceil() as usize).next_multiple_of(2);
        let cutoff = CUTOFF / scale;
        let mut filters = Vec::with_capacity((PHASES + 1) * taps);
        for phase in 0..=PHASES {
            let fraction = phase as f64 / PHASES as f64;
            let half = taps as f64 / 2.0;
            let filter: Vec<f64> = (0..taps)
                .map(|tap| {
                    let time = tap as f64 - (half - 1.0) - fraction;
                    sinc(cutoff * time) * kaiser(time / half)
                })
                .collect();
            let sum: f64 = filter.iter().sum();
            filters.extend(filter.iter().map(|x| (x / sum) as f32));
        }
        Self {
            taps,
            filters,
            window: vec![[0.0; 2]; 2 * taps],
            oldest: 0,
            fraction: 0.0,
        }
    }

    /// Delay in input frames.
    pub fn delay(&self) -> usize {
        self.taps / 2
    }

    /// Produces the next output frame, `step` input frames after the last one.
    /// Calls `pull` for each input frame it needs.
    pub fn next(&mut self, step: f64, mut pull: impl FnMut() -> Frame) -> Frame {
        self.fraction += step;
        while self.fraction >= 1.0 {
            self.fraction -= 1.0;
            let frame = pull();
            self.window[self.oldest] = frame;
            self.window[self.oldest + self.taps] = frame;
            self.oldest = (self.oldest + 1) % self.taps;
        }
        let position = self.fraction * PHASES as f64;
        let phase = position as usize;
        let blend = (position - phase as f64) as f32;
        let (filter, rest) = self.filters[phase * self.taps..].split_at(self.taps);
        let window = &self.window[self.oldest..][..self.taps];
        let mut sum = [0.0; 2];
        for ((frame, a), b) in window.iter().zip(filter).zip(rest) {
            let weight = a + (b - a) * blend;
            sum[0] += frame[0] * weight;
            sum[1] += frame[1] * weight;
        }
        sum
    }
}

/// Converts a recording that is played in a loop, so that its end leads
/// seamlessly to its beginning.
pub fn convert_loop(frames: &[Frame], from: f64, to: f64) -> Vec<Frame> {
    if from == to || frames.is_empty() {
        return frames.to_vec();
    }
    let count = ((frames.len() as f64 * to / from).round() as usize).max(1);
    // Adjusted so that the loop ends exactly between two samples.
    let step = frames.len() as f64 / count as f64;
    let mut resampler = Resampler::new(step);
    // Begin with the first frame in the middle of the window, which is where
    // the filter is centred.
    let before = resampler.taps / 2 - 1;
    let start = frames.len() - before % frames.len();
    let mut input = frames.iter().copied().cycle().skip(start);
    let mut pull = || input.next().unwrap_or_default();
    let first = resampler.next(resampler.taps as f64, &mut pull);
    let rest = (1..count).map(|_| resampler.next(step, &mut pull));
    std::iter::once(first).chain(rest).collect()
}

fn sinc(x: f64) -> f64 {
    if x.abs() < 1e-9 {
        1.0
    } else {
        (PI * x).sin() / (PI * x)
    }
}

/// The Kaiser window, for `x` from -1 to 1.
fn kaiser(x: f64) -> f64 {
    bessel_i0(BETA * (1.0 - x * x).max(0.0).sqrt()) / bessel_i0(BETA)
}

/// The modified Bessel function of the first kind and order zero.
fn bessel_i0(x: f64) -> f64 {
    let mut term = 1.0;
    let mut sum = 1.0;
    for k in 1..50 {
        term *= (x / 2.0 / f64::from(k)).powi(2);
        sum += term;
    }
    sum
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use super::*;
    use crate::analysis::{decibels, peak, tone_level};

    fn sine(hz: f64, rate: f64, count: usize) -> Vec<Frame> {
        let sample = |i| (0.5 * (TAU * hz * i as f64 / rate).sin()) as f32;
        (0..count).map(|i| [sample(i), -sample(i)]).collect()
    }

    fn left(frames: &[Frame]) -> Vec<f32> {
        frames.iter().map(|f| f[0]).collect()
    }

    #[test]
    fn converted_sines_match_generated_ones() {
        for (from, to) in [
            (44_100.0, 48_000.0),
            (48_000.0, 96_000.0),
            (96_000.0, 48_000.0),
        ] {
            // Whole numbers of cycles, so there must be no seam at the ends.
            for hz in [100.0, 1000.0, 10_000.0, 18_000.0] {
                let input = sine(hz, from, from as usize / 10);
                let output = convert_loop(&input, from, to);
                let expected = sine(hz, to, to as usize / 10);
                assert_eq!(output.len(), expected.len());
                let error: Vec<f32> = output
                    .iter()
                    .zip(&expected)
                    .flat_map(|(a, b)| [a[0] - b[0], a[1] - b[1]])
                    .collect();
                let error = decibels(peak(&error) / 0.5);
                assert!(error < -75.0, "{hz} Hz, {from} to {to}: {error:.1} dB");
            }
        }
    }

    #[test]
    fn frequencies_beyond_the_new_range_are_removed() {
        let input = sine(30_000.0, 96_000.0, 48_000);
        let output = left(&convert_loop(&input, 96_000.0, 48_000.0));
        let level = decibels(peak(&output));
        assert!(level < -80.0, "{level:.1} dB");
    }

    #[test]
    fn the_ratio_can_change_on_the_way() {
        // Twice as fast is an octave up, once it is under way.
        let input = sine(1000.0, 48_000.0, 100_000);
        let mut input = input.iter().copied();
        let mut resampler = Resampler::new(1.0);
        let mut run = |step| -> Vec<f32> {
            (0..24_000)
                .map(|_| resampler.next(step, || input.next().unwrap())[0])
                .collect()
        };
        let normal = run(1.0);
        let fast = run(2.0);
        assert!((tone_level(&normal[100..], 1000.0, 48_000.0) - 0.5).abs() < 0.001);
        assert!((tone_level(&fast[100..], 2000.0, 48_000.0) - 0.5).abs() < 0.001);
    }

    #[test]
    fn short_loops_work() {
        let input = sine(1000.0, 48_000.0, 100);
        assert_eq!(convert_loop(&input, 48_000.0, 48_000.0), input);
        assert!(convert_loop(&[], 44_100.0, 48_000.0).is_empty());
        let constant = convert_loop(&[[0.5, 0.25]; 3], 44_100.0, 48_000.0);
        assert_eq!(constant.len(), 3);
        assert!(
            constant
                .iter()
                .all(|f| (f[0] - 0.5).abs() < 1e-6 && (f[1] - 0.25).abs() < 1e-6)
        );
    }
}
