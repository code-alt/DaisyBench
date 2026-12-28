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
| `sdcard` | what is on the SD card, if the firmware uses one |
| `Makefile` | how it is built for the real Daisy; finds `.cpp` files here and one folder below |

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

This builds it for the real Daisy, without needing one, and shows whether it fits:

```text
daisybench-flash build . --json
```

## Do not

- allocate memory, print, wait or use I2C, SPI and the SD card in the audio callback
- use local variables with the SD card (`FIL`, `FatFSInterface`, buffers); make them global
- play sound or send MIDI on this PC, or write to a real Daisy
  (`daisybench-flash send`), unless you were asked to
