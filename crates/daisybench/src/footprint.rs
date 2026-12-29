//! Where a part's body and pins are, on a grid of 2.54 mm.

use board_core::PartKind;
use board_core::parts::{DisplayBus, JackDirection, PotStyle, SensorModel};
use board_core::schema::Placement;
use eframe::egui::{Pos2, Rect, Vec2, pos2, vec2};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pin {
    pub at: Vec2,
    /// Direction in which a wire leaves.
    pub out: Vec2,
}

/// Positions are relative to the part's placement, which is on the grid like
/// every pin.
#[derive(Debug, Clone, PartialEq)]
pub struct Footprint {
    pub body: Rect,
    /// In the order of [`PartKind::pins`] or the MCU's pads.
    pub pins: Vec<Pin>,
}

const LEFT: Vec2 = vec2(-1.0, 0.0);
const RIGHT: Vec2 = vec2(1.0, 0.0);
const UP: Vec2 = vec2(0.0, -1.0);
const DOWN: Vec2 = vec2(0.0, 1.0);

fn body(half_width: f32, half_height: f32) -> Rect {
    Rect::from_center_size(Pos2::ZERO, 2.0 * vec2(half_width, half_height))
}

fn pin(x: f32, y: f32, out: Vec2) -> Pin {
    Pin {
        at: vec2(x, y),
        out,
    }
}

/// Pins along a horizontal line, two units apart.
fn row(count: usize, y: f32, out: Vec2) -> impl Iterator<Item = Pin> {
    let first = 1.0 - count as f32;
    (0..count).map(move |i| pin(first + 2.0 * i as f32, y, out))
}

impl Footprint {
    pub fn part(part: &PartKind) -> Self {
        match part {
            PartKind::Resistor(_) | PartKind::Capacitor(_) => Self {
                body: body(1.3, 0.55),
                pins: vec![pin(-2.0, 0.0, LEFT), pin(2.0, 0.0, RIGHT)],
            },
            PartKind::Led(_) => Self {
                body: body(1.1, 1.1),
                pins: vec![pin(-2.0, 0.0, LEFT), pin(2.0, 0.0, RIGHT)],
            },
            PartKind::RgbLed(_) => Self {
                body: body(2.5, 2.0),
                pins: [-2.0, -1.0, 1.0, 2.0].map(|x| pin(x, 2.0, DOWN)).into(),
            },
            PartKind::Pushbutton(_) => Self {
                body: body(1.6, 1.6),
                pins: vec![pin(-2.0, 0.0, LEFT), pin(2.0, 0.0, RIGHT)],
            },
            PartKind::Potentiometer(p) if p.style == PotStyle::Slider => Self {
                body: body(2.0, 5.0),
                pins: [-1.0, 0.0, 1.0].map(|x| pin(x, 5.0, DOWN)).into(),
            },
            PartKind::Joystick(_) => Self {
                body: body(5.0, 4.0),
                pins: row(5, 4.0, DOWN).collect(),
            },
            PartKind::ToggleSwitch(_) => Self {
                body: body(3.0, 2.0),
                pins: row(3, 2.0, DOWN).collect(),
            },
            PartKind::Dotstar(_) => Self {
                body: body(7.0, 3.0),
                pins: row(4, -3.0, UP).collect(),
            },
            PartKind::Hd44780(_) => Self {
                body: body(10.0, 4.0),
                pins: row(10, -4.0, UP).collect(),
            },
            PartKind::I2cSensor(p) => {
                let (half_width, half_height) = match p.model {
                    SensorModel::Mpr121 => (6.0, 3.0),
                    SensorModel::Neotrellis => (5.0, 6.0),
                    SensorModel::Icm20948 => (5.0, 8.0),
                    SensorModel::Apds9960 => (5.0, 6.0),
                    SensorModel::Dps310 => (5.0, 3.0),
                    SensorModel::Tlv493d => (5.0, 4.0),
                };
                Self {
                    body: body(half_width, half_height),
                    pins: row(4, -half_height, UP).collect(),
                }
            }
            PartKind::Cd4051(_) | PartKind::Cd4021(_) | PartKind::Hc595(_) => {
                Self::dual_row(part.pins().len(), 5.0)
            }
            PartKind::Mcp23017(_) => Self::dual_row(20, 5.0),
            PartKind::Potentiometer(_) | PartKind::ExpressionPedal(_) => Self {
                body: body(3.0, 3.0),
                pins: row(3, 3.0, DOWN).collect(),
            },
            PartKind::CvSource(_) | PartKind::GateSource(_) | PartKind::ResistiveSensor(_) => {
                Self {
                    body: body(3.0, 3.0),
                    pins: vec![pin(-1.0, 3.0, DOWN), pin(1.0, 3.0, DOWN)],
                }
            }
            PartKind::RotaryEncoder(_) => Self {
                body: body(3.0, 3.0),
                // a and b with the common contact between them, as on the part.
                pins: [-2.0, 0.0, -1.0, 1.0, 2.0]
                    .map(|x| pin(x, 3.0, DOWN))
                    .into(),
            },
            PartKind::Ssd1306(p) => {
                let count = if p.bus == DisplayBus::Spi { 7 } else { 4 };
                Self {
                    body: body(7.0, 5.0),
                    pins: row(count, -5.0, UP).collect(),
                }
            }
            PartKind::I2cDevice(_) => Self {
                body: body(4.0, 2.0),
                pins: row(4, -2.0, UP).collect(),
            },
            PartKind::SpiDevice(_) => Self {
                body: body(6.0, 2.0),
                pins: row(6, -2.0, UP).collect(),
            },
            PartKind::AudioJack(p) => {
                // Signals run from left to right.
                let (x, out) = match p.direction {
                    JackDirection::Input => (2.0, RIGHT),
                    JackDirection::Output => (-2.0, LEFT),
                };
                Self {
                    body: body(2.0, 3.0),
                    pins: [-2.0, 0.0, 2.0].map(|y| pin(x, y, out)).into(),
                }
            }
            PartKind::Generic(p) => Self::dual_row(p.pins.len(), 5.0),
        }
    }

