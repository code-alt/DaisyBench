# mcu-runtime

Compiles Daisy firmware into a DLL, runs it, and swaps in new versions while the
audio keeps playing.

## Commands (PowerShell, from the repository root)

```powershell
cargo build -p mcu-runtime
cargo test -p mcu-runtime
```

The tests compile small firmwares, so they need Visual C++ (see the main README), or
Clang: `DAISYBENCH_COMPILER` can name an unpacked
[LLVM-MinGW](https://github.com/mstorsjo/llvm-mingw), which is what downloads include.
The first build also compiles the shim, libDaisy and DaisySP into
`target\firmware`, which is reused until one of their files changes.

## Parts

- `Project` finds the source code and reads `daisybench.json`.
- `Toolchain` locates a compiler, compiles, and returns errors with file and line.
  Set `DAISYBENCH_HOME` to the repository if a program is run from elsewhere.
- `Extras` tells from the code which optional parts of the libraries a project needs.
- `start` loads a build and splits it into a `MainLoop`, with a thread of its own,
  and an `AudioProcessor`.
- `McuIo` is the outside world: pin voltages, bus devices, MIDI, the SD card and the log.
- `AudioEngine` belongs to the audio thread. It adapts any buffer size to the
  firmware's block size, which costs one block of latency, and crossfades to new
  firmware within 20 ms.
- `HotReloader` rebuilds and swaps whenever a source file is saved. If the new
  code does not compile, the old firmware keeps playing.
- `compare_pins` lists pins that the board and the firmware use differently.

## Time

With `ClockMode::Realtime` the firmware follows the computer's clock. With
`ClockMode::Lockstep` time moves only when the test says so, and the main loop
runs in between. Results are then the same to the last bit in every run.

## SD card

`firmware/shim/src/sdcard.cpp` has the functions of FatFs, on a folder of this PC.
`tests/firmware/sdcard.cpp` tries all of them, and `sdcard.txt` next to it is what the
program printed with the FatFs of libDaisy, on a disk in memory. The simulation has to
print the same. `sdcard_memory.txt` was made in the same way, on a disk that fails for
addresses on the stack.

The DMA of the SD card does not reach all of the Daisy's memory. `CardProblem` in
`firmware/shim/src/core.cpp` tells which address would be out of its reach, from the
section of the DLL, the stack and the `APP_TYPE` in the project's Makefile.

## Crashes

The shim catches a crash while the stack is still intact and follows it to the callers;
`Trace` in `firmware/shim/src/core.cpp` does that. `symbols.rs` looks the addresses up in
the PDB file of the build, which both compilers write, and takes the first one that is in
a file of the project. Only the project's own files are compiled with line numbers.

## Real-time safety

The audio path uses atomics and lock-free queues only. Old firmware is unloaded
on another thread. `crates/audio-loopback/tests/realtime_safety.rs` checks that
nothing is allocated while playing or swapping.

## Main loops that never wait

A loop that only polls, such as `while(!button.Pressed()) {}` around the clock,
the ADC or a pin, is paused until the next millisecond. An empty `while(1) {}`
is allowed but occupies a CPU core. When it has to stop, the thread is
terminated, at a point where it cannot hold a Windows lock.
