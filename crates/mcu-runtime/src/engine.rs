//! The audio-thread end of hot reloading: plays one firmware and crossfades to
//! the next without interrupting the stream.

use std::f32::consts::PI;

use rtrb::{Consumer, Producer, RingBuffer};

use crate::abi::MAX_BLOCK_SIZE;
use crate::firmware::AudioProcessor;

const FADE_SECONDS: f32 = 0.02;
/// Handovers that may be under way at once. Each is a rebuild, so few suffice.
const QUEUE: usize = 4;

/// Feeds a firmware's fixed-size blocks one frame at a time, which delays the
/// signal by one block.
struct Voice {
    processor: AudioProcessor,
    input: [f32; 2 * MAX_BLOCK_SIZE],
    output: [f32; 2 * MAX_BLOCK_SIZE],
    /// Frames of the current block already used.
    position: usize,
    block_size: usize,
    /// Whether `output` comes from the firmware yet.
    primed: bool,
}

impl Voice {
    fn new(processor: AudioProcessor) -> Self {
        Self {
            block_size: processor.format().block_size,
            processor,
            input: [0.0; 2 * MAX_BLOCK_SIZE],
            output: [0.0; 2 * MAX_BLOCK_SIZE],
            position: 0,
            primed: false,
        }
    }

    fn next(&mut self, input: [f32; 2]) -> [f32; 2] {
        let at = 2 * self.position;
        self.input[at..at + 2].copy_from_slice(&input);
        let output = [self.output[at], self.output[at + 1]];
        self.position += 1;
        if self.position == self.block_size {
            let gathered = &self.input;
            let result = self
                .processor
                .process(|block| block.copy_from_slice(&gathered[..block.len()]));
            self.output[..result.len()].copy_from_slice(result);
            // The firmware may have changed its block size. Start at the new one;
            // any input beyond the old block is stale but in bounds.
            self.block_size = result.len() / 2;
            self.position = 0;
            self.primed = true;
        }
        output
    }
}

/// Owned by the audio thread.
pub struct AudioEngine {
    incoming: Consumer<Box<Voice>>,
    retired: Producer<Box<Voice>>,
    current: Option<Box<Voice>>,
    next: Option<Box<Voice>>,
    fade: f32,
    fade_step: f32,
}

/// The controlling end, for any other thread.
pub struct EngineControl {
    outgoing: Producer<Box<Voice>>,
    retired: Consumer<Box<Voice>>,
}

pub fn engine() -> (EngineControl, AudioEngine) {
    let (outgoing, incoming) = RingBuffer::new(QUEUE);
    let (retired_in, retired) = RingBuffer::new(QUEUE + 2);
    let engine = AudioEngine {
        incoming,
        retired: retired_in,
        current: None,
        next: None,
        fade: 0.0,
        fade_step: 1.0,
    };
    (EngineControl { outgoing, retired }, engine)
}

impl EngineControl {
    /// Hands over new firmware. Returns it if the audio thread is not running
    /// and earlier ones are still waiting.
    pub fn play(&mut self, processor: AudioProcessor) -> Result<(), Box<AudioProcessor>> {
        self.collect();
        let voice = Box::new(Voice::new(processor));
        self.outgoing
            .push(voice)
            .map_err(|rtrb::PushError::Full(v)| Box::new(v.processor))
    }

    /// Unloads firmware the audio thread has finished with.
    pub fn collect(&mut self) {
        while self.retired.pop().is_ok() {}
    }
}

impl AudioEngine {
    /// Processes interleaved stereo of any length. Never locks, allocates or
    /// waits, unless the firmware's own callback does.
    ///
    /// # Panics
    ///
    /// Panics if the lengths differ or are odd.
    pub fn process(&mut self, input: &[f32], output: &mut [f32]) {
        assert_eq!(input.len(), output.len());
        let (input, rest) = input.as_chunks::<2>();
        assert!(rest.is_empty());
        for (&input, output) in input.iter().zip(output.as_chunks_mut::<2>().0) {
            self.start_handover();
            let old = self.current.as_mut().map_or([0.0; 2], |v| v.next(input));
            let Some(next) = &mut self.next else {
                *output = old;
                continue;
            };
            let ready = next.primed;
            let new = next.next(input);
            if !ready {
                *output = old;
                continue;
            }
            // The gains add up to 1, because a new version usually sounds much
            // like the old one.
            let new_gain = 0.5 - 0.5 * (self.fade * PI).cos();
            let old_gain = 1.0 - new_gain;
            output[0] = old[0] * old_gain + new[0] * new_gain;
            output[1] = old[1] * old_gain + new[1] * new_gain;
            self.fade += self.fade_step;
            if self.fade >= 1.0 {
                self.finish_handover();
            }
        }
    }

    /// The sample rate the current firmware asks for.
    pub fn firmware_rate(&self) -> Option<f32> {
        let voice = self.next.as_ref().or(self.current.as_ref())?;
        Some(voice.processor.format().sample_rate)
    }

    fn start_handover(&mut self) {
        // There must be a place to put the old one, as freeing it here could block.
        if self.next.is_some() || self.incoming.is_empty() || self.retired.is_full() {
            return;
        }
        if let Ok(voice) = self.incoming.pop() {
            let rate = voice.processor.format().sample_rate;
            self.fade = 0.0;
            self.fade_step = 1.0 / (FADE_SECONDS * rate).max(1.0);
            self.next = Some(voice);
        }
    }

    fn finish_handover(&mut self) {
        let old = std::mem::replace(&mut self.current, self.next.take());
        if let Some(old) = old {
            // `start_handover` made sure there is room, and only this end adds.
            let result = self.retired.push(old);
            debug_assert!(result.is_ok());
        }
    }
}
