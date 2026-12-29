# daisybench

The workbench window: a board to draw and operate, the firmware that runs on it,
and instruments to look at both.

## Commands (PowerShell, from the repository root)

```powershell
cargo build --release -p daisybench
cargo test -p daisybench

# The last project, or a small synth the first time
cargo run --release -p daisybench

# A project of your own: a folder with C++ source code, or one .cpp file
cargo run --release -p daisybench -- C:\synths\my-delay

# Without opening an audio device
cargo run --release -p daisybench -- C:\synths\my-delay --silent

# A picture of the window, for documentation or for an AI that cannot see it
cargo run --release -p daisybench -- C:\synths\my-delay --screenshot board.png
```

The program is `target\release\daisybench.exe`. It builds firmware for the simulation with
the compiler in the `compiler` folder that downloads have, or else with Visual Studio's.
"Send to Daisy" needs the `daisy` folder; in the repository, `scripts\daisy-kit.ps1` makes
it.

## A first project

1. File > New project (Ctrl+N). Give it a name, and choose what it starts with:
   for a Seed, a volume knob, tone, synth, delay, drum machine, looper or touch synth; for a Daisy Pod,
   a tour of it or a synth; or for either, a bare board with firmware that is silent.

   It is only saved when you press Ctrl+S. Until then, it is in a temporary folder that
   disappears when you close it.

   Every project has a `main.cpp`, a `board.json`, and a `daisybench.json` that
   names the board. The rest is up to you: tests, a guide for AI tools
   (`AGENTS.md`), code completion for VS Code, a `Makefile` for the real Daisy,
   and a `.gitignore`.
2. "Audio and MIDI" > Input > Test tone, and turn the knob on the board.
3. The Code tab next to Board has `main.cpp`. Change something and save with
   Ctrl+S. The firmware is rebuilt and crossfaded in while the sound continues. If it
   does not compile, the last version keeps playing and the errors are listed under
   Problems.
4. "Send to Daisy" puts it on a real one, and tells which buttons to press there.

## The real Daisy

"Send to Daisy" saves your files, builds the project with the compiler that Electrosmith
uses, waits until the Daisy is ready, and writes, checks and starts the program. The
Daisy tab shows each step, and has the other buttons:

| Button | What it does |
| --- | --- |
| Build without sending | shows whether the project compiles for the Daisy and fits; needs no Daisy |
| Test with a blinking light | checks the board, the cable and the driver with a small program |
| Save what is on the Daisy | copies its program to a file |
| Send a .bin file | puts such a copy, or any finished program, on it |
| Install the bootloader | for programs of more than 128 KB, with `APP_TYPE = BOOT_SRAM` in the Makefile |
| Install USB driver | appears when Windows needs it, once per Daisy |

What the program prints with `hw.PrintLine` appears in the Log after `hw.StartLog()`. No
other program can read it at the same time; turn it off in the Daisy tab to use another
serial monitor. If the program's main loop seems to hang after you close DaisyBench, it
waits for somebody to read what it prints. Press RESET, or leave out `hw.StartLog()` in
the finished version.

## Files

The Files tab on the left lists the project's files and follows changes on disk.
A double click opens a file under Code, in the middle. The editor there is a simple one:
colours, line numbers, search with Ctrl+F, and red lines where the compiler found an
error. Click an error under Problems to get to its line. Ctrl+S saves everything.

If there are more tabs than fit, turn the mouse wheel over them, or choose a file from
the list at their right end. The middle mouse button closes a tab, and a right click
offers to close all others.

To work in your own editor, tick "Use my own editor". Files then open in the program that
Windows uses for them, the same as in the Explorer. Changes are noticed either way.
Right-clicking a file shows it in the Explorer or copies its path.

The guide for AI tools and the settings for VS Code contain the path of DaisyBench on
your PC. If a project comes from another PC, or DaisyBench has moved, the path is
corrected when you open the project here.

## The board

| To | Do this |
| --- | --- |
| Add a part | Click it in the Parts tab on the left |
| Connect pins | Drag from one to the other |
| Move or turn a part | Drag it by its body; press R |
| See or change properties | Click a part, a pin or a wire |
| Delete | Select it and press Delete |
| Turn a knob | Drag up or down, or use the mouse wheel; Shift for small steps, double click for the middle |
| Press a button or touch pad | Hold the mouse on it; right-click to keep it down |
| Flip a switch | Click it |
| Change what a sensor measures | Drag its bar, or use the Controls tab |
| Move around | Drag the background, zoom with the wheel |
| Undo, redo, save | Ctrl+Z, Ctrl+Y, Ctrl+S |
| Start or open a project | Ctrl+N, Ctrl+O |

Supply pins show a symbol instead of a wire. The board is checked after every
change. While it has errors, the last board without errors keeps running, so a
wrong wire cannot do damage and does not stop the sound.

View > Lock the board leaves only the controls movable.

## The instruments

- Scope and Spectrum show the firmware's audio input and output.
- Pin scope draws the voltage at up to four pins. Right-click a pin to add it. It
  measures about once per millisecond and shows PWM as its average.
- MIDI has a keyboard, a controller slider and a field for raw messages, and
  lists what the firmware sends.
- Problems has the board's findings, compiler errors, firmware faults, and pins
  that the board and the firmware use differently.
- Pins (on the right) shows how the firmware set up each pin, its voltage and
  what the firmware reads or writes.
- Buses shows the registers of I2C devices and the bytes sent to SPI devices.
- Controls lists every control. "Automate" lets one move by itself.
- Double-click a display to see it in a window of its own.

## Good to know

- Windows programs cannot create MIDI ports. To connect another program, such as
  a DAW, install [loopMIDI](https://www.tobias-erichsen.de/software/loopmidi.html)
  and choose its port.
- The load tells how much of the available time the firmware needs on this
  computer. It says nothing about the STM32.
- Settings are in `%APPDATA%\DaisyBench`.

## Code

| File | Contents |
| --- | --- |
| `app.rs` | the window: menus, toolbar, tabs and dialogs |
| `document.rs` | the board being edited, with undo and checks |
| `canvas.rs`, `canvas/` | drawing and operating the board |
| `footprint.rs` | sizes and pin positions of parts |
| `side.rs` | the list of parts and the panel on the right |
| `wizard.rs`, `draft.rs` | the dialog for a new project, and projects that are not saved yet |
| `files.rs`, `system.rs` | the list of files, and opening them in other programs |
| `editor.rs` | the code editor |
| `daisy.rs` | the panel for a real Daisy, by way of [daisy-link](../daisy-link/README.md) |
| `scope.rs`, `keyboard.rs` | the instruments |
| `bench.rs` | the running simulation |
| `telemetry.rs` | recent audio and recordings, on a thread of its own |

`tests/ui.rs` operates the whole window without showing it: it turns knobs,
draws wires, breaks and repairs firmware, and checks what happens.
`tests/projects.rs` does the same for projects and their files, without starting
other programs, and `tests/daisy.rs` for the editor and a simulated Daisy. No test touches
a real one. For pictures of every view, in `target/shots`:

```powershell
cargo test -p daisybench --test shots -- --ignored
```
