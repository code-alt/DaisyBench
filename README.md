# DaisyBench

A desktop workbench for Electrosmith Daisy Seed projects. Draw a circuit, have it
checked for wiring mistakes, then run the same C++ firmware on your PC that you
would flash to the board, with live audio and MIDI.

![The demo running in the workbench](docs/workbench.png)

## Status

| Phase | Contents | State |
| --- | --- | --- |
| 1 | `board-core`: board format, Daisy Seed pin map, KiCad import, electrical rule checker | Done |
| 2 | `mcu-runtime`, `sim-devices`, `audio-loopback`: libDaisy desktop shim, C ABI, hot reload, demo firmware, headless test harness | Done |
| 3 | `audio-loopback`: real-time audio and MIDI through `cpal` and `midir` | Done |
| 4 | `daisybench`: breadboard editor, scopes, FFT, MIDI keyboard and OLED preview | Done |

## Get it (Windows 10 or 11, 64 bit)

1. Download `DaisyBench-…-windows.zip` from the
   [latest release](https://github.com/code-alt/DaisyBench/releases/latest).
2. Extract it to a folder of yours, such as Documents.
3. Open `daisybench.exe` in it.

There is nothing to install: the C++ compiler for your firmware is included. Windows
may warn about the program because it is not signed; choose More info > Run anyway.

The first time, it opens the demo and plays it through the default output at
-12 dB. The input is off; choose a test tone, a WAV file or a device under
"Audio and MIDI". The [daisybench README](crates/daisybench/README.md) explains
the window.

File > New project starts one of your own, with a working volume knob or with
nothing but the Daisy. The Files tab lists its files and opens them in your
usual programs.

## Let an AI build it

Open this folder, or a project of yours, in an AI coding tool that can run commands
on this PC, and say what you want: "Make a tremolo with a rate knob and a depth
knob, and test it". [AGENTS.md](AGENTS.md) tells it how to design the board, write
the firmware, and check the result without making a sound. New projects get
instructions of their own. Keep the project open in the workbench, and you see and
hear each change as it is saved.

## Build it yourself

1. Install Visual Studio or its Build Tools with the "Desktop development with C++"
   workload. Rust uses its linker, and your firmware is built with its compiler.
2. Install Rust from <https://rustup.rs>, and open a new terminal afterwards. The
   right toolchain is chosen by `rust-toolchain.toml`.

```powershell
# The workbench
cargo run --release -p daisybench

cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings

# Check the demo board
cargo run -p board-core --bin board-check -- check boards\expression_delay.json

# Compile the demo firmware and run its audio tests
cargo run --release -p audio-loopback --bin daisybench-test -- firmware\expression_delay

# Start a project, and see what its firmware does
cargo run --release -p audio-loopback --bin daisybench-test -- new C:\synths\my-delay
cargo run --release -p audio-loopback --bin daisybench-test -- inspect C:\synths\my-delay --input sine

# Play the demo live, with a test tone as its input
cargo run --release -p audio-loopback --bin daisybench-live -- firmware\expression_delay --input sine
```

## Put it on a real Daisy

`make` in a project's folder builds a `.bin` for the Daisy Seed. The
[firmware README](firmware/README.md#on-real-hardware) tells how to install the
compiler once, and how to send the file to the board.

## Layout

```text
boards/              example boards (board.json files)
schemas/             JSON Schemas for board.json, tests.json and daisybench.json
AGENTS.md            guide for AI coding tools
firmware/            demo firmware, libDaisy desktop shim and vendored libraries
crates/board-core/   board format, circuit model and electrical rules
crates/mcu-runtime/  compiles, runs and hot-swaps firmware
crates/sim-devices/  knobs, buttons, LEDs, displays and automation
crates/audio-loopback/  test signals, live audio and MIDI; daisybench-test and daisybench-live
crates/daisybench/   the window
scripts/package.ps1  makes the download, with a compiler in it
```

Each folder has a README of its own.

Every directory in `crates/` is a workspace member automatically.

To publish a new version, change it in `Cargo.toml` and push a tag such as `v0.2.0`.
GitHub then tests it, builds the download and adds it to the releases.

## License

[MIT](LICENSE). The parts of libDaisy and DaisySP in `firmware/third_party` are also
under the MIT license, with their own copyright notices. Downloads include
[LLVM-MinGW](https://github.com/mstorsjo/llvm-mingw), with its licenses in `compiler`.
