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
cargo run --release -p audio-loopback --bin daisybench-test -- firmware\expression_delay
```

The macro `DAISYBENCH` is defined in desktop builds only.

## On real hardware

`expression_delay/Makefile` builds the same source with the Arm toolchain and a
normal checkout of [libDaisy](https://github.com/electro-smith/libDaisy) and
[DaisySP](https://github.com/electro-smith/DaisySP), each built once with `make`:

```powershell
cd firmware\expression_delay
make LIBDAISY_DIR=C:/path/to/libDaisy DAISYSP_DIR=C:/path/to/DaisySP
make program-dfu LIBDAISY_DIR=C:/path/to/libDaisy DAISYSP_DIR=C:/path/to/DaisySP
```

This has been compiled and linked with GCC 14.2, and fills 112 of the 128 KB of
internal flash, but has not been run on a board.

## How faithful is it?

The DSP code, the `hid` classes (switches, encoders, MIDI parsing, LEDs) and the
display drivers are the real ones. What they talk to is simulated:

| Hardware | On the desktop |
| --- | --- |
| Audio callback | Same block size and sample rate; samples are not rounded to 24 bits |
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

The compiler is Visual C++, which lacks some GCC extensions, such as `__asm__`
and variable-length arrays.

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
