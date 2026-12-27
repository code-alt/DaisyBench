# Firmware for a Daisy Seed

This project is developed on DaisyBench, a virtual workbench that runs the
firmware and a simulated board on this PC, without hardware. DaisyBench is in
`PATH_OF_DAISYBENCH`

Read `AGENTS.md` in that folder first; it is the full guide. (`%USERPROFILE%` is
`$env:USERPROFILE` in PowerShell. The path is corrected when this project is opened in
DaisyBench on another PC.)

| File | Contents |
| --- | --- |
| `main.cpp` | the firmware, for libDaisy and DaisySP; more `.cpp` files can be added |
| `board.json` | the parts and their wiring |
| `tests.json` | test signals and what has to come out |
| `daisybench.json` | names the board; can add include folders and defines |
| `Makefile` | builds for the real Daisy; list new `.cpp` files here |

## Check your work

The tools are in the DaisyBench folder or, if it is a copy of the source code, in its
`target\release`; `cargo build --release --workspace` makes them there. From this
folder:

```text
board-check check board.json --json
daisybench-test . --json
daisybench-test inspect . --input sine --json
```

None of these makes a sound. The exit status is 0 if everything is fine. Run the
first two after every change, and add a test to `tests.json` for what you add.

## Do not

- allocate memory, print, wait or use I2C and SPI in the audio callback
- play sound or send MIDI on this PC, or flash a Daisy (`make program-dfu`),
  unless you were asked to
