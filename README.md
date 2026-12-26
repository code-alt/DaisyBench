# DaisyBench

A desktop workbench for Electrosmith Daisy Seed projects. Describe a circuit,
have it checked for wiring mistakes, then run the same C++ firmware on your PC
that you would flash to the board, with live audio and MIDI.

## Status

| Phase | Contents | State |
| --- | --- | --- |
| 1 | `board-core`: board format, Daisy Seed pin map, KiCad import, electrical rule checker | Done |
| 2 | `mcu-runtime`, `sim-devices`, `audio-loopback`: libDaisy desktop shim, C ABI, hot reload, demo firmware, headless test harness | Done |
| 3 | `audio-loopback`: real-time audio and MIDI through `cpal` and `midir` | Done |
| 4 | `daisybench`: breadboard editor, scope, FFT and OLED preview | Not started |

## Set up (Windows 10 or 11)

1. Install Visual Studio or its Build Tools with the "Desktop development with
   C++" workload. Rust uses its linker, and your firmware is built with its
   compiler.
2. Install Rust from <https://rustup.rs>. Open a new terminal afterwards so that
   `cargo` is on the `PATH`. The right toolchain is chosen by
   `rust-toolchain.toml`.

## Build, test and run

```powershell
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings

# Check the demo board
cargo run -p board-core --bin board-check -- check boards\expression_delay.json

# Compile the demo firmware and run its audio tests
cargo run --release -p audio-loopback --bin daisybench-test -- firmware\expression_delay

# Play the demo live, with a test tone as its input
cargo run --release -p audio-loopback --bin daisybench-live -- firmware\expression_delay --input sine
```

## Layout

```text
boards/              example boards (board.json files)
schemas/             JSON Schema for board.json, for editor completion
firmware/            demo firmware, libDaisy desktop shim and vendored libraries
crates/board-core/   board format, circuit model and electrical rules
crates/mcu-runtime/  compiles, runs and hot-swaps firmware
crates/sim-devices/  knobs, buttons, LEDs, displays and automation
crates/audio-loopback/  test signals, live audio and MIDI; daisybench-test and daisybench-live
```

Each folder has a README of its own.

Every directory in `crates/` is a workspace member automatically.
