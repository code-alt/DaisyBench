# DaisyBench for AI agents

DaisyBench runs C++ firmware for the Electrosmith Daisy Seed on a simulated board,
on this Windows PC and without hardware. You can design the circuit
(`board.json`), write the firmware (`main.cpp`), and check both from the command
line. Everything below works without a person at the screen.

## Find the tools

In a download, `daisybench-test.exe` and the others are next to this file, and there
is nothing to install or build. In a copy of the source code, build them once; they
are then in `target\release`:

```powershell
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"   # if cargo is not found
cargo build --release --workspace
```

Each has `--help`. With `--json` they
print one JSON object, also when something goes wrong. Exit status: 0 is fine, 1
means that the board or firmware has a problem, 2 that nothing could be run.

## Make something

1. `daisybench-test new C:\path\to\my-synth` starts a project: a volume knob that
   works. `--starter` chooses another beginning: `bare` (only the Daisy), `tone`, `synth`,
   `delay`, `drums`, `looper`, `touch`, and `pod`, `pod-bare` and `pod-synth` for a Daisy Pod,
   which is then wired up already. `touch` has a sensor on I2C. Projects can be anywhere.
2. Edit `board.json`, then run `board-check check board.json --json` until it
   passes. Each violation says which pins and nets are concerned.
3. Edit `main.cpp` and `tests.json`, then run `daisybench-test <project> --json`.
   Compiler errors are listed under `diagnostics`, with file and line. A crash is
   reported with its line, too.
4. See what the firmware did with `daisybench-test inspect <project> --json`: levels
   and pitch, displays, LED currents, voltages, pins, printed text, MIDI sent and files
   on the SD card.

   ```powershell
   daisybench-test inspect <project> --set RV1=0.8 --input sine:220 --seconds 2 --json
   daisybench-test inspect <project> --midi "0.1 90 3c 64" --save out --json
   daisybench-test inspect <project> --test "part of a test's name" --json
   ```

   `--save` writes the sound as a WAV file, each display as a PNG and the files on the
   SD card.
5. Look at the board as the user will see it. This opens the window for a few
   seconds, without sound:

   ```powershell
   daisybench <project> --screenshot board.png | Out-String
   ```

   In PowerShell, the `| Out-String` makes it wait for the picture.
6. Build it for the real Daisy, without needing one. This shows whether it compiles
   there, too, and how much of the memory it fills:

   ```powershell
   daisybench-flash build <project> --json
   ```

If the user has the window open, it picks up saved source files and boards by
itself.

## Where to look things up

| Question | Answer |
| --- | --- |
| Parts, their pins and parameters | `schemas\board.schema.json` |
| What the board rules mean | `crates\board-core\README.md` |
| Pins of the Daisy Seed, and what each can do | `board-check pinout` |
| Test signals and checks | `crates\audio-loopback\README.md`, `schemas\tests.schema.json` |
| Names and values of controls, automation | `crates\sim-devices\README.md` |
| What is simulated and what is not | `firmware\README.md` |
| SD card; reverb and filters under the LGPL | `firmware\README.md` |
| Real Daisy: building, sending, large programs | `crates\daisy-link\README.md` |
| libDaisy and DaisySP | `firmware\third_party` (headers; do not edit) |

## Things that are easy to get wrong

- Board: connect both `U1.AGND` and `U1.DGND` to ground and give `U1.VIN` a supply.
  Pots go to `U1.3V3A`. Signals must stay within 0 to 3.3 V, buttons and encoders
  need a pull-up, LEDs a resistor.
- List every pin the firmware uses under `mcu.pins`, with the same mode and pull as
  in the code. A difference fails every test.
- `placement` is the centre of a part, on a grid of 2.54 mm, with y pointing down.
  Without it, the window lines parts up below the module, which works but looks
  untidy. For a tidy board, put the module (14 wide, 21 high) at 20, 15 and each
  part beside the pins it is wired to: analog inputs are on the right, digital pins
  and audio on the left. Check with a screenshot.
- The audio callback must not allocate, print, wait, lock or use I2C and SPI. Draw
  on displays and read I2C sensors in the main loop. Share data with `std::atomic`.
- Do not set up `DSY_SDRAM_BSS` variables with constructors; call an init function
  after `hw.Init()`.
- On a Daisy Pod, use `DaisyPod` from `daisy_pod.h`, and leave the wiring in `board.json` as it
  is. Call `hw.encoder.Increment()` where the encoder is read, or steps get lost.
- Multiplexers, shift registers and character displays only answer if their data and clock
  pins are wired straight to the Daisy.
- Smooth knob values, or the sound crackles when they move.
- The project's folder `sdcard` is the SD card. It uses D1 to D6, so wire nothing to these.
  Close files after writing. Tests work on a copy of the folder. Every `FIL`,
  `FatFSInterface` and buffer for it has to be global or `static`: on a Daisy, the card
  does not reach local variables, and tests fail for that.
- The firmware needs `System::Delay(1)` or similar in its main loop.
- The PC is much faster than the Daisy. Passing tests do not show that the firmware
  is fast enough there, or that it fits; `daisybench-flash build` tells the latter.
- In a copy of the source code, `daisybench-flash` needs `scripts\daisy-kit.ps1` to have
  run once.

## Ask first

- `daisybench-live`, and `daisybench` without `--silent` or `--screenshot`, play
  through the user's speakers and can send MIDI to real instruments. Unless asked,
  use `daisybench-test`, or `daisybench-live` with `--output off`.
- `daisybench-flash send`, `blink`, `bootloader` and `make program-dfu` replace the
  program on a real Daisy, and `driver` changes Windows. `save` keeps a copy of what is
  on it. Somebody has to press the buttons on the board; `--wait <seconds>` gives them
  time.

## Working on DaisyBench itself

- The README in each folder of `crates` explains its code.
- Before you finish: `cargo fmt --all`,
  `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.
  The ignored tests need virtual audio and MIDI devices, or administrator rights.
- No allocation, locks or waiting on the audio thread;
  `crates\audio-loopback\tests\realtime_safety.rs` checks this.
- After changing a file format, write its schema again. In PowerShell 5, `>` writes
  UTF-16, so go through `cmd`:

  ```powershell
  cmd /c "target\release\board-check schema > schemas\board.schema.json"
  cmd /c "target\release\daisybench-test schema tests > schemas\tests.schema.json"
  cmd /c "target\release\daisybench-test schema project > schemas\daisybench.schema.json"
  ```
