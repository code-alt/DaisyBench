# Firmware

- `expression_delay/`: demo firmware, for the board in `boards/expression_delay.json`.
- `shim/`: the desktop version of libDaisy's hardware layer.
- `third_party/`: hardware-independent parts of libDaisy and DaisySP, with their licenses.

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

### Reverb and more filters

`ReverbSc`, `MoogLadder`, `Compressor`, `Tone` and others are in a separate part of
DaisySP, which is under the LGPL. Just use them, here and on the Daisy: DaisyBench
notices, and adds that part. If your project has a class of its own with one of these
names, that one is used. `USE_DAISYSP_LGPL = 0` in the project's `Makefile` keeps all of
them out. Read the license before you sell something with one of them in it.

### SD card

The folder `sdcard` in your project is the SD card. DaisyBench makes it when the firmware
first looks for a card, or make it yourself and put sounds in it. For a real Daisy, copy
what is in it to a card that is formatted as FAT32.

```cpp
#include "daisy_seed.h"
#include "fatfs.h"

daisy::SdmmcHandler   sd;
daisy::FatFSInterface fsi;

// In main, after hw.Init():
daisy::SdmmcHandler::Config config;
config.Defaults();
sd.Init(config);
fsi.Init(daisy::FatFSInterface::Config::MEDIA_SD);
f_mount(&fsi.GetSDFileSystem(), "/", 1);
```

- `f_open`, `f_read` and the others give the same results as the real library, also for
  mistakes. `WavPlayer`, `WavWriter`, `FileTable` and `WaveTableLoader` are the real ones.
- Make files (`FIL`), the `FatFSInterface` and buffers global or `static`, as above. The card
  hardware of the Daisy cannot reach the memory with local variables, and
  `f_read`, `f_write` or `f_close` then fail with `FR_DISK_ERR`. They do so here, too, and the
  Problems tab and the tests tell what is wrong.
- Leave `DMA_BUFFER_MEM_SECTION` out for these variables.
- For reads and writes of 512 bytes and more, the buffer and the position in the file should
  both start at a multiple of 4, or the Daisy puts the data in the wrong place. Give arrays
  of bytes an `alignas(4)`. `WavPlayer` does it wrong for a mono file that repeats and has
  an odd number of samples. This is reported, but the simulation goes on with the right data.
- For programs of more than 128 KB, use `APP_TYPE = BOOT_QSPI` in the Makefile. With
  `BOOT_SRAM`, the card does not reach global variables, only those with `DSY_SDRAM_BSS`;
  this is checked as well.
- Read and write in the main loop. In the audio callback this is reported as a mistake.
- Call `f_close` or `f_sync` when you have written something. What was not saved when the
  firmware stops is lost, as when a Daisy is switched off, and the log says so.
- The card is wired to D1 to D6, or with `BusWidth::BITS_1` to D4 to D6. Leave these pins
  free on the board; the card itself is not a part on it. A real one needs a resistor of
  47 kΩ from each of these lines to 3.3 V, except from the clock (D6), unless it is on the board
  with the card socket. The
  [datasheet](https://daisy.nyc3.cdn.digitaloceanspaces.com/products/seed/Daisy_Seed_datasheet_v1-1-5.pdf)
  has a drawing.
- Tests and `daisybench-test inspect` work on a copy, so they always start with the same
  files.
- `f_mkfs` does nothing, so that no program can erase the folder. Files that a Daisy
  writes have no date.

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
| SD card | The folder `sdcard`. Transfers take as long as on a good card; one that is slow now and then is not simulated |
| QSPI flash | In memory: writing can only clear bits, and contents are lost on reload |
| `rand()` | The same numbers as on the Daisy, from 0 to 2147483647 |
| SDRAM | Filled with noise by `hw.Init()`, as nothing clears it on hardware |

Not simulated: ADC multiplexers (every input reads the pin itself), a second
codec, USB host (`hid/usb_host.h` is missing), ARM's CMSIS-DSP (`arm_math.h`), disabling
interrupts, instructions in `asm` (they are skipped, except that `bkpt` stops the
firmware), fixed addresses such as 0xC0000000 for the SDRAM, and CPU speed. A desktop
computer is much faster than the STM32H7, so firmware that runs here may still be too slow
there.

Firmware does not need to have audio: programs that only blink an LED or draw on a display
run as well.

[Electrosmith's examples](https://github.com/electro-smith/DaisyExamples) for the Seed run
as they are, except `Ram` and `HWTest`, which write to a fixed address. `WavPlayer` is for a
Daisy Pod. Of the twelve for the Pod, ten run on the board of a new Pod project. `MusicBox` has
a variable called `time`, which is a function on Windows, and `MultiEffect` can divide by
zero, which gives 0 on a Daisy and is a crash here. Some play louder than full scale, which
tests report as clipping, and those with knobs or buttons need these on the board.

The callback runs on another thread than `main`, not in an interrupt that pauses
it. Share data with `std::atomic`, which is right for hardware as well.

Downloads of DaisyBench come with Clang, which knows most GCC extensions. Without its
`compiler` folder, Visual C++ is used, which lacks some, such as `__asm__` and
variable-length arrays.

Mistakes that hardware answers with dropouts or a crash are reported instead:
heap use, delays, bus transfers and printing in the audio callback, SDRAM
variables with constructors, which would run before that memory works, and
crashes anywhere. Write `DSY_SDRAM_BSS` before the variable's name.

A crashed firmware goes silent; the workbench keeps running and names the line, as in
"crashed: integer division by zero at main.cpp, line 42". It is always one of your own
files: if the crash is inside DaisySP or libDaisy, it is the line that called it. In the
window, click it on the Problems tab to go there. The code is optimized, so the line
can be a neighbour of the right one now and then, mostly with Visual C++. Crashes on a real Daisy are not
reported.

## Supporting another microcontroller

1. Add an `McuProfile` to `board-core` with its pins and their GPIO numbers.
2. Write a shim for its SDK that exports `daisybench_firmware` as declared in
   `shim/include/daisybench_abi.h`. Nothing in that interface is specific to the
   Daisy; pins and buses are plain numbers.
3. Teach `Toolchain` in `mcu-runtime` which shim belongs to which profile.
