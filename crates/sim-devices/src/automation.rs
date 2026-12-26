//! Controls that move by themselves, identically in every run.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::Deserialize;

use crate::workbench::Panel;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Waveform {
    #[default]
    Sine,
    Triangle,
    /// Rises steadily, then drops.
    Saw,
    Square,
}

/// How a control moves over time. Times are in seconds.
///
/// Values are positions from 0 to 1 for knobs and CV, detents for encoders, and
/// pressed (0.5 or more) or released for buttons.
#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Curve {
    Hold(f64),
    /// Moves from one value to another and stays there.
    Ramp {
        from: f64,
        to: f64,
        #[serde(default)]
        start: f64,
        duration: f64,
    },
    /// Swings between two values, starting at `from` for every waveform.
    Lfo {
        #[serde(default)]
        waveform: Waveform,
        hz: f64,
        #[serde(default)]
        from: f64,
        #[serde(default = "one")]
        to: f64,
        /// Head start, in cycles.
        #[serde(default)]
        phase: f64,
    },
    /// Jumps through a list of values.
    Steps {
        values: Vec<f64>,
        /// Length of each step.
        every: f64,
        /// Start over at the end instead of holding the last value.
        #[serde(default)]
        repeat: bool,
    },
    /// Straight lines between `[time, value]` pairs, in order of time.
    Points(Vec<[f64; 2]>),
}

fn one() -> f64 {
    1.0
}

impl Curve {
    pub fn at(&self, time: f64) -> f64 {
        let between = |from: f64, to: f64, t: f64| from + (to - from) * t.clamp(0.0, 1.0);
        match self {
            Curve::Hold(value) => *value,
            Curve::Ramp {
                from,
                to,
                start,
                duration,
            } => {
                if time >= start + duration {
                    *to
                } else {
                    between(*from, *to, (time - start) / duration)
                }
            }
            Curve::Lfo {
                waveform,
                hz,
                from,
                to,
                phase,
            } => {
                let cycle = (time * hz + phase).rem_euclid(1.0);
                let height = match waveform {
                    Waveform::Sine => 0.5 - 0.5 * (std::f64::consts::TAU * cycle).cos(),
                    Waveform::Triangle => 1.0 - (2.0 * cycle - 1.0).abs(),
                    Waveform::Saw => cycle,
                    Waveform::Square => f64::from(u8::from(cycle >= 0.5)),
                };
                between(*from, *to, height)
            }
            Curve::Steps {
                values,
                every,
                repeat,
            } => {
                let Some(last) = values.len().checked_sub(1) else {
                    return 0.0;
                };
                // Steps begin on exact multiples of `every` despite rounding.
                let step = (time / every + 1e-9).max(0.0) as usize;
                values[if *repeat {
                    step % values.len()
                } else {
                    step.min(last)
                }]
            }
            Curve::Points(points) => {
                let next = points.partition_point(|p| p[0] <= time);
                match (
                    next.checked_sub(1).map(|i| points[i]),
                    points.get(next).copied(),
                ) {
                    (Some([t0, v0]), Some([t1, v1])) => between(v0, v1, (time - t0) / (t1 - t0)),
                    (Some([_, value]), None) | (None, Some([_, value])) => value,
                    (None, None) => 0.0,
                }
            }
        }
    }

    /// Explains what is wrong with the numbers, if anything is.
    fn problem(&self) -> Option<&'static str> {
        let positive = |x: f64| x.is_finite() && x > 0.0;
        match self {
            Curve::Steps { values, .. } if values.is_empty() => Some("has no steps"),
            Curve::Steps { every, .. } if !positive(*every) => Some("needs a step length above 0"),
            Curve::Points(points) if points.is_empty() => Some("has no points"),
            Curve::Points(points) if !points.is_sorted_by_key(|p| p[0]) => {
                Some("has points out of order")
            }
            Curve::Lfo { hz, .. } if !positive(*hz) => Some("needs a frequency above 0"),
            Curve::Ramp { duration, .. } if !positive(*duration) => {
                Some("needs a duration above 0")
            }
            _ => None,
        }
    }
}

#[derive(Debug, PartialEq, thiserror::Error)]
pub enum UnknownControl {
    #[error("the board has no control called {name}; it has {available}")]
    Name { name: String, available: String },
    #[error("the curve for {name} {problem}")]
    Curve { name: String, problem: &'static str },
}

/// Curves tied to the controls of one board.
#[derive(Debug, Clone, Default)]
pub struct Automation {
    lanes: Vec<(usize, Curve)>,
}

impl Automation {
    pub fn new(curves: &BTreeMap<String, Curve>, panel: &Panel) -> Result<Self, UnknownControl> {
        let lanes = curves.iter().map(|(name, curve)| {
            if let Some(problem) = curve.problem() {
                return Err(UnknownControl::Curve {
                    name: name.clone(),
                    problem,
                });
            }
            Ok((panel.find(name)?, curve.clone()))
        });
        Ok(Self {
            lanes: lanes.collect::<Result<_, _>>()?,
        })
    }

