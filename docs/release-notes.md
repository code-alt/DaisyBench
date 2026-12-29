Write C++ for the Daisy Seed, try it on a virtual breadboard, and send it to the real one with one button. For Windows 10 and 11 (64 bit).

1. Download `DaisyBench-…-windows.zip` below and extract it to a folder of yours, such as Documents.
2. Open `daisybench.exe` in it. The demo starts to play through your default output.
3. File > New project starts one of your own. Its program is on the Code tab. Each time you save, the new version plays.
4. Connect your Daisy by USB and click "Send to Daisy". DaisyBench tells you which buttons to press on the board, and installs the USB driver the first time.

There is nothing else to install: the compilers, libDaisy and DaisySP are included. Windows may warn about the program because it is not signed; choose More info > Run anyway.

New in 0.1.6:

- A Daisy Pod looks like one: its circuit board is drawn around the parts, with its name. Projects made with 0.1.5 do not have this; it is a line in `board.json` that new ones get.
- A new project for the Daisy Pod can also start bare: everything on the Pod is wired up, and the program is yours to write.

New in 0.1.5:

- File > New project can start with a tone, synth, delay, drum machine or looper. Each is a short program with comments, a wired board and tests, and works right away.
- Daisy Pod: choose it for a new project, and its knobs, buttons, encoder, lights, MIDI input and audio jacks are there and wired. Programs that use `daisy_pod.h` work, such as ten of Electrosmith's twelve examples for the Pod. This follows Electrosmith's schematic and code, and has not been compared with a real Pod.
- RGB LEDs can be added to any board.
- LEDs that a program dims by switching them quickly no longer flicker on the screen.

New in 0.1.4:

- When your program crashes in the simulation, DaisyBench names the line of your code, such as "crashed: integer division by zero at main.cpp, line 42". Click it on the Problems tab to go there. This also works for crashes inside DaisySP: you get the line that called it.
- The top of the window says "Crashed" instead of "Running, with problems".

New in 0.1.3:

- Reverb (`ReverbSc`), `MoogLadder`, `Compressor` and DaisySP's other LGPL effects work in the simulation, and on the Daisy without a change to the Makefile.
- SD cards: the folder `sdcard` in your project is the card. Your program can read, write, play and record files there.
- What works with that folder but would fail with a real card is reported: files and buffers in local variables, or in other memory that the Daisy's card hardware cannot reach.
- `daisybench-test inspect` lists the files that the program left on the card.
- Programs without audio, such as Blink, can be tested, too.
- All but three of Electrosmith's examples for the Seed now run without changes. Things like a `Metro` called `clock` and `random()` used to stop some of them.
- Programs that use source files of ARM's CMSIS-DSP can be built for the Daisy. In the simulation, `arm_math.h` is still missing.
- `rand()` gives the numbers it gives on the Daisy. DaisySP's `Drip` and `Jitter` sounded wrong without that.
- Writing past the end of memory from `new` or `malloc` no longer closes DaisyBench.

New in 0.1.2:

- Open files stay in one row of tabs that scrolls sideways, with a list of all files when they do not fit. Right-click a tab to close several.
- Unsaved files have a dot, and the current one is easier to see.
- Buttons at the top of each panel are no longer squeezed against the edge.

New in 0.1.1:

- "Send to Daisy" builds the project for the board, writes it, checks it and starts it.
- The Daisy tab shows how full the memory is. It also has a blink test, saves and restores what is on the board, and installs Electrosmith's bootloader for programs of more than 128 KB.
- A code editor in the window, which marks the lines with errors. Tick "Use my own editor" to open files in another program.
- What your program prints on the Daisy appears in the Log.
- The light on the virtual Daisy works.
- `daisybench-flash` does all this on the command line, for scripts and AI tools.
