# DaisyBench

A desktop workbench for Electrosmith Daisy Seed projects. Draw a circuit, have it
checked for wiring mistakes, then run the same C++ firmware on your PC that you
will put on the board, with live audio and MIDI. One button sends it to a real Daisy
Seed.

![The demo running in the workbench](docs/workbench.png)

## Status

| Phase | Contents | State |
| --- | --- | --- |
| 1 | `board-core`: board format, Daisy Seed pin map, KiCad import, electrical rule checker | Done |
| 2 | `mcu-runtime`, `sim-devices`, `audio-loopback`: libDaisy desktop shim, C ABI, hot reload, demo firmware, headless test harness | Done |
| 3 | `audio-loopback`: real-time audio and MIDI through `cpal` and `midir` | Done |
| 4 | `daisybench`: breadboard editor, scopes, FFT, MIDI keyboard and OLED preview | Done |
| 5 | `daisy-link`: builds for the real Daisy and sends it over USB; code editor in the window | Done |

## Get it (Windows 10 or 11, 64 bit)

1. Download `DaisyBench-…-windows.zip` from the
   [latest release](https://github.com/code-alt/DaisyBench/releases/latest).
2. Extract it to a folder of yours, such as Documents.
3. Open `daisybench.exe` in it.

There is nothing else to install: the compilers and libraries are included. Windows
may warn about the program because it is not signed; choose More info > Run anyway.

The first time, it opens the demo and plays it through the default output at
-12 dB. The input is off; choose a test tone, a WAV file or a device under
"Audio and MIDI". The [daisybench README](crates/daisybench/README.md) explains
the window.

File > New project starts one of your own: for a Seed or a Daisy Pod, with a working volume
knob, a tone, synth, delay, drum machine or looper to change to your liking, or with
nothing but the Daisy. The Code tab has its program. Edit it right there, or in your own editor;
each time you save, the new version plays.

## Put it on a real Daisy

1. Connect the Daisy Seed by USB, and click "Send to Daisy".
2. When DaisyBench asks for it, hold BOOT on the board, press and release RESET, then
   release BOOT.
3. The first time, click "Install USB driver" and allow it.

![A new project's code, and the Daisy tab after sending it](docs/code.png)

The program is built, written, checked and started, and stays there without the
computer. The Daisy tab on the right shows how full the memory is, and has the rest: a
blink test, saving and restoring what is on the board, and Electrosmith's bootloader for
large programs. What the program prints appears in the Log.

On the command line, `daisybench-flash send <project>` does the same; see the
[daisy-link README](crates/daisy-link/README.md).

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
3. For "Send to Daisy", run `scripts\daisy-kit.ps1` once. It gets the compiler for the
   Daisy and builds libDaisy and DaisySP.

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
crates/daisy-link/   builds for a real Daisy and sends it; daisybench-flash
crates/daisybench/   the window
scripts/daisy-kit.ps1  gets the compiler and the libraries for a real Daisy
scripts/package.ps1  makes the download, with the compilers in it
```

Each folder has a README of its own.

Every directory in `crates/` is a workspace member automatically.

To publish a new version, change it in `Cargo.toml` and push a tag such as `v0.2.0`.
GitHub then tests it, builds the download and adds it to the releases.

## License

[MIT](LICENSE). The parts of libDaisy and DaisySP in `firmware/third_party` are also
under the MIT license, with their own copyright notices, apart from some of DaisySP's
effects, which are under the LGPL 2.1, and the header of FatFs. Downloads include
[LLVM-MinGW](https://github.com/mstorsjo/llvm-mingw), with its licenses in `compiler`, and
in `daisy` the GNU Arm Embedded Toolchain, xPack's build tools, libDaisy and DaisySP,
with their licenses and where to get the source code of each.
