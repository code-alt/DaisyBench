# audio-loopback

Sends sound through firmware in two ways:

- `daisybench-test` uses test signals and checks what comes out, without audio
  hardware and faster than real time.
- `daisybench-live` uses your audio and MIDI devices, and swaps in new code
  while it plays.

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
could be run. With `--json`, errors are printed as JSON, too, with file and line for
those of the compiler.

## Seeing what the firmware does

`inspect` runs the firmware once, without the window and without a sound, and
prints levels, pitch, LED currents, voltages, pins, printed text, MIDI and what is
on the displays and the SD card:

```powershell
cargo run --release -p audio-loopback --bin daisybench-test -- inspect firmware\expression_delay --set EXP1=1 --input sine:220 --seconds 2

# What one of the tests does, with the sound and pictures of the displays in "out"
cargo run --release -p audio-loopback --bin daisybench-test -- inspect firmware\expression_delay --test "toe down" --save out --json

# Notes for the firmware: seconds, then bytes in hexadecimal
cargo run --release -p audio-loopback --bin daisybench-test -- inspect firmware\expression_delay --midi "0.1 b0 0b 7f"
```

If the project has a folder `sdcard`, every run and every test starts with a copy of it.
`--save` puts what the firmware has made of it into `sdcard-after`.

Voltages are those at the end of the run. Nets that carry audio show their average,
which is 0 V.

`new <folder>` starts a project, the same as File > New project in the window. It
has a working volume knob; `--starter` chooses another beginning, such as `synth`, `drums` or
`pod` (see `--help`). They are in `templates`, each with a board and tests.
`--without tests,guide,completion,makefile,gitignore` leaves out what you name.
`AGENTS.md` and the settings for VS Code get the path of DaisyBench on the PC where
the command runs.

## Live

```powershell
# What can be used
cargo run --release -p audio-loopback --bin daisybench-live -- --list

# A test tone through the demo, to the default output at -12 dB
cargo run --release -p audio-loopback --bin daisybench-live -- firmware\expression_delay --input sine

# A guitar in the first input of an interface, a MIDI keyboard, and a recording
cargo run --release -p audio-loopback --bin daisybench-live -- firmware\expression_delay --output Focusrite --input "Analogue 1" --input-channel 1 --midi-in Keyboard --record take.wav
```

Type `EXP1=0.5` to move a control, `midi 90 3c 64` to send a message, `status`,
`show` or `quit`. Save a source file and the firmware is rebuilt and crossfaded
in. `--help` lists everything.

The live input is off unless you ask for it, because a microphone near a
loudspeaker howls. Use headphones.

### How it works

| Thread | Does | Talks to the audio thread through |
| --- | --- | --- |
| Audio (the output device's) | runs the firmware's callback | |
| Input device | delivers samples | a lock-free ring buffer |
| Parts, every millisecond | knobs, circuit, LEDs, MIDI | atomics and lock-free queues |
| Devices | opens them, and reopens them after a failure or a new sample rate | lock-free queues |
| Builds | compiles and loads firmware | lock-free queues |

The audio thread never allocates, locks or waits; `tests/realtime_safety.rs`
counts its heap use and must find none. Input and output devices run on separate
clocks, so the input is resampled to follow the output, with a correction of at
most 0.5 %. It starts with a short delay, which grows if a device proves to be
irregular. This can cost a few interruptions in the first seconds.

### Good to know

- Windows mixes sound in blocks of about 10 ms. The firmware still sees its own
  block size, but several blocks run in one go, so knobs and MIDI take effect
  every 10 ms or so. The delay through the computer is longer than on a Daisy.
- The load is that of your PC and says nothing about the STM32.
- When the firmware changes its sample rate, the output is reopened, with a short
  gap. Other swaps are seamless.
- Windows programs cannot create MIDI ports. To connect a DAW, install
  [loopMIDI](https://www.tobias-erichsen.de/software/loopmidi.html), create a
  port, and choose it here and in the DAW. If you use it for both directions,
  make two ports, or messages go round in circles.
- ASIO is optional: `--features asio` passes it on to
  [cpal](https://github.com/RustAudio/cpal#compiling-for-asio), which needs LLVM
  to build and downloads the ASIO SDK. This has not been tried.

### Tests with virtual devices

These are skipped by default, as they need other software. Neither makes a sound
or sends anything to an instrument.

```powershell
# A tone through VB-CABLE (https://vb-audio.com/Cable/), set to 48 kHz
cargo test -p audio-loopback --test virtual_cable -- --ignored

# Messages through loopMIDI, with a port called "loopMIDI Port"
cargo test -p audio-loopback --test virtual_midi -- --ignored
```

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

Only `name` is required. For completion in your editor, add a `"$schema"` entry
that points to `schemas/tests.schema.json`. See [sim-devices](../sim-devices/README.md) for controls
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
waiting in the audio callback, SDRAM variables with constructors, crashes, variables
that the SD card cannot reach on a Daisy, and pins that the board and the firmware use
differently. `"allow"` can list
`clipping`, `denormals`, `allocation`, `blocking`, `early_sdram` and
`pin_mismatch` to accept some of these.

Six baseline tests that suit any firmware run first: silence, an impulse, sweeps
with all knobs centred, down and up, and noise while every control moves. Turn
them off with `"baseline": false`.

Firmware without audio is run as well, and its time starts at reset. A test that measures
sound then fails; the others can still look at LEDs, displays, text and MIDI.
