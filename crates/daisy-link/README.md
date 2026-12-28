# daisy-link

Builds firmware for a real Daisy Seed and puts it there over USB, without any other
software. The window uses it for "Send to Daisy", and `daisybench-flash` does the same
on the command line.

## Commands (PowerShell, from the repository root)

```powershell
# Once: the compiler for the Daisy, libDaisy and DaisySP, into the folder "daisy"
scripts\daisy-kit.ps1

cargo build --release -p daisy-link
cargo test -p daisy-link

# Does it compile, and does it fit? Needs no Daisy
target\release\daisybench-flash build firmware\expression_delay

# Put it on a Daisy
target\release\daisybench-flash send firmware\expression_delay
target\release\daisybench-flash --help
```

Downloads have the `daisy` folder already. Without it, the tests that build programs do
nothing, unless `DAISYBENCH_KIT` names a folder where it should be.

## Sending a program

The Daisy has to wait for it: hold BOOT, press and release RESET, then release BOOT. The
chip then runs an updater from memory that cannot be overwritten, so no program can
break the board for good. DaisyBench erases, writes, reads everything back to compare
it, and starts the program. This takes about five seconds for a full chip.

Windows needs to be told once which driver to use. "Install USB driver" in the window or
`daisybench-flash driver` assigns WinUSB, which is part of Windows, after asking for
permission. Nothing is downloaded. A Daisy that already works with
[Zadig](https://zadig.akeo.ie/) needs nothing.

Programs of more than 128 KB need Electrosmith's bootloader: `daisybench-flash
bootloader` puts it on the Daisy, and `APP_TYPE = BOOT_SRAM` in the project's Makefile
makes a program for it, of up to 480 KB. If the program uses an SD card, take
`APP_TYPE = BOOT_QSPI`, as the card does not reach variables otherwise. Press RESET once when DaisyBench waits; the
bootloader listens for two seconds before it starts the program. What it has written
cannot be compared, because the bootloader does not let its memory be read.

All of this was tried on a Daisy Seed3, except for `BOOT_QSPI`, which was only built, and
for installing the driver, which is tested with a device that is made up; see below.

## What the program prints

`daisybench-flash listen` and the window's Log show it, after `hw.StartLog()`. libDaisy
waits for the reader once there was one: when the window is closed or `listen` ends, the
program stops at one of its next `PrintLine` calls, until something reads again or the
Daisy is reset. Audio goes on, because it does not depend on the main loop.

## How projects are built

- With the project's `Makefile`. The places of libDaisy and DaisySP are replaced. The
  program is `build\<TARGET>.bin`, and the same as `make` gives elsewhere with the lines
  below.
- Only what has changed is compiled again. `build\daisybench.txt` notes which version of
  each file was used, because make overlooks files that are saved during or right after a
  build, or replaced by an older copy.
- Without a `Makefile`, or for a single file, with one in the temporary folder.
- `include_dirs` and `defines` of `daisybench.json` are added in both cases, and so are
  `USE_DAISYSP_LGPL = 1` and `USE_FATFS = 1` if the code uses effects of DaisySP that are
  under the LGPL, or an SD card.
- Make and the compiler cannot handle spaces and most letters in paths. They get
  Windows' short name of the folder, or a link in `%ProgramData%\DaisyBench\links`.

## Code

| File | Contents |
| --- | --- |
| `dfu.rs` | the protocol for updates: DFU with ST's extensions |
| `usb.rs` | finding and opening the Daisy |
| `driver.rs` | installing the driver |
| `kit.rs` | the compiler, and names of folders that it understands |
| `program.rs` | building, and what the compiler says |
| `job.rs` | everything from the project to the running program |
| `link.rs` | the same on a thread, for the window; also what the Daisy prints |
| `simulated.rs` | a Daisy that is not there, for tests |

One test installs the driver for a device that it makes up. It needs administrator
rights, and runs on GitHub before every release:

```powershell
cargo test -p daisy-link --lib -- --ignored
```
