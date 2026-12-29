Write C++ for the Daisy Seed, try it on a virtual breadboard, and send it to the real one with one button. For Windows 10 and 11 (64 bit).

1. Download `DaisyBench-…-windows.zip` below and extract it to a folder of yours, such as Documents.
2. Open `daisybench.exe` in it. A small synth starts to play through your default output.
3. File > New project starts one of your own. Its program is on the Code tab. Each time you save, the new version plays.
4. Connect your Daisy by USB and click "Send to Daisy". DaisyBench tells you which buttons to press on the board, and installs the USB driver the first time.

There is nothing else to install: the compilers, libDaisy and DaisySP are included. Windows may warn about the program because it is not signed; choose More info > Run anyway.

New in 0.1.7:

- A new project is only saved when you press Ctrl+S. Close it without changes, and nothing is left behind.
- Sensors that work with libDaisy's drivers: touch pads (MPR121), motion (ICM-20948), distance, colour and gestures (APDS-9960), pressure (DPS310), magnetic field (TLV493D) and the NeoTrellis button grid. Move what they measure with the mouse.
- Light and force sensors, sliders, toggle switches, joysticks, and gates from other gear.
- APA102 LED strips, character LCDs, and OLED displays with SH1106, SSD1327 (grey) and SSD1351 (colour).
- Chips for more pins: CD4051 multiplexers, also with `InitMux`, CD4021 and 74HC595 shift registers in chains, and the MCP23017.
- File > New project has a touch synth.
- `tests.json` can check the text on an LCD with `shows`, and `daisybench-test inspect` lists texts and the colours of LED strips.
- The expression delay demo is gone. File > New project has shorter examples to start from.
