//! Builds small boards for tests.
#![allow(dead_code)] // Each test binary uses a different subset.

use board_core::circuit::Circuit;
use board_core::{
    Board, Component, ErcOptions, Net, PinConfig, PinMode, ProfileRegistry, Pull, Report,
    ResolvedBoard, SCHEMA_VERSION, check, schema::McuInstance,
};
use serde_json::{Value, json};

/// A Daisy Seed with its grounds joined and nothing else attached.
///
/// `GND` and `3V3` are supplied by the module; every other net starts empty.
#[derive(Clone)]
pub struct Bench {
    pub board: Board,
}

impl Bench {
    pub fn new() -> Self {
        Self::bare().wire("GND", "U1.DGND U1.AGND")
    }

    /// A Daisy Seed without any wiring at all.
    pub fn bare() -> Self {
        Self {
            board: Board {
                schema: None,
                schema_version: SCHEMA_VERSION,
                name: "test".into(),
                description: None,
                outline: None,
                mcu: McuInstance {
                    reference: "U1".into(),
                    profile: "daisy_seed".into(),
                    pins: Default::default(),
                    placement: None,
                },
                components: Vec::new(),
                nets: Vec::new(),
            },
        }
    }

    pub fn pin(self, pin: &str, mode: PinMode) -> Self {
        self.pin_config(pin, PinConfig::new(mode))
    }

    pub fn pin_pull(self, pin: &str, mode: PinMode, pull: Pull) -> Self {
        self.pin_config(pin, PinConfig::with_pull(mode, pull))
    }

    pub fn pin_config(mut self, pin: &str, config: PinConfig) -> Self {
        self.board.mcu.pins.insert(pin.into(), config);
        self
    }

    pub fn part(mut self, reference: &str, kind: &str, params: Value) -> Self {
        let json = json!({ "ref": reference, "type": kind, "params": params });
        let component: Component = serde_json::from_value(json).expect("valid part");
        self.board.components.push(component);
        self
    }

    pub fn resistor(self, reference: &str, ohms: f64) -> Self {
        self.part(reference, "resistor", json!({ "ohms": ohms }))
    }

    pub fn pot(self, reference: &str) -> Self {
        self.part(reference, "potentiometer", json!({ "ohms": 10_000.0 }))
    }

    /// Adds space-separated pins to a net, creating it if needed.
    pub fn wire(mut self, net: &str, pins: &str) -> Self {
        if !self.board.nets.iter().any(|n| n.name == net) {
            let supplied = if net == "3V3" {
                vec!["U1.3V3D".parse().unwrap()]
            } else {
                vec![]
            };
            self.board.nets.push(Net {
                name: net.into(),
                rail_volts: None,
                pins: supplied,
            });
        }
        let net = self.board.nets.iter_mut().find(|n| n.name == net).unwrap();
        net.pins
            .extend(pins.split_whitespace().map(|p| p.parse().unwrap()));
        self
    }

    /// Marks a net as an external supply.
    pub fn rail(self, net: &str, volts: f64) -> Self {
        let mut bench = self.wire(net, "");
        let net = bench.board.nets.iter_mut().find(|n| n.name == net).unwrap();
        net.rail_volts = Some(volts);
        bench
    }

    pub fn resolve(&self) -> ResolvedBoard {
        ResolvedBoard::new(self.board.clone(), &ProfileRegistry::default())
            .unwrap_or_else(|e| panic!("structural errors: {e:#?}"))
    }

    pub fn check(&self) -> Report {
        self.check_with(ErcOptions::default())
    }

    pub fn check_with(&self, options: ErcOptions) -> Report {
        let board = self.resolve();
        check(&board, &Circuit::new(&board), options)
    }
}

/// Codes of all errors in a report, without duplicates.
pub fn error_codes(report: &Report) -> Vec<&'static str> {
    let mut codes: Vec<_> = report.errors().map(|v| v.rule.code()).collect();
    codes.dedup();
    codes
}

/// Codes of all warnings in a report, without duplicates.
pub fn warning_codes(report: &Report) -> Vec<&'static str> {
    let mut codes: Vec<_> = report.warnings().map(|v| v.rule.code()).collect();
    codes.dedup();
    codes
}
