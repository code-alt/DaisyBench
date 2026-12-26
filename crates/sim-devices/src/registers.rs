//! Stand-ins for I2C and SPI parts without a model of their own.

use std::collections::VecDeque;
use std::sync::Mutex;

use mcu_runtime::{I2cDevice, McuIo, SpiDevice};

/// An I2C part with 256 registers. The first byte written selects a register;
/// reads and further writes continue from there.
#[derive(Debug)]
pub struct RegisterFile {
    state: Mutex<Registers>,
}

#[derive(Debug)]
struct Registers {
    values: [u8; 256],
    selected: u8,
}

impl Default for RegisterFile {
    fn default() -> Self {
        Self {
            state: Mutex::new(Registers {
                values: [0; 256],
                selected: 0,
            }),
        }
    }
}

impl RegisterFile {
    pub fn set(&self, register: u8, value: u8) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.values[usize::from(register)] = value;
    }

    pub fn get(&self, register: u8) -> u8 {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.values[usize::from(register)]
    }
}

impl I2cDevice for RegisterFile {
    fn transfer(&self, tx: &[u8], rx: &mut [u8]) -> bool {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((&register, data)) = tx.split_first() {
            state.selected = register;
            for &value in data {
                let at = state.selected;
                state.values[usize::from(at)] = value;
                state.selected = at.wrapping_add(1);
            }
        }
        for value in rx {
            let at = state.selected;
            *value = state.values[usize::from(at)];
            state.selected = at.wrapping_add(1);
        }
        true
    }
}

/// An SPI part that remembers what it was sent and answers from a queue.
#[derive(Debug, Default)]
pub struct SpiRecorder {
    state: Mutex<SpiTraffic>,
}

#[derive(Debug, Default)]
struct SpiTraffic {
    received: VecDeque<u8>,
    replies: VecDeque<u8>,
}

impl SpiRecorder {
    const CAPACITY: usize = 4096;

    /// Queues bytes for the firmware to read. It reads zeros after the last one.
    pub fn reply(&self, bytes: &[u8]) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.replies.extend(bytes);
    }

    /// Takes everything received so far, or the last 4096 bytes of it.
    pub fn take_received(&self) -> Vec<u8> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.received.drain(..).collect()
    }
}

impl SpiDevice for SpiRecorder {
    fn exchange(&self, _: &McuIo, tx: Option<&[u8]>, rx: Option<&mut [u8]>) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(tx) = tx {
            state.received.extend(tx);
            let excess = state.received.len().saturating_sub(Self::CAPACITY);
            state.received.drain(..excess);
        }
        for value in rx.into_iter().flatten() {
            *value = state.replies.pop_front().unwrap_or(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registers_are_read_and_written_in_sequence() {
        let device = RegisterFile::default();
        assert!(device.transfer(&[0xfe, 1, 2, 3], &mut []));
        assert_eq!(
            [device.get(0xfe), device.get(0xff), device.get(0)],
            [1, 2, 3]
        );
        let mut read = [0; 2];
        device.transfer(&[0xff], &mut read);
        assert_eq!(read, [2, 3]);
    }

    #[test]
    fn spi_traffic_is_recorded_and_answered() {
        let device = SpiRecorder::default();
        let io = McuIo::new(3.3);
        device.reply(&[7, 8]);
        let mut read = [0xff; 3];
        device.exchange(&io, Some(&[1, 2, 3]), Some(&mut read));
        assert_eq!(read, [7, 8, 0]);
        assert_eq!(device.take_received(), [1, 2, 3]);
        device.exchange(&io, Some(&[5; 5000]), None);
        assert_eq!(device.take_received().len(), 4096);
    }
}
