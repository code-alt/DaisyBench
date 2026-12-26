//! WAV files as stereo floating point.

use std::path::{Path, PathBuf};

use hound::{SampleFormat, WavReader, WavSpec, WavWriter};

use crate::Frame;

#[derive(Debug, thiserror::Error)]
#[error("{path}: {source}")]
pub struct WavError {
    path: PathBuf,
    source: hound::Error,
}

/// Reads any PCM or 32-bit float file. Mono plays on both sides; channels after
/// the second are ignored. Also returns the sample rate.
pub fn read_wav(path: impl AsRef<Path>) -> Result<(Vec<Frame>, u32), WavError> {
    let path = path.as_ref();
    let read = || {
        let mut reader = WavReader::open(path)?;
        let spec = reader.spec();
        let samples: Vec<f32> = match spec.sample_format {
            SampleFormat::Float => reader.samples::<f32>().collect::<Result<_, _>>()?,
            SampleFormat::Int => {
                let scale = 1.0 / (1_u64 << (spec.bits_per_sample - 1)) as f32;
                let samples = reader.samples::<i32>();
                samples
                    .map(|s| s.map(|s| s as f32 * scale))
                    .collect::<Result<_, _>>()?
            }
        };
        let frames = samples.chunks_exact(usize::from(spec.channels).max(1));
        let frames = frames.map(|f| [f[0], *f.get(1).unwrap_or(&f[0])]);
        Ok((frames.collect(), spec.sample_rate))
    };
    read().map_err(|source| WavError {
        path: path.to_owned(),
        source,
    })
}

/// Writes a 32-bit float file, which keeps values beyond full scale.
pub fn write_wav(path: impl AsRef<Path>, frames: &[Frame], rate: u32) -> Result<(), WavError> {
    let path = path.as_ref();
    let write = || {
        let spec = WavSpec {
            channels: 2,
            sample_rate: rate,
            bits_per_sample: 32,
            sample_format: SampleFormat::Float,
        };
        let mut writer = WavWriter::create(path, spec)?;
        for &sample in frames.as_flattened() {
            writer.write_sample(sample)?;
        }
        writer.finalize()
    };
    write().map_err(|source| WavError {
        path: path.to_owned(),
        source,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn float_files_survive_a_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        let frames = [[0.0, 1.5], [-0.25, f32::MIN_POSITIVE]];
        write_wav(&path, &frames, 96000).unwrap();
        assert_eq!(read_wav(&path).unwrap(), (frames.to_vec(), 96000));
    }

    #[test]
    fn mono_and_integer_files_are_converted() {
        let dir = tempfile::tempdir().unwrap();
        for (bits, half) in [(16, 1 << 14), (24, 1 << 22), (32, 1 << 30)] {
            let path = dir.path().join(format!("{bits}.wav"));
            let spec = WavSpec {
                channels: 1,
                sample_rate: 44100,
                bits_per_sample: bits,
                sample_format: SampleFormat::Int,
            };
            let mut writer = WavWriter::create(&path, spec).unwrap();
            writer.write_sample(half).unwrap();
            writer.write_sample(-half).unwrap();
            writer.finalize().unwrap();
            let expected = vec![[0.5, 0.5], [-0.5, -0.5]];
            assert_eq!(read_wav(&path).unwrap(), (expected, 44100));
        }
    }

    #[test]
    fn errors_name_the_file() {
        let error = read_wav("missing.wav").unwrap_err().to_string();
        assert!(error.contains("missing.wav"), "{error}");
    }
}