    pub fn mcu(pads: usize) -> Self {
        Self::dual_row(pads, 7.0)
    }

    /// Down the left side and up the right one, like the pads of a chip.
    fn dual_row(count: usize, half_width: f32) -> Self {
        let rows = count.div_ceil(2);
        let top = -((rows / 2) as f32);
        let pins = (0..count).map(|i| {
            if i < rows {
                pin(-half_width, top + i as f32, LEFT)
            } else {
                pin(half_width, top + (2 * rows - 1 - i) as f32, RIGHT)
            }
        });
        let bottom = top + rows.max(1) as f32;
        Self {
            body: Rect::from_min_max(pos2(-half_width, top - 1.0), pos2(half_width, bottom)),
            pins: pins.collect(),
        }
    }

    /// The body on the board.
    pub fn bounds(&self, placement: Placement) -> Rect {
        let corners = [self.body.min, self.body.max];
        let [a, b] = corners.map(|c| place(c.to_vec2(), placement));
        Rect::from_two_pos(a, b)
    }

    /// The pins on the board.
    pub fn placed_pins(&self, placement: Placement) -> impl Iterator<Item = (Pos2, Vec2)> {
        let turns = turns(placement);
        let pins = self.pins.iter();
        pins.map(move |p| (place(p.at, placement), rotate(p.out, turns)))
    }
}

/// Quarter turns clockwise. The editor only knows those.
pub fn turns(placement: Placement) -> u8 {
    ((placement.rotation / 90.0).round().rem_euclid(4.0)) as u8
}

fn rotate(v: Vec2, turns: u8) -> Vec2 {
    match turns {
        0 => v,
        1 => vec2(-v.y, v.x),
        2 => -v,
        _ => vec2(v.y, -v.x),
    }
}

fn place(v: Vec2, placement: Placement) -> Pos2 {
    pos2(placement.x as f32, placement.y as f32) + rotate(v, turns(placement))
}

#[cfg(test)]
mod tests {
    use board_core::parts::{Generic, GenericPin, I2cDevice, Resistor, SpiDevice, Ssd1306};

