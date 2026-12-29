//! Sensor modules on I2C.
//!
//! Only what drivers use is there: identification, settings that change the numbers, and
//! the measurements themselves. A new measurement is always ready.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use board_core::parts::SensorModel;
use mcu_runtime::I2cDevice;

use crate::lights::Lights;
use crate::workbench::{ControlKind, Shared};

/// Something a sensor reacts to: the end of its name, its kind and where it starts.
type Input = (String, ControlKind, f64);

pub fn inputs(model: SensorModel) -> Vec<Input> {
    let range = |name: &str, [min, max, start]: [f64; 3], unit| {
        let kind = ControlKind::Range { min, max, unit };
        (name.to_owned(), kind, (start - min) / (max - min))
    };
    let buttons = |count: usize| (0..count).map(|i| (i.to_string(), ControlKind::Button, 0.0));
    match model {
        SensorModel::Mpr121 => buttons(12).collect(),
        SensorModel::Neotrellis => buttons(16).collect(),
        SensorModel::Icm20948 => {
            let axes = |kind: &str, limits: [f64; 3], unit| {
                ["x", "y", "z"].map(|axis| range(&format!("{kind}_{axis}"), limits, unit))
            };
            let mut all = Vec::new();
            all.extend(axes("accel", [-4.0, 4.0, 0.0], "g"));
            all[2].2 = 0.625; // lying on a table
            all.extend(axes("gyro", [-500.0, 500.0, 0.0], "°/s"));
            all.extend(axes("mag", [-100.0, 100.0, 0.0], "µT"));
            all.push(range("temperature", [-40.0, 85.0, 25.0], "°C"));
            all
        }
        SensorModel::Apds9960 => {
            let mut all = vec![range("proximity", [0.0, 255.0, 0.0], "")];
            all.extend(["clear", "red", "green", "blue"].map(|c| range(c, [0.0, 4096.0, 0.0], "")));
            all.extend(["up", "down"].map(|g| (g.to_owned(), ControlKind::Button, 0.0)));
            all
        }
        SensorModel::Dps310 => vec![
            range("pressure", [300.0, 1200.0, 1013.25], "hPa"),
            range("temperature", [-40.0, 85.0, 25.0], "°C"),
        ],
        SensorModel::Tlv493d => {
            let mut all = Vec::from(["x", "y", "z"].map(|a| range(a, [-130.0, 130.0, 0.0], "mT")));
            all.push(range("temperature", [-40.0, 85.0, 25.0], "°C"));
            all
        }
    }
}

#[derive(Debug)]
struct State {
    /// The ICM-20948 has four banks of registers, the others one.
    banks: [[u8; 256]; 4],
    bank: usize,
    selected: u8,
    /// Buttons as they were in the last step.
    pressed: Vec<bool>,
    /// Gestures of the APDS-9960, or key events of the NeoTrellis.
    queue: VecDeque<u8>,
    /// Which edges of each key the NeoTrellis reports.
    edges: [u8; 16],
    /// Colours that have been sent to the NeoTrellis but are not shown yet.
    colors: [u8; 48],
}

pub struct Sensor {
    model: SensorModel,
    kinds: Vec<ControlKind>,
    /// In physical units, or 0 and 1 for buttons.
    values: Vec<Shared>,
    /// Those of a NeoTrellis.
    pub lights: Arc<Lights>,
    state: Mutex<State>,
}

/// Readings of the APDS-9960's four gesture sensors: up, down, left, right.
const TOWARDS_DOWN: [u8; 4] = [200, 50, 120, 120];
const TOWARDS_UP: [u8; 4] = [50, 200, 120, 120];
/// How many of them the two phases of a gesture take. Together they fill the queue.
const PHASES: [usize; 2] = [8, 24];