    /// Moves every automated control to where it should be at `time` seconds.
    pub fn apply(&self, panel: &Panel, time: f64) {
        for (control, curve) in &self.lanes {
            panel.set(*control, curve.at(time));
        }
    }

    pub fn is_empty(&self) -> bool {
        self.lanes.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn curve(json: &str) -> Curve {
        serde_json::from_str(json).unwrap()
    }

    fn assert_values(curve: &Curve, expected: &[(f64, f64)]) {
        for &(time, value) in expected {
            let actual = curve.at(time);
            assert!(
                (actual - value).abs() < 1e-9,
                "{curve:?} at {time}: {actual}, not {value}"
            );
        }
    }

    #[test]
    fn ramps_hold_their_ends() {
        let ramp = curve(r#"{"ramp": {"from": 0.2, "to": 0.8, "start": 1, "duration": 2}}"#);
        assert_values(
            &ramp,
            &[(0.0, 0.2), (1.0, 0.2), (2.0, 0.5), (3.0, 0.8), (9.0, 0.8)],
        );
    }

    #[test]
    fn oscillators_start_low() {
        let lfo = |waveform: &str| {
            curve(&format!(
                r#"{{"lfo": {{"waveform": "{waveform}", "hz": 2}}}}"#
            ))
        };
        assert_values(
            &lfo("sine"),
            &[(0.0, 0.0), (0.125, 0.5), (0.25, 1.0), (0.5, 0.0)],
        );
        assert_values(
            &lfo("triangle"),
            &[(0.0, 0.0), (0.125, 0.5), (0.25, 1.0), (0.375, 0.5)],
        );
        assert_values(
            &lfo("saw"),
            &[(0.0, 0.0), (0.25, 0.5), (0.375, 0.75), (0.5, 0.0)],
        );
        assert_values(
            &lfo("square"),
            &[(0.0, 0.0), (0.2, 0.0), (0.3, 1.0), (0.6, 0.0)],
        );
        let shifted = curve(r#"{"lfo": {"hz": 1, "from": 1, "to": 0.5, "phase": 0.5}}"#);
        assert_values(&shifted, &[(0.0, 0.5), (0.5, 1.0)]);
    }

    #[test]
    fn steps_hold_or_repeat() {
        let once = curve(r#"{"steps": {"values": [0, 1, 0.5], "every": 0.1}}"#);
        assert_values(&once, &[(0.0, 0.0), (0.1, 1.0), (0.29, 0.5), (5.0, 0.5)]);
        let again = curve(r#"{"steps": {"values": [0, 1], "every": 0.1, "repeat": true}}"#);
        assert_values(&again, &[(0.3, 1.0), (0.4, 0.0), (0.7, 1.0)]);
    }

    #[test]
    fn points_are_joined_by_lines() {
        let points = curve(r#"{"points": [[1, 0], [2, 1], [2, 0.5], [4, 0]]}"#);
        assert_values(
            &points,
            &[(0.0, 0.0), (1.5, 0.5), (2.0, 0.5), (3.0, 0.25), (9.0, 0.0)],
        );
        assert_values(&curve(r#"{"hold": 0.3}"#), &[(0.0, 0.3), (7.0, 0.3)]);
    }

    #[test]
    fn misspelt_settings_are_rejected() {
        for json in [
            r#"{"lfo": {"hertz": 1}}"#,
            r#"{"wobble": 1}"#,
            r#"{"lfo": {"hz": 1, "min": 0}}"#,
        ] {
            assert!(serde_json::from_str::<Curve>(json).is_err(), "{json}");
        }
    }

    #[test]
    fn unusable_numbers_are_explained() {
        for json in [
            r#"{"steps": {"values": [], "every": 1}}"#,
            r#"{"steps": {"values": [1], "every": 0}}"#,
            r#"{"points": []}"#,
            r#"{"points": [[2, 0], [1, 0]]}"#,
            r#"{"lfo": {"hz": 0}}"#,
            r#"{"ramp": {"from": 0, "to": 1, "duration": 0}}"#,
        ] {
            assert!(curve(json).problem().is_some(), "{json}");
        }
    }
}
