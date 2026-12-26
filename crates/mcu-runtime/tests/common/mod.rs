//! Helpers for running small firmwares in lockstep.
#![allow(dead_code)]

use std::path::Path;
use std::sync::Arc;

use mcu_runtime::{
    AudioProcessor, Build, ClockMode, LogSource, MainLoop, McuIo, Project, Toolchain, start,
};

pub fn build(name: &str) -> Build {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/firmware")
        .join(name);
    let toolchain = Toolchain::find().unwrap();
    toolchain
        .build(&Project::open(path).unwrap())
        .unwrap_or_else(|e| panic!("{e}"))
}

/// Firmware together with its two halves and the time in between.
pub struct Rig {
    pub io: Arc<McuIo>,
    pub main_loop: MainLoop,
    pub audio: AudioProcessor,
    started_us: u64,
    frames: u64,
}

impl Rig {
    pub fn start(build: &Build, io: Arc<McuIo>) -> Self {
        let (main_loop, audio) = start(build.dll(), &io, ClockMode::Lockstep).unwrap();
        main_loop.run_until_audio(1_000_000, || ());
        Self {
            started_us: main_loop.now(),
            io,
            main_loop,
            audio,
            frames: 0,
        }
    }

    /// Runs one block with a constant input and returns the output.
    pub fn block(&mut self, input: f32) -> Vec<f32> {
        let output = self.audio.process(|block| block.fill(input)).to_vec();
        self.frames += output.len() as u64 / 2;
        let rate = f64::from(self.audio.format().sample_rate);
        let elapsed = (self.frames as f64 * 1e6 / rate).round() as u64;
        self.main_loop.run_until(self.started_us + elapsed);
        output
    }

    pub fn blocks(&mut self, count: usize) -> Vec<f32> {
        (0..count).flat_map(|_| self.block(1.0)).collect()
    }

    pub fn printed(&self) -> Vec<String> {
        let lines = self.io.log_since(0).into_iter();
        let printed = lines.filter(|l| l.source == LogSource::Firmware);
        printed.map(|l| l.text).collect()
    }
}
