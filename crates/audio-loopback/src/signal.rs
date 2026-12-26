//! Test signals.

use std::f64::consts::TAU;
use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::Deserialize;

use crate::Frame;
use crate::wav::{WavError, read_wav};

/// What goes into the firmware's audio input. Levels are linear, with 1 as full
/// scale; times are in seconds.
#[derive(Debug, Clone, PartialEq, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Signal {
    #[default]
    Silence,
    /// A single sample.
    Impulse {
        #[serde(default)]
        at: f64,
        #[serde(default = "default_impulse")]
        level: f64,
    },
    Sine {
        hz: f64,
        #[serde(default = "default_level")]
        level: f64,
        /// Stop after this long, for hearing what rings on.
        #[serde(default)]
        length: Option<f64>,
    },
    /// Glides through all frequencies, spending equal time in each octave.
    Sweep {
        #[serde(default = "default_from_hz")]
        from_hz: f64,
        #[serde(default = "default_to_hz")]
        to_hz: f64,
        #[serde(default = "default_level")]
        level: f64,
        length: f64,
    },
    /// White noise, the same every time.
    Noise {
        #[serde(default = "default_level")]
        level: f64,
        #[serde(default)]
        length: Option<f64>,
    },
    /// A file, relative to the test description. Must match the firmware's rate.
    Wav(PathBuf),
}

fn default_impulse() -> f64 {
    0.9
}
fn default_level() -> f64 {
    0.25
}
fn default_from_hz() -> f64 {
    20.0
}
fn default_to_hz() -> f64 {
    20_000.0
}

#[derive(Debug, thiserror::Error)]
pub enum SignalError {
    #[error(transparent)]
    Wav(#[from] WavError),
    #[error("{path} is recorded at {file} Hz, but the firmware runs at {firmware} Hz")]
    Rate {
        path: PathBuf,
        file: u32,
        firmware: u32,
    },
}

impl Signal {
    /// Produces `count` frames, the same on both sides unless read from a file.
    /// Relative file names start at `folder`.
    pub fn frames(
        &self,
        count: usize,
        rate: f64,
        folder: &Path,
    ) -> Result<Vec<Frame>, SignalError> {
        let generate = |f: &mut dyn FnMut(f64) -> f64| {
            let sample = |i| f(i as f64 / rate) as f32;
            (0..count).map(sample).map(|s| [s, s]).collect()
        };
        let sounding = |time: f64, length: &Option<f64>| length.is_none_or(|l| time < l);
        Ok(match self {
            Signal::Silence => vec![[0.0; 2]; count],
            Signal::Impulse { at, level } => {
                let mut frames = vec![[0.0; 2]; count];
                if let Some(frame) = frames.get_mut((at * rate).round() as usize) {
                    *frame = [*level as f32; 2];
                }
                frames
            }
            Signal::Sine { hz, level, length } => generate(&mut |t| {
                if sounding(t, length) {
                    level * (TAU * hz * t).sin()
                } else {
                    0.0
                }
            }),
            Signal::Sweep {
                from_hz,
                to_hz,
                level,
                length,
            } => {
                let octaves = (to_hz / from_hz).ln();
                generate(&mut |t| {
                    if t >= *length {
                        return 0.0;
                    }
                    let cycles = from_hz * length / octaves * ((octaves * t / length).exp() - 1.0);
                    level * (TAU * cycles).sin()
                })
            }
            Signal::Noise { level, length } => {
                let mut state = 0x2545_f491_u32;
                generate(&mut |t| {
                    state ^= state << 13;
                    state ^= state >> 17;
                    state ^= state << 5;
                    let noise = f64::from(state) / f64::from(u32::MAX) * 2.0 - 1.0;
                    if sounding(t, length) {
                        level * noise
                    } else {
                        0.0
                    }
                })
            }
            Signal::Wav(path) => {
                let path = folder.join(path);
                let (mut frames, file) = read_wav(&path)?;
                let firmware = rate.round() as u32;
                if file != firmware {
                    return Err(SignalError::Rate {
                        path,
                        file,
                        firmware,
                    });
                }
                frames.resize(count, [0.0; 2]);
                frames
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::{peak, strongest_frequency};

    fn left(signal: &str, count: usize) -> Vec<f32> {
        let signal: Signal = serde_json::from_str(signal).unwrap();
        let frames = signal.frames(count, 48000.0, Path::new("")).unwrap();
        frames.iter().map(|f| f[0]).collect()
    }

    #[test]
    fn an_impulse_is_one_sample() {
        let samples = left(r#"{"impulse": {"at": 0.001, "level": 0.5}}"#, 100);
        assert_eq!(samples[48], 0.5);
        assert_eq!(samples.iter().filter(|&&s| s != 0.0).count(), 1);
        assert!(
            left(r#"{"impulse": {"at": 9}}"#, 100)
                .iter()
                .all(|&s| s == 0.0)
        );
    }

    #[test]
    fn a_sine_has_the_right_pitch_and_length() {
        let samples = left(
            r#"{"sine": {"hz": 1000, "level": 0.5, "length": 0.5}}"#,
            48000,
        );
        assert!((peak(&samples) - 0.5).abs() < 1e-3);
        assert!((strongest_frequency(&samples[..24000], 48000.0) - 1000.0).abs() < 0.5);
        assert!(samples[24000..].iter().all(|&s| s == 0.0));
    }

    #[test]
    fn a_sweep_passes_its_geometric_middle_halfway() {
        let samples = left(
            r#"{"sweep": {"from_hz": 100, "to_hz": 6400, "length": 1}}"#,
            48000,
        );
        let middle = strongest_frequency(&samples[23500..24500], 48000.0);
        assert!((middle - 800.0).abs() < 30.0, "{middle}");
        let start = strongest_frequency(&samples[..2400], 48000.0);
        assert!((start - 110.0).abs() < 20.0, "{start}");
    }

    #[test]
    fn noise_is_repeatable_and_bounded() {
        let noise = left(r#"{"noise": {"level": 0.5}}"#, 10_000);
        assert_eq!(noise, left(r#"{"noise": {"level": 0.5}}"#, 10_000));
        assert!(peak(&noise) <= 0.5 && peak(&noise) > 0.49);
    }

    #[test]
    fn files_must_match_the_sample_rate() {
        let dir = tempfile::tempdir().unwrap();
        crate::write_wav(dir.path().join("in.wav"), &[[0.1, 0.2]], 44100).unwrap();
        let signal: Signal = serde_json::from_str(r#"{"wav": "in.wav"}"#).unwrap();
        let frames = signal.frames(3, 44100.0, dir.path()).unwrap();
        assert_eq!(frames, [[0.1, 0.2], [0.0, 0.0], [0.0, 0.0]]);
        let error = signal.frames(3, 48000.0, dir.path()).unwrap_err();
        assert!(error.to_string().contains("44100"), "{error}");
    }
}
