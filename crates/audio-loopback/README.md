# audio-loopback

Sends test signals through firmware and checks what comes out, without audio
hardware and faster than real time.

## Commands (PowerShell, from the repository root)

```powershell
cargo build -p audio-loopback
cargo test -p audio-loopback

# Run a project's tests
cargo run --release -p audio-loopback --bin daisybench-test -- firmware\expression_delay

# The same for scripts, keeping the audio
cargo run --release -p audio-loopback --bin daisybench-test -- firmware\expression_delay --json --save out

# Process a WAV file
cargo run --release -p audio-loopback --bin daisybench-test -- render firmware\expression_delay --in guitar.wav --out wet.wav --set EXP1=0.5
```

The exit status is 0 if everything passed, 1 if a test failed and 2 if nothing
could be run.

## tests.json

```json
{
  "tests": [
    {
      "name": "echo after 120 ms",
      "input": { "impulse": { "level": 0.4 } },
      "seconds": 0.5,
      "controls": { "EXP1": 0 },
      "automation": { "RV1": { "ramp": { "from": 0, "to": 1, "duration": 1 } } },
      "midi": [{ "at": 0.1, "bytes": [176, 11, 127] }],
      "checks": [
        { "measure": "peak_time", "from": 0.05, "min": 0.119, "max": 0.121 }
      ]
    }
  ]
}
```

Only `name` is required. See [sim-devices](../sim-devices/README.md) for controls
and automation.

- **Inputs:** `"silence"`, `impulse` (`at`, `level`), `sine` (`hz`, `level`,
  `length`), `sweep` (`from_hz`, `to_hz`, `level`, `length`), `noise` (`level`,
  `length`), `wav` (a file name).
- **Measures:** `peak_db`, `rms_db`, `tone_db` (at `hz`), `frequency`,
  `peak_time`, `led_ma` and `lit_pixels` (of the part `name`). `from`, `to` and
  `channel` (`left` or `right`) select what to look at; `min` and `max` are the
  limits.
- `prints` lists text the firmware must print, `sends_midi` messages it must send.

Every test also fails on NaNs, infinities, denormals, clipping, heap use or
waiting in the audio callback, SDRAM variables with constructors, crashes, and
pins that the board and the firmware use differently. `"allow"` can list
`clipping`, `denormals`, `allocation`, `blocking`, `early_sdram` and
`pin_mismatch` to accept some of these.

Six baseline tests that suit any firmware run first: silence, an impulse, sweeps
with all knobs centred, down and up, and noise while every control moves. Turn
them off with `"baseline": false`.
