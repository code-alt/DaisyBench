# Firmware

- `expression_delay/`: demo firmware, for the board in `boards/expression_delay.json`.
- `shim/`: the desktop version of libDaisy's hardware layer.
- `third_party/`: hardware-independent parts of libDaisy and DaisySP (MIT).

## Writing firmware

`daisybench-test new <folder>`, or File > New project in the window, starts one. A
project is a folder with C++ source code that includes `daisy_seed.h` and
`daisysp.h` as usual. Two optional files describe it to the workbench:

```jsonc
// daisybench.json; paths are relative to this folder
{
  "board": "../../boards/expression_delay.json",
  "include_dirs": ["lib"],
  "defines": ["MY_OPTION=1"]
}
```

`tests.json` holds the project's audio tests; see
[audio-loopback](../crates/audio-loopback/README.md).

```powershell
daisybench-test firmware\expression_delay
```

The programs are next to `daisybench.exe`, or in `target\release` after `cargo build
--release`. The macro `DAISYBENCH` is defined in the simulation only.

## On real hardware

"Send to Daisy" in the window builds the same source for the Daisy and puts it there.
`daisybench-flash` does so on the command line:

```powershell
daisybench-flash build firmware\expression_delay   # needs no Daisy
daisybench-flash send firmware\expression_delay
```

Everything for that is in the `daisy` folder of downloads. In a copy of the source code,
`scripts\daisy-kit.ps1` makes it. The [daisy-link README](../crates/daisy-link/README.md)
has the details.

The `Makefile` of a project tells how it is built. It also works with
[Electrosmith's toolchain](https://docs.daisy.audio/tutorials/toolchain-windows/), if you
prefer that: `make` writes `build\<name>.bin`, and `make program-dfu` sends it. Set the
environment variables `LIBDAISY_DIR` and `DAISYSP_DIR` to your copies of the libraries,
and use these versions to get what the simulation runs:

| Library | Commit |
| --- | --- |
| [libDaisy](https://github.com/electro-smith/libDaisy) | `d74d16d43e4b3079725552ea9bbabc0114292ce7` |
| [DaisySP](https://github.com/electro-smith/DaisySP) | `2c72eaf9eac5fc0dca1919d65d606da907832618` |

The demo fills 109 of the 128 KB of internal flash. It has not been run on a board, but
other firmware built this way has, on a Daisy Seed3.

## How faithful is it?

The DSP code, the `hid` classes (switches, encoders, MIDI parsing, LEDs) and the
display drivers are the real ones. What they talk to is simulated:

| Hardware | On the desktop |
| --- | --- |
| Audio callback | Same block size and sample rate; samples are not rounded to 24 bits. On the board, libDaisy's 48 kHz are 48014 Hz |
| ADC | 16 bit, refreshed before every audio block; no noise |
| GPIO, PWM, DAC | Levels, duty cycles and values; no waveforms |
| I2C, SPI | Whole transfers, which take as long as on the wire. DMA finishes at once |
| USB and serial MIDI | Connected to the workbench; other USB and serial traffic goes to the log |
| Timers | Callbacks run before each audio block, or each millisecond without audio |
| QSPI flash | In memory: writing can only clear bits, and contents are lost on reload |
| SDRAM | Filled with noise by `hw.Init()`, as nothing clears it on hardware |

Not simulated: ADC multiplexers (every input reads the pin itself), a second
codec, SD cards, WAV player, USB host, disabling interrupts, and CPU speed. A
desktop computer is much faster than the STM32H7, so firmware that runs here may
still be too slow there.

The callback runs on another thread than `main`, not in an interrupt that pauses
it. Share data with `std::atomic`, which is right for hardware as well.

Downloads of DaisyBench come with Clang, which knows most GCC extensions. Without its
`compiler` folder, Visual C++ is used, which lacks some, such as `__asm__` and
variable-length arrays.

Mistakes that hardware answers with dropouts or a crash are reported instead:
heap use, delays, bus transfers and printing in the audio callback, SDRAM
variables with constructors, which would run before that memory works, and
crashes anywhere. Write `DSY_SDRAM_BSS` before the variable's name. A crashed firmware goes silent; the workbench keeps running.

## Supporting another microcontroller

1. Add an `McuProfile` to `board-core` with its pins and their GPIO numbers.
2. Write a shim for its SDK that exports `daisybench_firmware` as declared in
   `shim/include/daisybench_abi.h`. Nothing in that interface is specific to the
   Daisy; pins and buses are plain numbers.
3. Teach `Toolchain` in `mcu-runtime` which shim belongs to which profile.
