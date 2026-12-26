//! WAV files as stereo floating point.

use std::fs::File;
use std::io::BufWriter;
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
    let mut recorder = Recorder::create(path, rate)?;
    recorder.write(frames.iter().copied())?;
    recorder.finish()
}

/// A 32-bit float file that grows while it is being recorded.
pub struct Recorder {
    path: PathBuf,
    writer: WavWriter<BufWriter<File>>,
    rate: u32,
    /// Frames until the file is brought up to date again.
    until_flush: u32,
}

impl Recorder {
    pub fn create(path: impl AsRef<Path>, rate: u32) -> Result<Self, WavError> {
        let path = path.as_ref().to_owned();
        let spec = WavSpec {
            channels: 2,
            sample_rate: rate,
            bits_per_sample: 32,
            sample_format: SampleFormat::Float,
        };
        match WavWriter::create(&path, spec) {
            Ok(writer) => Ok(Self {
                path,
                writer,
                rate,
                until_flush: rate,
            }),
            Err(source) => Err(WavError { path, source }),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    pub fn seconds(&self) -> f64 {
        f64::from(self.writer.duration()) / f64::from(self.rate)
    }

    /// The file is complete up to about the last second even if the program
    /// ends without calling `finish`.
    pub fn write(&mut self, frames: impl IntoIterator<Item = Frame>) -> Result<(), WavError> {
        let write = || {
            for [left, right] in frames {
                self.writer.write_sample(left)?;
                self.writer.write_sample(right)?;
                self.until_flush -= 1;
                if self.until_flush == 0 {
                    self.until_flush = self.rate;
                    self.writer.flush()?;
                }
            }
            Ok(())
        };
        write().map_err(|source| WavError {
            path: self.path.clone(),
            source,
        })
    }

    pub fn finish(self) -> Result<(), WavError> {
        let path = self.path;
        let result = self.writer.finalize();
        result.map_err(|source| WavError { path, source })
    }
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
    fn an_abandoned_recording_can_be_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        let mut recorder = Recorder::create(&path, 1000).unwrap();
        recorder.write([[0.5, 0.25]; 1500]).unwrap();
        assert_eq!(recorder.seconds(), 1.5);
        std::mem::forget(recorder);
        let (frames, _) = read_wav(&path).unwrap();
        assert!(frames.len() >= 1000, "{}", frames.len());
        assert_eq!(frames[999], [0.5, 0.25]);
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
