//! Measurements on finished audio.

use std::f64::consts::TAU;

use realfft::RealFftPlanner;

/// Values that never belong in an audio signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Defects {
    pub nans: usize,
    pub infinities: usize,
    /// Numbers so small that many processors handle them slowly.
    pub denormals: usize,
    /// Samples at or beyond full scale.
    pub clipped: usize,
    /// Index of the first defect of any kind.
    pub first: Option<usize>,
}

pub fn defects(samples: &[f32]) -> Defects {
    let mut found = Defects::default();
    for (index, sample) in samples.iter().enumerate() {
        let count = if sample.is_nan() {
            &mut found.nans
        } else if sample.is_infinite() {
            &mut found.infinities
        } else if sample.is_subnormal() {
            &mut found.denormals
        } else if sample.abs() >= 1.0 {
            &mut found.clipped
        } else {
            continue;
        };
        *count += 1;
        found.first.get_or_insert(index);
    }
    found
}

/// Largest absolute value. NaNs are ignored.
pub fn peak(samples: &[f32]) -> f64 {
    let largest = samples.iter().fold(0.0_f32, |max, s| max.max(s.abs()));
    f64::from(largest)
}

/// Position of the largest absolute value.
pub fn peak_index(samples: &[f32]) -> Option<usize> {
    let values = samples.iter().map(|s| s.abs()).enumerate();
    let largest = values.filter(|(_, s)| !s.is_nan()).reduce(|best, next| {
        // The first one, if several are equal.
        if next.1 > best.1 { next } else { best }
    });
    largest.map(|(index, _)| index)
}

pub fn rms(samples: &[f32]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f64 = samples.iter().map(|&s| f64::from(s).powi(2)).sum();
    (sum / samples.len() as f64).sqrt()
}

/// Decibels relative to full scale. Silence is minus infinity.
pub fn decibels(level: f64) -> f64 {
    20.0 * level.log10()
}

fn hann(index: usize, count: usize) -> f64 {
    0.5 - 0.5 * (TAU * index as f64 / count as f64).cos()
}

/// Amplitude of the sine at one frequency.
pub fn tone_level(samples: &[f32], hz: f64, rate: f64) -> f64 {
    let (mut re, mut im, mut weight) = (0.0, 0.0, 0.0);
    for (index, &sample) in samples.iter().enumerate() {
        let window = hann(index, samples.len());
        let (sin, cos) = (TAU * hz * index as f64 / rate).sin_cos();
        re += window * f64::from(sample) * cos;
        im += window * f64::from(sample) * sin;
        weight += window;
    }
    if weight == 0.0 {
        return 0.0;
    }
    2.0 * re.hypot(im) / weight
}

/// Amplitudes at multiples of `rate / (2 * (len - 1))`, scaled so that a sine
/// shows its own amplitude.
pub fn spectrum(samples: &[f32]) -> Vec<f64> {
    let count = samples.len();
    if count < 2 {
        return Vec::new();
    }
    // Zero-padding gives the interpolation below more points to work with.
    let size = (2 * count).next_power_of_two();
    let fft = RealFftPlanner::<f64>::new().plan_fft_forward(size);
    let mut buffer = fft.make_input_vec();
    let mut weight = 0.0;
    for (index, (slot, &sample)) in buffer.iter_mut().zip(samples).enumerate() {
        let window = hann(index, count);
        *slot = window * f64::from(sample);
        weight += window;
    }
    let mut bins = fft.make_output_vec();
    fft.process(&mut buffer, &mut bins)
        .expect("the buffers come from the plan");
    bins.iter().map(|b| 2.0 * b.norm() / weight).collect()
}

/// Frequency of the loudest partial, or 0 for silence.
pub fn strongest_frequency(samples: &[f32], rate: f64) -> f64 {
    let levels = spectrum(samples);
    let loudest = (1..levels.len().saturating_sub(1))
        .max_by(|&a, &b| levels[a].total_cmp(&levels[b]))
        .filter(|&bin| levels[bin] > 1e-9);
    let Some(bin) = loudest else { return 0.0 };
    // The peak of a parabola through the three highest points in decibels.
    let [a, b, c] = [bin - 1, bin, bin + 1].map(|i| levels[i].max(1e-30).ln());
    let bend = a - 2.0 * b + c;
    let offset = if bend < 0.0 {
        0.5 * (a - c) / bend
    } else {
        0.0
    };
    (bin as f64 + offset) * rate / (2.0 * (levels.len() - 1) as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(hz: f64, level: f64, count: usize) -> Vec<f32> {
        let sample = |i| (level * (TAU * hz * i as f64 / 48000.0).sin()) as f32;
        (0..count).map(sample).collect()
    }

    #[test]
    fn finds_every_kind_of_defect() {
        let samples = [
            0.5,
            1.0,
            -1.5,
            f32::NAN,
            f32::NEG_INFINITY,
            1e-40,
            -0.0,
            0.999,
        ];
        let found = defects(&samples);
        let expected = Defects {
            nans: 1,
            infinities: 1,
            denormals: 1,
            clipped: 2,
            first: Some(1),
        };
        assert_eq!(found, expected);
        assert_eq!(defects(&[0.0, 0.5]), Defects::default());
    }

    #[test]
    fn levels_of_a_sine() {
        let samples = sine(997.0, 0.5, 48000);
        assert!((peak(&samples) - 0.5).abs() < 1e-3);
        assert!((decibels(rms(&samples)) - -9.03).abs() < 0.01);
        assert!((tone_level(&samples, 997.0, 48000.0) - 0.5).abs() < 1e-4);
        assert!(tone_level(&samples, 2000.0, 48000.0) < 1e-6);
        assert_eq!(decibels(rms(&[0.0; 10])), f64::NEG_INFINITY);
    }

    #[test]
    fn frequencies_are_found_between_bins() {
        for hz in [55.0, 440.3, 1234.5, 12000.0] {
            let found = strongest_frequency(&sine(hz, 0.1, 9600), 48000.0);
            assert!((found - hz).abs() < 0.2, "{hz}: {found}");
        }
        assert_eq!(strongest_frequency(&[0.0; 1000], 48000.0), 0.0);
    }

    #[test]
    fn empty_input_is_harmless() {
        assert_eq!(peak(&[]), 0.0);
        assert_eq!(peak_index(&[]), None);
        assert_eq!(rms(&[]), 0.0);
        assert_eq!(tone_level(&[], 100.0, 48000.0), 0.0);
        assert_eq!(strongest_frequency(&[1.0], 48000.0), 0.0);
    }

    #[test]
    fn the_first_of_equal_peaks_counts() {
        assert_eq!(peak_index(&[0.1, -0.7, 0.7, f32::NAN]), Some(1));
    }
}
