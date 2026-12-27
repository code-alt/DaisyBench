//! The running simulation behind the window.

use std::collections::{BTreeMap, HashMap};

use audio_loopback::live::{AudioSettings, Live, PROBES, Probe};
use board_core::PinRef;
use mcu_runtime::{BuildState, PinMismatch, Project, Toolchain, compare_pins};
use sim_devices::{Curve, Panel};

use crate::document::Document;
use crate::telemetry::Telemetry;

pub struct Bench {
    // Before `live`, whose audio it listens to.
    pub telemetry: Telemetry,
    pub live: Live,
    pub panel: Panel,
    /// Automation by control.
    lanes: BTreeMap<String, Curve>,
    /// Which version of the board is being simulated.
    revision: u64,
    /// Index of each net in that version.
    nets: HashMap<String, usize>,
}

impl Bench {
    /// Starts to build and play a project. The board must have been valid once.
    pub fn start(
        project: Project,
        toolchain: Toolchain,
        document: &Document,
        audio: AudioSettings,
        volume: f32,
    ) -> Result<Self, String> {
        let (Some(board), revision) = document.valid() else {
            return Err("the board has errors; fix them to start".to_owned());
        };
        let mut live = Live::start(project, toolchain, board, audio);
        live.audio.levels.volume.set(volume);
        let mut bench = Self {
            telemetry: Telemetry::start(&mut live.audio),
            panel: live.panel(),
            live,
            lanes: BTreeMap::new(),
            revision,
            nets: HashMap::new(),
        };
        bench.index_nets(document);
        Ok(bench)
    }

    fn index_nets(&mut self, document: &Document) {
        let nets = document.valid().0.map(|b| &b.board().board().nets);
        let names = nets.into_iter().flatten().map(|n| n.name.clone());
        self.nets = names.enumerate().map(|(i, name)| (name, i)).collect();
    }

    /// Simulates the document's latest valid version.
    pub fn follow(&mut self, document: &Document) {
        let (Some(board), revision) = document.valid() else {
            return;
        };
        if revision == self.revision {
            return;
        }
        self.revision = revision;
        self.panel = self.live.set_board(board);
        self.index_nets(document);
        // The new board may lack some of the controls.
        let panel = &self.panel;
        self.lanes.retain(|name, _| panel.find(name).is_ok());
        let _ = self.live.automate(&self.lanes);
    }

    pub fn lane(&self, control: &str) -> Option<&Curve> {
        self.lanes.get(control)
    }

    pub fn set_lane(&mut self, control: &str, curve: Option<Curve>) {
        match curve {
            Some(curve) => self.lanes.insert(control.to_owned(), curve),
            None => self.lanes.remove(control),
        };
        let _ = self.live.automate(&self.lanes);
    }

    /// Voltage of a net by name.
    pub fn net_volts(&self, name: &str) -> Option<f64> {
        self.panel.net_volts(*self.nets.get(name)?)
    }

    /// GPIO number of an MCU pin.
    fn gpio(document: &Document, pin: &PinRef) -> Option<u16> {
        if pin.component != document.board().mcu.reference {
            return None;
        }
        let profile = document.profile()?;
        profile.gpio_number(profile.find_pin(&pin.pin)?)
    }

    fn net_name<'a>(document: &'a Document, pin: &PinRef) -> Option<&'a str> {
        let net = document.net_of(document.locate(pin)?)?;
        Some(&document.board().nets[net].name)
    }

    /// Voltage at a pin, whether or not it is connected.
    pub fn pin_volts(&self, document: &Document, pin: &PinRef) -> Option<f64> {
        let net = Self::net_name(document, pin);
        net.and_then(|n| self.net_volts(n))
            .or_else(|| self.live.io().pin_volts(Self::gpio(document, pin)?))
    }

    /// Records the voltages at these pins.
    pub fn probe(&self, document: &Document, pins: &[PinRef]) {
        let mut probes = [None; PROBES];
        for (slot, pin) in probes.iter_mut().zip(pins) {
            let net = Self::net_name(document, pin).and_then(|n| self.nets.get(n));
            *slot = net
                .map(|&n| Probe::Net(n))
                .or_else(|| Self::gpio(document, pin).map(Probe::Gpio));
        }
        self.live.set_probes(probes);
    }

    /// Pins that the board and the running firmware disagree about.
    pub fn pin_mismatches(&self, document: &Document) -> Vec<PinMismatch> {
        let status = self.live.firmware.status();
        // The firmware sets up its pins before it starts the audio, if it does.
        let has_audio = status.format.is_some_and(|f| f.running);
        if !has_audio && status.build != BuildState::Current {
            return Vec::new();
        }
        let board = document.valid().0;
        board.map_or_else(Vec::new, |b| compare_pins(b.board(), self.live.io()))
    }
}
