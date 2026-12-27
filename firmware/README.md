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

The `Makefile` of a project builds the same source for the Daisy. Set this up once:

1. Install [Git for Windows](https://git-scm.com/download/win) and
   [Electrosmith's toolchain](https://docs.daisy.audio/tutorials/toolchain-windows/),
   which has the compiler, `make` and `dfu-util`.
2. In Git Bash, get and build the libraries, in the versions that the simulation
   uses. Choose a folder without spaces in its path:

   ```bash
   git clone https://github.com/electro-smith/libDaisy
   git clone https://github.com/electro-smith/DaisySP
   git -C libDaisy checkout d74d16d43e4b3079725552ea9bbabc0114292ce7
   git -C DaisySP checkout 2c72eaf9eac5fc0dca1919d65d606da907832618
   git -C libDaisy submodule update --init --recursive
   git -C DaisySP submodule update --init --recursive
   make -C libDaisy -j8
   make -C DaisySP -j8
   setx LIBDAISY_DIR "$(cygpath -m "$PWD/libDaisy")"
   setx DAISYSP_DIR "$(cygpath -m "$PWD/DaisySP")"
   ```

Then, in a new terminal:

```powershell
cd firmware\expression_delay
make
```

This writes `build\expression_delay.bin` and tells how much memory it needs. To put
it on a Daisy, connect it by USB, hold BOOT, tap RESET and let go of BOOT. Then run
`make program-dfu`, or choose the file in the
[web programmer](https://flash.daisy.audio/) with Chrome or Edge. Windows may need
another USB driver first; see Electrosmith's
[instructions](https://docs.daisy.audio/tutorials/web-programmer/).

The demo fills 112 of the 128 KB of internal flash, with GCC 10.2 as well as 14.2. It
has not been run on a board, but other firmware built this way has, on a Daisy Seed3.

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
