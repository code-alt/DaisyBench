//! MIDI ports of the computer, and the traffic between them and the firmware.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use mcu_runtime::{McuIo, MidiPort};
use midir::{Ignore, MidiInput, MidiInputConnection, MidiOutput, MidiOutputConnection};

const CLIENT: &str = "DaisyBench";
/// Messages kept for display.
const HISTORY: usize = 200;
/// Longest system exclusive message.
const MAX_MESSAGE: usize = 4096;

/// Names of the available ports.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MidiPorts {
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
}

pub fn midi_ports() -> MidiPorts {
    let mut names = MidiPorts::default();
    if let Ok(client) = MidiInput::new(CLIENT) {
        let ports = client.ports();
        names.inputs = ports
            .iter()
            .filter_map(|p| client.port_name(p).ok())
            .collect();
    }
    if let Ok(client) = MidiOutput::new(CLIENT) {
        let ports = client.ports();
        names.outputs = ports
            .iter()
            .filter_map(|p| client.port_name(p).ok())
            .collect();
    }
    names
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MidiSettings {
    /// Ports by name.
    pub input: Option<String>,
    pub output: Option<String>,
    /// Where the firmware receives messages: USB or the serial (DIN) port.
    pub port: MidiPort,
    /// Sends the firmware's own output back to it.
    pub loopback: bool,
}

impl Default for MidiSettings {
    fn default() -> Self {
        Self {
            input: None,
            output: None,
            port: MidiPort::Usb,
            loopback: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MidiEvent {
    /// Counts up from zero, so a reader can ask for what it has not seen.
    pub sequence: u64,
    /// Since the workbench started.
    pub time: Duration,
    pub from_firmware: bool,
    pub bytes: Vec<u8>,
}

#[derive(Debug, thiserror::Error)]
pub enum MidiError {
    #[error("there is no MIDI port called {0:?}")]
    NoSuchPort(String),
    #[error("could not open {0:?}; another program may be using it")]
    Unavailable(String),
}

#[derive(Default)]
struct History {
    events: VecDeque<MidiEvent>,
    next: u64,
}

/// Carries messages between the firmware and MIDI ports. The audio thread is
/// not involved: `McuIo` has lock-free queues for it.
pub struct MidiRouter {
    io: Arc<McuIo>,
    started: Instant,
    history: Mutex<History>,
    connections: Mutex<Connections>,
}

#[derive(Default)]
struct Connections {
    settings: MidiSettings,
    /// Closed when dropped.
    _input: Option<MidiInputConnection<()>>,
    output: Option<MidiOutputConnection>,
    /// One for each of the firmware's ports.
    assemblers: [Assembler; 2],
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

impl MidiRouter {
    pub fn new(io: Arc<McuIo>) -> Arc<Self> {
        Arc::new(Self {
            io,
            started: Instant::now(),
            history: Mutex::default(),
            connections: Mutex::default(),
        })
    }

    /// Opens other ports. After an error, neither is connected.
    pub fn configure(self: &Arc<Self>, settings: MidiSettings) -> Result<(), MidiError> {
        let mut connections = lock(&self.connections);
        // A port can only be opened once, so close the old ones first.
        *connections = Connections::default();
        let input = match &settings.input {
            Some(name) => Some(self.open_input(name, settings.port)?),
            None => None,
        };
        let output = match &settings.output {
            Some(name) => Some(open_output(name)?),
            None => None,
        };
        *connections = Connections {
            settings,
            _input: input,
            output,
            assemblers: Default::default(),
        };
        Ok(())
    }

    fn open_input(
        self: &Arc<Self>,
        name: &str,
        port: MidiPort,
    ) -> Result<MidiInputConnection<()>, MidiError> {
        let unavailable = || MidiError::Unavailable(name.to_owned());
        let mut client = MidiInput::new(CLIENT).map_err(|_| unavailable())?;
        client.ignore(Ignore::None);
        let ports = client.ports();
        let source = ports
            .iter()
            .find(|p| client.port_name(p).is_ok_and(|n| n == name))
            .ok_or_else(|| MidiError::NoSuchPort(name.to_owned()))?;
        let router = self.clone();
        let receive = move |_: u64, message: &[u8], _: &mut ()| router.send_to(port, message);
        client
            .connect(source, CLIENT, receive, ())
            .map_err(|_| unavailable())
    }

    /// Sends a message to the firmware, as if it came from the MIDI input.
    pub fn send(&self, message: &[u8]) {
        let port = lock(&self.connections).settings.port;
        self.send_to(port, message);
    }

    fn send_to(&self, port: MidiPort, message: &[u8]) {
        self.io.send_midi(port, message);
        self.record(false, message);
    }

    /// Passes on what the firmware has sent. To be called regularly.
    pub fn forward(&self) {
        while let Some(chunk) = self.io.receive_midi() {
            let mut connections = lock(&self.connections);
            let Connections {
                settings,
                output,
                assemblers,
                ..
            } = &mut *connections;
            for &byte in chunk.bytes() {
                let Some(message) = assemblers[chunk.port as usize].push(byte) else {
                    continue;
                };
                self.record(true, message);
                if let Some(output) = output {
                    let _ = output.send(message);
                }
                if settings.loopback {
                    self.send_to(settings.port, message);
                }
            }
        }
    }

    fn record(&self, from_firmware: bool, message: &[u8]) {
        // Clock and active sensing would drown everything else.
        if matches!(message, [0xf8 | 0xfe]) {
            return;
        }
        let mut history = lock(&self.history);
        let sequence = history.next;
        history.next += 1;
        if history.events.len() == HISTORY {
            history.events.pop_front();
        }
        history.events.push_back(MidiEvent {
            sequence,
            time: self.started.elapsed(),
            from_firmware,
            bytes: message.to_vec(),
        });
    }

    /// Recent messages from `sequence` on, oldest first.
    pub fn history_since(&self, sequence: u64) -> Vec<MidiEvent> {
        let history = lock(&self.history);
        let new = history.events.iter().filter(|e| e.sequence >= sequence);
        new.cloned().collect()
    }
}

fn open_output(name: &str) -> Result<MidiOutputConnection, MidiError> {
    let unavailable = || MidiError::Unavailable(name.to_owned());
    let client = MidiOutput::new(CLIENT).map_err(|_| unavailable())?;
    let ports = client.ports();
    let target = ports
        .iter()
        .find(|p| client.port_name(p).is_ok_and(|n| n == name))
        .ok_or_else(|| MidiError::NoSuchPort(name.to_owned()))?;
    client.connect(target, CLIENT).map_err(|_| unavailable())
}

/// Splits a stream of bytes into messages.
#[derive(Debug, Default)]
struct Assembler {
    message: Vec<u8>,
    /// Whether `message` was handed out and the next byte starts a new one.
    complete: bool,
    realtime: [u8; 1],
}

impl Assembler {
    /// Returns a message once its last byte has arrived.
    fn push(&mut self, byte: u8) -> Option<&[u8]> {
        // Real-time messages may come in the middle of others.
        if byte >= 0xf8 {
            self.realtime = [byte];
            return Some(&self.realtime);
        }
        if self.complete {
            self.complete = false;
            // Channel messages may leave out a status byte that stays the same.
            let running = byte < 0x80 && self.message.first().is_some_and(|s| *s < 0xf0);
            self.message.truncate(usize::from(running));
        }
        let in_sysex = self.message.first() == Some(&0xf0);
        if byte >= 0x80 && !(byte == 0xf7 && in_sysex) {
            self.message.clear();
        } else if self.message.is_empty() || self.message.len() >= MAX_MESSAGE {
            // Data without a status, or more than anyone could want.
            self.message.clear();
            return None;
        }
        self.message.push(byte);
        let length = match self.message[0] {
            0xf0 if byte == 0xf7 => self.message.len(),
            0xf0 => return None,
            0xc0..0xe0 | 0xf1 | 0xf3 => 2,
            0x80..0xf0 | 0xf2 => 3,
            _ => 1,
        };
        self.complete = self.message.len() >= length;
        self.complete.then_some(&self.message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(bytes: &[u8]) -> Vec<Vec<u8>> {
        let mut assembler = Assembler::default();
        let mut messages = Vec::new();
        for &byte in bytes {
            messages.extend(assembler.push(byte).map(<[u8]>::to_vec));
        }
        messages
    }

    #[test]
    fn splits_a_stream_into_messages() {
        assert_eq!(
            split(&[0x90, 60, 100, 0xc0, 5]),
            [vec![0x90, 60, 100], vec![0xc0, 5]]
        );
        assert_eq!(
            split(&[0x90, 60, 100, 60, 0, 61, 1]),
            [vec![0x90, 60, 100], vec![0x90, 60, 0], vec![0x90, 61, 1]],
            "running status"
        );
        assert_eq!(
            split(&[0xf0, 1, 0xf8, 2, 0xf7, 0xb0, 1, 2]),
            [vec![0xf8], vec![0xf0, 1, 2, 0xf7], vec![0xb0, 1, 2]],
            "clock within system exclusive"
        );
        assert_eq!(
            split(&[0xf6, 0xf2, 1, 2, 0xf3, 1]),
            [vec![0xf6], vec![0xf2, 1, 2], vec![0xf3, 1]]
        );
    }

    #[test]
    fn recovers_from_incomplete_messages() {
        assert_eq!(split(&[1, 2, 3]), Vec::<Vec<u8>>::new());
        assert_eq!(split(&[0x90, 60, 0xb0, 1, 2]), [[0xb0, 1, 2]]);
        assert_eq!(split(&[0xf0, 1, 2, 0x90, 60, 1]), [[0x90, 60, 1]]);
        let mut endless = vec![0xf0];
        endless.extend([1; 2 * MAX_MESSAGE]);
        endless.extend([0x90, 60, 1]);
        assert_eq!(split(&endless), [[0x90, 60, 1]]);
        assert_eq!(
            split(&[0xf0, 1, 0xf7, 5, 6]),
            [[0xf0, 1, 0xf7]],
            "no running status"
        );
    }

    #[test]
    fn keeps_a_history_without_clock_messages() {
        let router = MidiRouter::new(McuIo::new(3.3));
        router.send(&[0xf8]);
        for note in 0..=HISTORY {
            router.send(&[0x90, (note % 128) as u8, 1]);
        }
        let history = router.history_since(0);
        assert_eq!(history.len(), HISTORY);
        assert_eq!(history[0].sequence, 1);
        assert!(!history[0].from_firmware);
        assert_eq!(router.history_since(HISTORY as u64).len(), 1);
    }

    #[test]
    fn unknown_ports_are_reported() {
        let router = MidiRouter::new(McuIo::new(3.3));
        for settings in [
            MidiSettings {
                input: Some("no such port".into()),
                ..Default::default()
            },
            MidiSettings {
                output: Some("no such port".into()),
                ..Default::default()
            },
        ] {
            let error = router.configure(settings).unwrap_err();
            assert!(matches!(error, MidiError::NoSuchPort(_)), "{error}");
        }
        router.configure(MidiSettings::default()).unwrap();
    }
}
