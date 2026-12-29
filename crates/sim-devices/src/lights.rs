//! LEDs that are told their colour by a bus.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

use mcu_runtime::{McuIo, SpiDevice};

/// Colours that can be read from any thread without waiting.
#[derive(Debug)]
pub struct Lights(Vec<AtomicU32>);

impl Lights {
    pub fn new(count: usize) -> Self {
        Self((0..count).map(|_| AtomicU32::new(0)).collect())
    }

    /// Red, green and blue of each LED.
    pub fn colors(&self) -> impl ExactSizeIterator<Item = [u8; 3]> {
        let bytes = |light: &AtomicU32| {
            let [_, red, green, blue] = light.load(Relaxed).to_be_bytes();
            [red, green, blue]
        };
        self.0.iter().map(bytes)
    }

    pub fn lit(&self) -> usize {
        self.colors().filter(|&color| color != [0; 3]).count()
    }

    pub(crate) fn set(&self, index: usize, [red, green, blue]: [u8; 3]) {
        if let Some(light) = self.0.get(index) {
            light.store(u32::from_be_bytes([0, red, green, blue]), Relaxed);
        }
    }
}

/// A strip of APA102 LEDs. The colours arrive in the order red, green, blue, which is
/// what libDaisy sends unless told otherwise.
pub struct Dotstar {
    pub lights: std::sync::Arc<Lights>,
    state: Mutex<Frames>,
}

#[derive(Debug, Default)]
struct Frames {
    word: Vec<u8>,
    /// Which LED the next word is for. Nothing is for any before a start frame.
    next: Option<usize>,
}

impl Dotstar {
    pub fn new(count: usize) -> Self {
        Self {
            lights: std::sync::Arc::new(Lights::new(count)),
            state: Mutex::default(),
        }
    }
}

impl SpiDevice for Dotstar {
    fn exchange(&self, _: &McuIo, tx: Option<&[u8]>, rx: Option<&mut [u8]>) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        for &byte in tx.unwrap_or_default() {
            state.word.push(byte);
            let [head, red, green, blue] = state.word[..] else {
                continue;
            };
            state.word.clear();
            if [head, red, green, blue] == [0; 4] {
                state.next = Some(0);
            } else if let Some(index) = state.next.filter(|_| head >= 0xe0) {
                // Eyes see low currents as brighter than they are.
                let brightness = (f32::from(head & 31) / 31.0).sqrt();
                let dimmed = |level: u8| (f32::from(level) * brightness).round() as u8;
                self.lights.set(index, [red, green, blue].map(dimmed));
                state.next = Some(index + 1);
            }
        }
        if let Some(rx) = rx {
            rx.fill(0xff);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_strip_takes_one_word_per_light() {
        let strip = Dotstar::new(3);
        let io = McuIo::new(3.3);
        strip.exchange(&io, Some(&[0; 4]), None);
        strip.exchange(&io, Some(&[0xff, 1, 2, 3, 0xe0, 9, 9, 9, 0xff]), None);
        strip.exchange(&io, Some(&[7, 8, 9]), None);
        strip.exchange(&io, Some(&[0xff; 4]), None);
        let colors: Vec<_> = strip.lights.colors().collect();
        assert_eq!(colors, [[1, 2, 3], [0; 3], [7, 8, 9]]);
        assert_eq!(strip.lights.lit(), 2);
    }
}