    use super::*;

    fn all_parts() -> Vec<PartKind> {
        let generic = |count| {
            let pins = (0..count).map(|i| GenericPin {
                name: i.to_string(),
                role: Default::default(),
            });
            PartKind::Generic(Generic {
                description: None,
                pins: pins.collect(),
            })
        };
        let sensors = SensorModel::ALL.map(|model| {
            PartKind::I2cSensor(board_core::parts::I2cSensor {
                model,
                ..Default::default()
            })
        });
        let mut parts = vec![
            PartKind::GateSource(Default::default()),
            PartKind::ResistiveSensor(Default::default()),
            PartKind::Joystick(Default::default()),
            PartKind::ToggleSwitch(Default::default()),
            PartKind::Dotstar(Default::default()),
            PartKind::Hd44780(Default::default()),
            PartKind::Cd4051(Default::default()),
            PartKind::Cd4021(Default::default()),
            PartKind::Hc595(Default::default()),
            PartKind::Mcp23017(Default::default()),
            PartKind::Potentiometer(board_core::parts::Potentiometer {
                style: PotStyle::Slider,
                ..Default::default()
            }),
            PartKind::Resistor(Resistor { ohms: 1.0 }),
            PartKind::Capacitor(board_core::parts::Capacitor { farads: 1.0 }),
            PartKind::Potentiometer(Default::default()),
            PartKind::ExpressionPedal(Default::default()),
            PartKind::CvSource(Default::default()),
            PartKind::Pushbutton(Default::default()),
            PartKind::RotaryEncoder(Default::default()),
            PartKind::Led(Default::default()),
            PartKind::RgbLed(Default::default()),
            PartKind::Ssd1306(Default::default()),
            PartKind::Ssd1306(Ssd1306 {
                bus: DisplayBus::Spi,
                ..Default::default()
            }),
            PartKind::I2cDevice(I2cDevice {
                address: 1,
                min_supply_volts: 3.0,
                max_supply_volts: 3.6,
                onboard_pullup_ohms: None,
            }),
            PartKind::SpiDevice(SpiDevice::default()),
            PartKind::AudioJack(Default::default()),
            generic(0),
            generic(1),
            generic(7),
        ];
        parts.extend(sensors);
        parts
    }

    #[test]
    fn every_pin_has_a_place_of_its_own_on_the_grid() {
        let footprints = all_parts()
            .into_iter()
            .map(|p| (p.pins().len(), Footprint::part(&p)))
            .chain([(40, Footprint::mcu(40))]);
        for (count, footprint) in footprints {
            assert_eq!(footprint.pins.len(), count);
            for (i, pin) in footprint.pins.iter().enumerate() {
                assert_eq!(pin.at, pin.at.round());
                assert!(!footprint.pins[..i].iter().any(|p| p.at == pin.at));
                // Wires lead away from the body.
                let outside = pin.at + 0.1 * pin.out;
                assert!(!footprint.body.shrink(0.05).contains(outside.to_pos2()));
            }
        }
    }

    #[test]
    fn a_chip_counts_down_and_up() {
        let pins = Footprint::mcu(40).pins;
        assert_eq!(pins[0].at, vec2(-7.0, -10.0));
        assert_eq!(pins[19].at, vec2(-7.0, 9.0));
        assert_eq!(pins[20].at, vec2(7.0, 9.0));
        assert_eq!(pins[39].at, vec2(7.0, -10.0));
    }

    #[test]
    fn parts_turn_clockwise() {
        let footprint = Footprint::part(&PartKind::Potentiometer(Default::default()));
        let turned = |rotation| {
            let placement = Placement {
                x: 10.0,
                y: 20.0,
                rotation,
            };
            footprint.placed_pins(placement).next().unwrap()
        };
        assert_eq!(turned(0.0), (pos2(8.0, 23.0), DOWN));
        assert_eq!(turned(90.0), (pos2(7.0, 18.0), LEFT));
        assert_eq!(turned(180.0), (pos2(12.0, 17.0), UP));
        assert_eq!(turned(-90.0), (pos2(13.0, 22.0), RIGHT));
    }
}