impl Sensor {
    pub fn new(model: SensorModel) -> Self {
        let kinds: Vec<_> = inputs(model).into_iter().map(|(_, kind, _)| kind).collect();
        let is_grid = model == SensorModel::Neotrellis;
        let sensor = Self {
            model,
            values: kinds.iter().map(|_| Shared::new(0.0)).collect(),
            lights: Arc::new(Lights::new(if is_grid { 16 } else { 0 })),
            state: Mutex::new(State {
                banks: [[0; 256]; 4],
                bank: 0,
                selected: 0,
                pressed: vec![false; kinds.len()],
                queue: VecDeque::new(),
                edges: [0; 16],
                colors: [0; 48],
            }),
            kinds,
        };
        sensor.reset(&mut sensor.state());
        sensor
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `position` is that of the control, from 0 to 1.
    pub(crate) fn set(&self, input: usize, position: f64) {
        match self.kinds[input] {
            ControlKind::Range { min, max, .. } => {
                self.values[input].set(min + position * (max - min));
                return;
            }
            _ => self.values[input].set(f64::from(u8::from(position >= 0.5))),
        }
        let pressed = position >= 0.5;
        let mut state = self.state();
        if std::mem::replace(&mut state.pressed[input], pressed) == pressed {
            return;
        }
        match self.model {
            SensorModel::Neotrellis => {
                // The edges are "low", "high", "falling" and "rising", as if a key was
                // a signal that goes up when it is pressed.
                let edge = 2 + u8::from(pressed);
                if state.edges[input] >> edge & 1 == 1 && state.queue.len() < 64 {
                    state.queue.push_back(matrix_key(input) << 2 | edge);
                }
            }
            SensorModel::Apds9960 if pressed && state.banks[0][0x80] & 0x41 == 0x41 => {
                let is_up = input == 5;
                let mut phases = [TOWARDS_DOWN, TOWARDS_UP];
                if !is_up {
                    phases.reverse();
                }
                state.queue.clear();
                for (phase, length) in phases.into_iter().zip(PHASES) {
                    state.queue.extend(phase.repeat(length));
                }
            }
            _ => {}
        }
    }

    fn reset(&self, state: &mut State) {
        state.banks = [[0; 256]; 4];
        state.bank = 0;
        let registers = &mut state.banks[0];
        match self.model {
            SensorModel::Mpr121 => {
                registers[0x5c] = 0x10;
                registers[0x5d] = 0x24;
            }
            SensorModel::Icm20948 => {
                registers[0x00] = 0xea;
                registers[0x06] = 0x41; // asleep
            }
            SensorModel::Apds9960 => registers[0x92] = 0xab,
            SensorModel::Dps310 => {
                registers[0x0d] = 0x10;
                registers[0x08] = 0xc0;
                registers[0x10..0x18].copy_from_slice(&DPS310_COEFFICIENTS);
            }
            SensorModel::Neotrellis => {
                state.queue.clear();
                state.edges = [0; 16];
                state.colors = [0; 48];
                (0..16).for_each(|i| self.lights.set(i, [0; 3]));
            }
            SensorModel::Tlv493d => {}
        }
    }

    /// Puts the measurements into the registers.
    fn measure(&self, state: &mut State) {
        let value = |i: usize| self.values[i].get();
        match self.model {
            SensorModel::Mpr121 => {
                let registers = &mut state.banks[0];
                let count = usize::from(registers[0x5e] & 15).min(12);
                let mut touched = 0_u16;
                for pad in 0..count {
                    let is_touched = value(pad) >= 0.5;
                    touched |= u16::from(is_touched) << pad;
                    let filtered: u16 = if is_touched { 300 } else { 700 };
                    let at = 0x04 + 2 * pad;
                    registers[at..at + 2].copy_from_slice(&filtered.to_le_bytes());
                    registers[0x1e + pad] = 175;
                }
                registers[..2].copy_from_slice(&touched.to_le_bytes());
            }
            SensorModel::Icm20948 => self.measure_motion(state),
            SensorModel::Apds9960 => {
                let registers = &mut state.banks[0];
                let enable = registers[0x80];
                let is_on = |bit: u8| enable & 1 == 1 && enable >> bit & 1 == 1;
                registers[0x93] = u8::from(is_on(1)) | u8::from(is_on(2)) << 1;
                registers[0x9c] = if is_on(2) { value(0) as u8 } else { 0 };
                for color in 0..4 {
                    let level = if is_on(1) { value(1 + color) as u16 } else { 0 };
                    let at = 0x94 + 2 * color;
                    registers[at..at + 2].copy_from_slice(&level.to_le_bytes());
                }
                registers[0xae] = (state.queue.len() / 4) as u8;
                registers[0xaf] = u8::from(!state.queue.is_empty());
            }
            SensorModel::Dps310 => {
                let registers = &mut state.banks[0];
                registers[0x08] = 0xf0 | registers[0x08] & 7;
                let pressure = (100.0 * value(0) - 75_000.0) / 50_000.0;
                let temperature = value(1) / -256.0;
                for (at, scaled, config) in [(0, pressure, 0x06), (3, temperature, 0x07)] {
                    const SCALES: [f64; 8] = [
                        524_288.0,
                        1_572_864.0,
                        3_670_016.0,
                        7_864_320.0,
                        253_952.0,
                        516_096.0,
                        1_040_384.0,
                        2_088_960.0,
                    ];
                    let scale = SCALES[usize::from(registers[config] & 7)];
                    let raw = ((scaled * scale) as i32).to_be_bytes();
                    registers[at..at + 3].copy_from_slice(&raw[1..]);
                }
            }
            SensorModel::Tlv493d => {
                let [x, y, z] = [0, 1, 2].map(|i| (value(i) / 0.098).round() as i16);
                let temperature = (value(3) / 1.1).round() as i16 + 315;
                let low = |value: i16| (value & 15) as u8;
                state.banks[0][..7].copy_from_slice(&[
                    (x >> 4) as u8,
                    (y >> 4) as u8,
                    (z >> 4) as u8,
                    (temperature >> 8 << 4) as u8,
                    low(x) << 4 | low(y),
                    low(z),
                    temperature as u8,
                ]);
            }
            SensorModel::Neotrellis => {}
        }
    }

    fn measure_motion(&self, state: &mut State) {
        let value = |i: usize| self.values[i].get();
        let range = |register: u8| i32::from(register >> 1 & 3);
        let accel_scale = f64::from(16_384 >> range(state.banks[2][0x14]));
        let gyro_scale = 131.072 / f64::from(1 << range(state.banks[2][0x01]));
        let is_awake = state.banks[0][0x06] & 0x40 == 0;
        let mut raw = [0_i16; 7];
        if is_awake {
            for axis in 0..3 {
                raw[axis] = (value(axis) * accel_scale) as i16;
                raw[3 + axis] = (value(3 + axis) * gyro_scale) as i16;
            }
            raw[6] = ((value(9) - 21.0) * 333.87) as i16;
        }
        for (i, number) in raw.into_iter().enumerate() {
            let at = 0x2d + 2 * i;
            state.banks[0][at..at + 2].copy_from_slice(&number.to_be_bytes());
        }
        // The compass is a chip of its own. The first one copies its registers.
        let mut copied = [0; 9];
        if state.banks[3][0x05] & 0x80 != 0 && state.banks[3][0x04] == 0x10 {
            copied[0] = 1;
            for axis in 0..3 {
                let number = (value(6 + axis) / 0.15) as i16;
                let at = 1 + 2 * axis;
                copied[at..at + 2].copy_from_slice(&number.to_le_bytes());
            }
        }
        state.banks[0][0x3b..0x44].copy_from_slice(&copied);
    }

    fn write(&self, state: &mut State, register: u8, value: u8) {
        let at = usize::from(register);
        let bank = state.bank;
        match (self.model, bank, register) {
            (SensorModel::Mpr121, _, 0x80) => {
                if value == 0x63 {
                    self.reset(state);
                }
            }
            (SensorModel::Icm20948, _, 0x7f) => state.bank = usize::from(value >> 4 & 3),
            (SensorModel::Icm20948, 0, 0x06) if value & 0x80 != 0 => self.reset(state),
            (SensorModel::Icm20948, 3, 0x15) if value & 0x80 != 0 => {
                // Asks the compass for one of its registers.
                let is_identity = state.banks[3][0x14] == 0x01;
                state.banks[3][0x17] = if is_identity { 0x09 } else { 0 };
                state.banks[0][0x17] |= 0x40;
            }
            // Measurements and identification.
            (SensorModel::Icm20948, 0, 0x00 | 0x2d..=0x43) => {}
            (SensorModel::Apds9960, _, 0x92..=0x9c | 0xae | 0xaf | 0xfc..) => {}
            (SensorModel::Dps310, _, 0x0c) if value & 0x0f == 0x09 => self.reset(state),
            (SensorModel::Dps310, _, 0x00..=0x05 | 0x0d | 0x10..=0x21) => {}
            _ => state.banks[bank][at] = value,
        }
    }

    fn read(&self, state: &mut State, register: u8) -> u8 {
        if self.model == SensorModel::Apds9960 && register >= 0xfc {
            return state.queue.pop_front().unwrap_or(0);
        }
        state.banks[state.bank][usize::from(register)]
    }

    /// The NeoTrellis has a microcontroller of its own, with numbered functions.
    fn grid(&self, state: &mut State, tx: &[u8], rx: &mut [u8]) {
        if let [module, function, data @ ..] = tx {
            state.selected = *function;
            state.bank = usize::from(*module == 0x10);
            match (module, function, data) {
                (0x00, 0x7f, _) => self.reset(state),
                (0x10, 0x01, [key, change]) => {
                    let (row, column) = (key / 8, key % 8);
                    if let (0..4, 0..4) = (row, column) {
                        let edges = &mut state.edges[usize::from(4 * row + column)];
                        let which = change >> 1 & 15;
                        *edges = if change & 1 == 1 {
                            *edges | which
                        } else {
                            *edges & !which
                        };
                    }
                }
                (0x0e, 0x04, [high, low, colors @ ..]) => {
                    let start = usize::from(u16::from_be_bytes([*high, *low]));
                    let targets = state.colors.iter_mut().skip(start);
                    targets.zip(colors).for_each(|(to, from)| *to = *from);
                }
                (0x0e, 0x05, _) => {
                    for (i, color) in state.colors.chunks(3).enumerate() {
                        self.lights.set(i, [color[1], color[0], color[2]]);
                    }
                }
                _ => {}
            }
        }
        for value in rx {
            *value = match (state.bank, state.selected) {
                (1, 0x04) => state.queue.len() as u8,
                (1, 0x10) => state.queue.pop_front().unwrap_or(0xff),
                (0, 0x01) => 0x55,
                _ => 0,
            };
        }
    }
}

/// c0 = 0, c1 = -256, c00 = 75000 and c10 = 50000; all others are 0.
const DPS310_COEFFICIENTS: [u8; 8] = [0x00, 0x0f, 0x00, 0x12, 0x4f, 0x80, 0xc3, 0x50];

/// The keys are wired as 4 rows of a matrix with 8 columns.
fn matrix_key(index: usize) -> u8 {
    (index / 4 * 8 + index % 4) as u8
}

impl I2cDevice for Sensor {
    fn transfer(&self, tx: &[u8], rx: &mut [u8]) -> bool {
        let mut state = self.state();
        let state = &mut *state;
        if self.model == SensorModel::Neotrellis {
            self.grid(state, tx, rx);
            return true;
        }
        if self.model == SensorModel::Tlv493d {
            // It has no register numbers. Every transfer starts at the first one, and
            // what is written are settings that change nothing here.
            state.selected = 0;
        } else if let Some((&register, data)) = tx.split_first() {
            state.selected = register;
            for &value in data {
                self.write(state, state.selected, value);
                state.selected = state.selected.wrapping_add(1);
            }
        }
        if rx.is_empty() {
            return true;
        }
        self.measure(state);
        let from_queue = self.model == SensorModel::Apds9960 && state.selected >= 0xfc;
        for value in rx {
            *value = self.read(state, state.selected);
            state.selected = match state.selected {
                0xfc.. if from_queue => 0xfc,
                at => at.wrapping_add(1),
            };
        }
        // Drivers look at one reading of each batch. The hand is gone after the second.
        if from_queue && state.queue.len() < 4 * PHASES[1] {
            state.queue.clear();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read<const N: usize>(sensor: &Sensor, register: u8) -> [u8; N] {
        let mut bytes = [0; N];
        assert!(sensor.transfer(&[register], &mut bytes));
        bytes
    }

    #[test]
    fn touch_pads_are_only_measured_once_switched_on() {
        let sensor = Sensor::new(SensorModel::Mpr121);
        sensor.set(3, 1.0);
        sensor.set(11, 1.0);
        assert_eq!(read(&sensor, 0), [0, 0]);
        sensor.transfer(&[0x5e, 0x8f], &mut []);
        assert_eq!(read(&sensor, 0), [0x08, 0x08]);
        sensor.set(3, 0.0);
        assert_eq!(read(&sensor, 0), [0x00, 0x08]);
        sensor.transfer(&[0x80, 0x63], &mut []);
        assert_eq!(read(&sensor, 0x5d), [0x24]);
        assert_eq!(read(&sensor, 0), [0, 0]);
    }

    #[test]
    fn keys_report_the_edges_that_were_asked_for() {
        let sensor = Sensor::new(SensorModel::Neotrellis);
        let count = |sensor: &Sensor| {
            let mut count = [0];
            sensor.transfer(&[0x10, 0x04], &mut count);
            count[0]
        };
        sensor.set(5, 1.0);
        assert_eq!(count(&sensor), 0);
        sensor.set(5, 0.0);
        // Key 5 is number 9 in the matrix. Only presses count.
        sensor.transfer(&[0x10, 0x01, 9, 0b1_0001], &mut []);
        sensor.set(5, 1.0);
        sensor.set(5, 0.0);
        assert_eq!(count(&sensor), 1);
        let mut events = [0; 2];
        sensor.transfer(&[0x10, 0x10], &mut events);
        assert_eq!(events, [9 << 2 | 3, 0xff]);

        sensor.transfer(&[0x0e, 0x04, 0, 3, 10, 20, 30], &mut []);
        assert_eq!(sensor.lights.lit(), 0);
        sensor.transfer(&[0x0e, 0x05], &mut []);
        assert_eq!(sensor.lights.colors().nth(1), Some([20, 10, 30]));
    }

    #[test]
    fn every_sensor_starts_within_its_range() {
        for model in SensorModel::ALL {
            for (name, _, start) in inputs(model) {
                assert!((0.0..=1.0).contains(&start), "{model:?} {name}");
            }
        }
    }
}
