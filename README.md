# DaisyBench

A desktop workbench for Electrosmith Daisy Seed projects. Describe a circuit,
have it checked for wiring mistakes, then run the same C++ firmware on your PC
that you would flash to the board, with live audio and MIDI.

## Status

| Phase | Contents | State |
| --- | --- | --- |
| 1 | `board-core`: board format, Daisy Seed pin map, KiCad import, electrical rule checker | Done |
| 2 | `mcu-runtime`, `sim-devices`: libDaisy desktop shim, C ABI, hot reload, demo firmware, headless test harness | Not started |
| 3 | `audio-loopback`: real-time audio and MIDI through `cpal` and `midir` | Not started |
| 4 | `daisybench`: breadboard editor, scope, FFT and OLED preview | Not started |

## Set up (Windows 10 or 11)

1. Install Visual Studio or its Build Tools with the "Desktop development with
   C++" workload. Rust uses its linker, and phase 2 will use its compiler.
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
```

## Layout

```text
boards/              example boards (board.json files)
schemas/             JSON Schema for board.json, for editor completion
crates/board-core/   phase 1; see its README for the format and the rules
```

Every directory in `crates/` is a workspace member automatically.
