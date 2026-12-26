# sim-devices

The parts around the microcontroller: knobs, pedals, control voltages, buttons,
encoders, LEDs, displays, and generic I2C and SPI parts.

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
| Button | `SW1` | pressed at 0.5 or more |
| Encoder | `ENC1` | detents turned clockwise |
| Encoder switch | `ENC1.switch` | pressed at 0.5 or more |

Contacts bounce for the part's `bounce_ms`, with the same pattern in every run. As
with a real encoder, bounce can occasionally make firmware count a detent
twice; set `bounce_ms` to 0 to avoid that.

LED currents are averaged over PWM cycles. The SSD1306 model understands all
addressing modes over I2C and SPI; scrolling commands are ignored.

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
