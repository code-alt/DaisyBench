# board-core

Reads a board description, resolves it against an MCU pin map and checks it for
electrical mistakes before anything is simulated.

## Commands (PowerShell, from the repository root)

```powershell
cargo build -p board-core
cargo test -p board-core

cargo run -p board-core --bin board-check -- check boards\expression_delay.json
cargo run -p board-core --bin board-check -- check my_board.json --json
cargo run -p board-core --bin board-check -- import my_schematic.net -o my_board.json
cargo run -p board-core --bin board-check -- pinout
```

`check` exits with 0 if the board passed, 1 if it has errors and 2 if the file
could not be read, so it can be used in scripts. `--json` prints `passed` with the
`violations`, the `structure_errors` of a board whose names do not match, or the
`error` if the file could not be read.

## board.json

```json
{
  "schema_version": 1,
  "name": "One knob",
  "mcu": {
    "ref": "U1",
    "profile": "daisy_seed",
    "pins": { "A0": { "mode": "adc" } }
  },
  "components": [
    { "ref": "RV1", "type": "potentiometer", "params": { "ohms": 10000 } }
  ],
  "nets": [
    { "name": "GND", "pins": ["U1.DGND", "U1.AGND", "RV1.a"] },
    { "name": "3V3A", "pins": ["U1.3V3A", "RV1.b"] },
    { "name": "KNOB", "pins": ["RV1.wiper", "U1.A0"] }
  ]
}
```

- `mcu.pins` says how firmware configures each pin: `mode`, plus an optional
  `pull` (`up` or `down`), `peripheral` (such as `I2C1`) and `label`.
- MCU pins answer to every name they have: `U1.A0`, `U1.D15`, `U1.PC0` and
  `U1.22` are the same pad. `board-check pinout` lists them all.
- `rail_volts` on a net marks a supply from outside the module, such as a 9 V
  adapter. The module's own 3.3 V outputs and grounds need no marking.
- Part types: `resistor`, `capacitor`, `potentiometer`, `expression_pedal`,
  `cv_source`, `pushbutton`, `rotary_encoder`, `led`, `rgb_led`, `ssd1306`, `i2c_device`,
  `spi_device`, `audio_jack` and `generic`. Their pins and parameters are
  described in `schemas/board.schema.json`. Point a `"$schema"` entry at that
  file to get completion in your editor.

## Rules

Errors stop the board from being simulated; warnings do not.

| Code | Meaning |
| --- | --- |
| `rail_short` | Two different supplies are joined, directly or by a switch or pot |
| `overvoltage` | A signal pin can exceed its limit (3.3 V on every Daisy GPIO and ADC pin) |
| `negative_voltage` | A signal pin can go below its limit |
| `output_conflict` | Two outputs, or an output and a supply, drive the same net |
| `floating_input` | An input has no defined voltage in some switch position |
| `missing_pullup` | An I2C or other open-drain line has no pull-up |
| `supply_out_of_range` | A supply pin gets too much or too little voltage |
| `unpowered_part` | A part's supply or ground pin is not connected |
| `grounds_not_joined` | AGND and DGND, or an external ground, are separate |
| `led_without_resistor` | Nothing limits an LED's current |
| `unsupported_pin_mode` | The pin cannot do what it is configured for |
| `peripheral_conflict` | One peripheral signal is assigned to two pins |
| `bus_miswired` | Bus lines are swapped or split across peripherals |
| `i2c_address_conflict` | Two devices on a bus share an address |
| `five_volt_input` | Warning: see below |
| `unconfigured_pin` | Warning: a wired MCU pin has no entry in `mcu.pins` |
| `dangling_net` | Warning: a net does not connect anything |

Voltages are worst cases over every knob, switch and source position, so a pot
that is only dangerous at one end of its travel is still found.

Many Daisy pins tolerate 5 V as digital inputs, but the datasheet specifies all
of them for 0 to 3.3 V, so 5 V is an error by default. Pass
`--allow-5v-inputs` to turn it into the `five_volt_input` warning on pins that
are tolerant and used as plain digital inputs.

## KiCad import

Export with File > Export > Netlist in KiCad's schematic editor. Resistors,
capacitors, pots, LEDs, buttons, encoders, audio jacks and SSD1306 displays are
recognised by symbol name. Anything else is kept as a `generic` part, and every
assumption is printed as a note. These symbol fields give more control:

| Field | On | Value |
| --- | --- | --- |
| `DaisyBench.Pins` | the Daisy Seed | the `mcu.pins` object, as JSON |
| `DaisyBench.Type` | any part | a part type, such as `expression_pedal` |
| `DaisyBench.Params` | any part | the part's `params` object, as JSON |

## Using the library

```rust
use board_core::{Board, ErcOptions, ProfileRegistry, validate};

let board = Board::load("boards/expression_delay.json")?;
let board = validate(board, &ProfileRegistry::default(), ErcOptions::default())?;
```

`validate` is the only way to get a `ValidatedBoard`, which is what the simulator
will accept. To support another MCU, implement `McuProfile` and register it with
`ProfileRegistry::register`; `a_new_mcu_needs_only_a_profile` in
`tests/valid_boards.rs` is a complete example.

## Limits

- The voltage model is resistive. It has no frequency response, and it treats a
  capacitor as open for DC checks and as a wire for codec input checks.
- An audio signal biased onto an ADC pin through a capacitor is not checked.
- USB, SAI2 and SD card functions are not in the pin map yet.
- Peripheral routing follows libDaisy, which supports fewer pins than the STM32
  itself does.
