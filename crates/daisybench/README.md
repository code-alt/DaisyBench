# daisybench

The workbench window: a board to draw and operate, the firmware that runs on it,
and instruments to look at both.

## Commands (PowerShell, from the repository root)

```powershell
cargo build --release -p daisybench
cargo test -p daisybench

# The last project, or the demo the first time
cargo run --release -p daisybench

# A project of your own: a folder with C++ source code, or one .cpp file
cargo run --release -p daisybench -- C:\synths\my-delay

# Without opening an audio device
cargo run --release -p daisybench -- firmware\expression_delay --silent

# A picture of the window, for documentation or for an AI that cannot see it
cargo run --release -p daisybench -- firmware\expression_delay --screenshot board.png
```

The program is `target\release\daisybench.exe`. It needs Visual Studio's C++
compiler to build firmware, like the rest of the repository.

## A first project

1. File > New project (Ctrl+N). Give it a name, and choose what it starts with:
   - Starter parts: audio in and out, and a volume knob that works.
   - Bare board: only the Daisy and its supply, with firmware that is silent.

   Every project has a `main.cpp`, a `board.json`, and a `daisybench.json` that
   names the board. The rest is up to you: tests, a guide for AI tools
   (`AGENTS.md`), code completion for VS Code, a `Makefile` for the real hardware,
   and a `.gitignore`.
2. "Audio and MIDI" > Input > Test tone, and turn the knob on the board.
3. Double-click `main.cpp` in the Files tab, change something in your editor and
   save. The firmware is rebuilt and crossfaded in while the sound continues. If it
   does not compile, the last version keeps playing and the errors are listed under
   Problems.

## Files

The Files tab on the left lists the project's files and follows changes on disk.
DaisyBench has no text editor; it opens files in your programs:

| To | Do this |
| --- | --- |
| Open a file | Double-click it |
| Use another program, see it in the Explorer, copy its path | Right-click it |
| Open the whole project in the editor | Edit project |
| Go to a compiler error | Click it under Problems |
| Change the editor | The list at the bottom |

Code and text open in the program Windows uses for `.cpp` files, unless you choose
another. If there is none, DaisyBench looks for VS Code and other common editors,
and otherwise Windows asks. Everything else opens as it does in the Explorer.
Programs are never run, only shown there.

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
| Press a button | Hold the mouse on it; right-click to keep it down |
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
| `wizard.rs` | the dialog for a new project |
| `files.rs`, `editor.rs` | the list of files, and opening them in other programs |
| `scope.rs`, `keyboard.rs` | the instruments |
| `bench.rs` | the running simulation |
| `telemetry.rs` | recent audio and recordings, on a thread of its own |

`tests/ui.rs` operates the whole window without showing it: it turns knobs,
draws wires, breaks and repairs firmware, and checks what happens.
`tests/projects.rs` does the same for projects and their files, without starting
other programs. For pictures
of every view, in `target/shots`:

```powershell
cargo test -p daisybench --test shots -- --ignored
```
