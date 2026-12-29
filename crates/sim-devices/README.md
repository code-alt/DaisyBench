# sim-devices

The parts around the microcontroller: controls, sensors, LEDs, displays, chips that add pins,
and generic I2C and SPI parts.

## Commands (PowerShell, from the repository root)

```powershell
cargo build -p sim-devices
cargo test -p sim-devices
```

## Parts

`Workbench::new(&board, io)` sets up a validated board. `step` advances it, about
a millisecond at a time: controls become voltages by way of the circuit in
`board-core`, and pin outputs become LED currents. Its `Panel` can be shared with
other threads and never locks.

| Part | Control | Value |
| --- | --- | --- |
| Potentiometer, expression pedal | `RV1` | 0 to 1; pots start at 0.5, pedals at 0 |
| CV source, output of a generic part | `CV1`, `U2.OUT` | 0 to 1 within its voltage range; starts at 0 V |
| Light or force sensor | `RS1` | 0 in the dark or untouched, 1 in bright light or pressed hard |
| Joystick | `JOY1.x`, `JOY1.y`, `JOY1.switch` | 0 to 1; the switch is pressed at 0.5 or more |
| Button, gate | `SW1`, `GATE1` | pressed or high at 0.5 or more |
| Toggle switch | `SW1` | 0 for `a`, 1 for `b`; one with 3 positions is off at 0.5 |
| MPR121, NeoTrellis | `S1.0`, `S1.1` … | touched at 0.5 or more |
| ICM-20948 | `S1.accel_x`, `gyro_x`, `mag_x` …, `temperature` | 0 to 1 within ±4 g, ±500 °/s, ±100 µT and -40 to 85 °C |
| APDS-9960 | `S1.proximity`, `clear`, `red`, `green`, `blue`, `up`, `down` | 0 to 1 within 0 to 255, or 0 to 4096 for colours; a gesture starts at 0.5 |
| DPS310 | `S1.pressure`, `temperature` | 0 to 1 within 300 to 1200 hPa and -40 to 85 °C |
| TLV493D | `S1.x`, `y`, `z`, `temperature` | 0 to 1 within ±130 mT and -40 to 85 °C |
| Encoder | `ENC1` | detents turned clockwise |
| Encoder switch | `ENC1.switch` | pressed at 0.5 or more |

Contacts bounce for the part's `bounce_ms`, with the same pattern in every run. As
with a real encoder, bounce can occasionally make firmware count a detent
twice; set `bounce_ms` to 0 to avoid that.

LED currents are averaged over PWM cycles. OLED displays ignore scrolling commands, and
LCDs do not draw characters of one's own.

The chips in `logic.rs` react to the pins of the firmware at once, as it talks to them much
faster than once per step. `tests/drivers.rs` runs libDaisy's drivers against the sensors and
chips; the SSD1327 only has a unit test.

## Automation

`Automation` moves controls along curves. In JSON, by control name:

```json
{
  "RV1": { "ramp": { "from": 0, "to": 1, "start": 0.5, "duration": 2 } },
  "EXP1": { "lfo": { "waveform": "sine", "hz": 0.5, "from": 0.2, "to": 0.8 } },
  "SW1": { "steps": { "values": [0, 1], "every": 0.25, "repeat": true } },
  "RV2": { "points": [[0, 0], [1, 0.7], [3, 0.1]] },
  "RV3": { "hold": 0.3 }
}
```

Times are in seconds. Waveforms are `sine`, `triangle`, `saw` and `square`.
