//! Every rule, with a board that breaks it and a similar one that does not.

mod common;

use std::collections::BTreeSet;

use board_core::PinMode::*;
use board_core::{ErcOptions, PinConfig, Pull, Report, Rule};
use common::{Bench, error_codes, warning_codes};
use serde_json::json;

/// Asserts that `rule` is the only kind of error, and returns its first message.
#[track_caller]
fn only_error(report: &Report, rule: Rule) -> String {
    assert_eq!(error_codes(report), [rule.code()], "{report}");
    report.find(rule).next().unwrap().message.clone()
}

#[track_caller]
fn no_errors(report: &Report) {
    assert!(!report.has_errors(), "{report}");
}

// --- Rail shorts -----------------------------------------------------------

#[test]
fn supply_wired_to_ground() {
    let report = Bench::new().wire("GND", "U1.3V3D").check();
    let message = only_error(&report, Rule::RailShort);
    assert!(message.contains("net GND"), "{message}");
    assert_eq!(report.find(Rule::RailShort).count(), 1);
}

#[test]
fn five_volts_wired_to_the_3v3_output() {
    let report = Bench::new().rail("5V", 5.0).wire("5V", "U1.3V3A").check();
    only_error(&report, Rule::RailShort);
}

#[test]
fn a_rail_label_that_matches_the_supply_is_not_a_short() {
    no_errors(&Bench::new().rail("3V3", 3.3).wire("3V3", "U1.3V3A").check());
}

#[test]
fn supplies_joined_by_a_zero_ohm_link() {
    let link = |ohms| {
        Bench::new()
            .resistor("R1", ohms)
            .wire("3V3", "R1.1")
            .wire("GND", "R1.2")
            .check()
    };
    let message = only_error(&link(0.0), Rule::RailShort);
    assert!(message.contains("R1"), "{message}");
    no_errors(&link(1_000.0));
}

#[test]
fn button_that_shorts_the_supply_when_pressed() {
    let report = Bench::new()
        .part("SW1", "pushbutton", json!({}))
        .wire("3V3", "SW1.1")
        .wire("GND", "SW1.2")
        .check();
    let message = only_error(&report, Rule::RailShort);
    assert!(message.contains("SW1 closed"), "{message}");
}

#[test]
fn a_toggle_switch_chooses_between_supplies() {
    let bench = |positions, side| {
        Bench::new()
            .part("SW1", "toggle_switch", json!({ "positions": positions }))
            .pin("D7", GpioIn)
            .wire("3V3", "SW1.a")
            .wire(side, "SW1.b")
            .wire("SIGNAL", "SW1.common")
            .wire("SIGNAL", "U1.D7")
            .check()
    };
    no_errors(&bench(2, "GND"));
    // The one with a position in the middle leaves the pin open there.
    only_error(&bench(3, "GND"), Rule::FloatingInput);
    only_error(&bench(2, "OPEN"), Rule::FloatingInput);
}

#[test]
fn a_multiplexer_passes_on_no_more_than_3v3() {
    let bench = |volts| {
        Bench::new()
            .part("U2", "cd4051", json!({}))
            .pin("A0", Adc)
            .rail("HIGH", volts)
            .wire("HIGH", "U2.x0")
            .wire("3V3", "U2.vcc")
            .wire("GND", "U2.gnd")
            .wire("GND", "U2.vee")
            .wire("GND", "U2.inh")
            .wire("GND", "U2.a")
            .wire("GND", "U2.b")
            .wire("GND", "U2.c")
            .wire("OUT", "U2.common")
            .wire("OUT", "U1.A0")
            .check()
    };
    no_errors(&bench(3.0));
    assert!(bench(5.0).has_errors());
}

#[test]
fn an_expander_reads_a_button_with_its_own_pull_up() {
    let report = Bench::new()
        .part("U2", "mcp23017", json!({}))
        .part("SW1", "pushbutton", json!({}))
        .wire("3V3", "U2.vcc")
        .wire("GND", "U2.gnd")
        .wire("BUTTON", "U2.a0")
        .wire("BUTTON", "SW1.1")
        .wire("GND", "SW1.2")
        .check();
    let codes = error_codes(&report);
    assert!(!codes.contains(&Rule::FloatingInput.code()), "{report}");
}

#[test]
fn supplies_shorted_through_two_buttons_in_series() {
    let report = Bench::new()
        .part("SW1", "pushbutton", json!({}))
        .part("SW2", "pushbutton", json!({}))
        .wire("3V3", "SW1.1")
        .wire("MID", "SW1.2 SW2.1")
        .wire("GND", "SW2.2")
        .check();
    let message = only_error(&report, Rule::RailShort);
    assert!(message.contains("SW2 closed, SW1 closed"), "{message}");
}

#[test]
fn pot_wiper_tied_to_a_rail_shorts_at_the_end_stop() {
    let report = Bench::new()
        .pot("RV1")
        .wire("3V3", "RV1.b")
        .wire("GND", "RV1.wiper RV1.a")
        .check();
    let message = only_error(&report, Rule::RailShort);
    assert!(message.contains("RV1 at 100%"), "{message}");
}

/// Both halves of a pot are never at zero together, so this is not a short.
#[test]
fn pot_across_the_supply_is_not_a_short() {
    let report = Bench::new()
        .pin("A0", Adc)
        .pot("RV1")
        .wire("3V3", "RV1.b")
        .wire("GND", "RV1.a")
        .wire("KNOB", "RV1.wiper U1.A0")
        .check();
    no_errors(&report);
}

// --- Voltage limits --------------------------------------------------------

#[test]
fn five_volts_directly_on_an_adc_pin() {
    let report = Bench::new()
        .pin("A0", Adc)
        .rail("5V", 5.0)
        .wire("5V", "U1.A0")
        .check();
    let message = only_error(&report, Rule::Overvoltage);
    assert!(
        message.contains("U1.A0") && message.contains("5.00 V"),
        "{message}"
    );
}

#[test]
fn pot_fed_from_five_volts() {
    let pot = |supply| {
        Bench::new()
            .pin("A0", Adc)
            .pot("RV1")
            .rail("SUPPLY", supply)
            .wire("SUPPLY", "RV1.b")
            .wire("GND", "RV1.a")
            .wire("KNOB", "RV1.wiper U1.A0")
            .check()
    };
    let message = only_error(&pot(5.0), Rule::Overvoltage);
    assert!(message.contains("RV1 at 100%"), "{message}");
    no_errors(&pot(3.3));
}

#[test]
fn cv_input_with_and_without_a_divider() {
    let cv = |series: f64, shunt: f64| {
        Bench::new()
            .pin("A0", Adc)
            .part(
                "CV1",
                "cv_source",
                json!({ "max_volts": 5.0, "output_ohms": 1.0 }),
            )
            .resistor("R1", series)
            .resistor("R2", shunt)
            .wire("CV", "CV1.tip R1.1")
            .wire("ADC", "R1.2 R2.1 U1.A0")
            .wire("GND", "CV1.sleeve R2.2")
            .check()
    };
    // 5 V * 20k / 30k = 3.33 V is just too much, 5 V * 18k / 28k = 3.21 V is fine.
    let message = only_error(&cv(10e3, 20e3), Rule::Overvoltage);
    assert!(message.contains("3.33 V"), "{message}");
    no_errors(&cv(10e3, 18e3));
}

#[test]
fn bipolar_cv_goes_negative() {
    let report = Bench::new()
        .pin("A0", Adc)
        .part(
            "LFO1",
            "cv_source",
            json!({ "min_volts": -3.0, "max_volts": 3.0 }),
        )
        .wire("CV", "LFO1.tip U1.A0")
        .wire("GND", "LFO1.sleeve")
        .check();
    let message = only_error(&report, Rule::NegativeVoltage);
    assert!(
        message.contains("-3.00 V") && message.contains("LFO1"),
        "{message}"
    );
}

/// The module's own pull-ups go to its supply, which is easy to overlook.
#[test]
fn display_on_five_volts_pulls_the_bus_to_five_volts() {
    let oled = |supply| {
        Bench::new()
            .pin("D11", I2cScl)
            .pin("D12", I2cSda)
            .part("DS1", "ssd1306", json!({ "onboard_pullup_ohms": 4700.0 }))
            .rail("SUPPLY", supply)
            .wire("SUPPLY", "DS1.vcc")
            .wire("GND", "DS1.gnd")
            .wire("SCL", "DS1.scl U1.D11")
            .wire("SDA", "DS1.sda U1.D12")
            .check()
    };
    let report = oled(5.0);
    only_error(&report, Rule::Overvoltage);
    assert_eq!(report.find(Rule::Overvoltage).count(), 2);
    no_errors(&oled(3.3));
}

#[test]
fn eurorack_level_overloads_the_codec_input() {
    let jack = |peak: f64| {
        Bench::new()
            .part("J1", "audio_jack", json!({ "peak_volts": peak }))
            .wire("IN", "J1.tip U1.AUDIO_IN_L")
            .wire("GND", "J1.sleeve")
            .check()
    };
    let report = jack(5.0);
    assert_eq!(
        error_codes(&report),
        [Rule::Overvoltage.code(), Rule::NegativeVoltage.code()],
        "{report}"
    );
    no_errors(&jack(1.414));
}

#[test]
fn coupling_capacitor_does_not_protect_the_codec_input() {
    let report = Bench::new()
        .part("J1", "audio_jack", json!({ "peak_volts": 5.0 }))
        .part("C1", "capacitor", json!({ "farads": 1e-5 }))
        .wire("JACK", "J1.tip C1.1")
        .wire("IN", "C1.2 U1.AUDIO_IN_L")
        .wire("GND", "J1.sleeve")
        .check();
    assert!(report.find(Rule::Overvoltage).next().is_some(), "{report}");
}

#[test]
fn five_volt_logic_needs_an_opt_in_and_a_tolerant_pin() {
    let relaxed = ErcOptions {
        allow_five_volt_digital_inputs: true,
    };
    let board = |pin: &str, config: PinConfig| {
        Bench::new()
            .pin_config(pin, config)
            .rail("5V", 5.0)
            .resistor("R1", 1_000.0)
            .wire("5V", "R1.1")
            .wire("SIGNAL", &format!("R1.2 U1.{pin}"))
    };

    let input = board("D7", PinConfig::new(GpioIn));
    only_error(&input.check(), Rule::Overvoltage);
    let report = input.check_with(relaxed);
    no_errors(&report);
    assert_eq!(warning_codes(&report), [Rule::FiveVoltInput.code()]);

    // D17 is one of the five pads that are not 5 V tolerant.
    let intolerant = board("D17", PinConfig::new(GpioIn));
    only_error(&intolerant.check_with(relaxed), Rule::Overvoltage);
    // Tolerance only applies to plain digital inputs without a pull.
    let analog = board("A0", PinConfig::new(Adc));
    only_error(&analog.check_with(relaxed), Rule::Overvoltage);
    let pulled = board("D7", PinConfig::with_pull(GpioIn, Pull::Down));
    only_error(&pulled.check_with(relaxed), Rule::Overvoltage);
}

// --- Output conflicts ------------------------------------------------------

#[test]
fn two_outputs_on_one_net() {
    let report = Bench::new()
        .pin("D7", GpioOut)
        .pin("D8", GpioOut)
        .wire("SIGNAL", "U1.D7 U1.D8")
        .check();
    let message = only_error(&report, Rule::OutputConflict);
    assert!(
        message.contains("U1.D7") && message.contains("U1.D8"),
        "{message}"
    );
}

#[test]
fn output_tied_to_a_supply_or_ground() {
    for net in ["3V3", "GND"] {
        let report = Bench::new().pin("D7", GpioOut).wire(net, "U1.D7").check();
        only_error(&report, Rule::OutputConflict);
    }
}

#[test]
fn button_grounds_an_output() {
    let button = |mode| {
        Bench::new()
            .pin_pull(
                "D7",
                mode,
                if mode == GpioIn { Pull::Up } else { Pull::None },
            )
            .part("SW1", "pushbutton", json!({}))
            .wire("BUTTON", "U1.D7 SW1.1")
            .wire("GND", "SW1.2")
            .check()
    };
    let message = only_error(&button(GpioOut), Rule::OutputConflict);
    assert!(message.contains("SW1 closed"), "{message}");
    no_errors(&button(GpioIn));
}

#[test]
fn a_part_output_against_an_mcu_output() {
    let report = Bench::new()
        .pin("D7", GpioOut)
        .part(
            "U2",
            "generic",
            json!({ "pins": [{ "name": "OUT", "role": { "output": { "min_volts": 0.0, "max_volts": 3.3 } } }] }),
        )
        .wire("SIGNAL", "U1.D7 U2.OUT")
        .check();
    only_error(&report, Rule::OutputConflict);
}

#[test]
fn left_and_right_audio_outputs_joined() {
    let report = Bench::new()
        .wire("MONO", "U1.AUDIO_OUT_L U1.AUDIO_OUT_R")
        .check();
    only_error(&report, Rule::OutputConflict);
}

#[test]
fn open_drain_outputs_may_share_a_pulled_up_line() {
    let report = Bench::new()
        .pin("D7", GpioOutOpenDrain)
        .pin("D8", GpioOutOpenDrain)
        .resistor("R1", 10e3)
        .wire("LINE", "U1.D7 U1.D8 R1.1")
        .wire("3V3", "R1.2")
        .check();
    no_errors(&report);
}

#[test]
fn open_drain_output_tied_to_the_supply() {
    let report = Bench::new()
        .pin("D7", GpioOutOpenDrain)
        .wire("3V3", "U1.D7")
        .check();
    only_error(&report, Rule::OutputConflict);
}

// --- Floating nodes --------------------------------------------------------

#[test]
fn configured_inputs_that_are_not_connected() {
    let report = Bench::new().pin("A0", Adc).pin("D7", GpioIn).check();
    only_error(&report, Rule::FloatingInput);
    assert_eq!(report.find(Rule::FloatingInput).count(), 2);
}

#[test]
fn button_without_a_pull_resistor() {
    let button = |pull| {
        Bench::new()
            .pin_pull("D7", GpioIn, pull)
            .part("SW1", "pushbutton", json!({}))
            .wire("BUTTON", "U1.D7 SW1.1")
            .wire("GND", "SW1.2")
    };
    let message = only_error(&button(Pull::None).check(), Rule::FloatingInput);
    assert!(message.contains("while SW1 is open"), "{message}");
    no_errors(&button(Pull::Up).check());

    let external = button(Pull::None)
        .resistor("R1", 10e3)
        .wire("BUTTON", "R1.1")
        .wire("3V3", "R1.2");
    no_errors(&external.check());
}

#[test]
fn input_behind_a_capacitor() {
    let report = Bench::new()
        .pin("A0", Adc)
        .part("C1", "capacitor", json!({ "farads": 1e-7 }))
        .wire("3V3", "C1.1")
        .wire("SIGNAL", "C1.2 U1.A0")
        .check();
    let message = only_error(&report, Rule::FloatingInput);
    assert!(message.contains("C1, which blocks DC"), "{message}");
}

#[test]
fn two_inputs_connected_only_to_each_other() {
    let report = Bench::new()
        .pin("D7", GpioIn)
        .pin("D8", GpioIn)
        .wire("SIGNAL", "U1.D7 U1.D8")
        .check();
    only_error(&report, Rule::FloatingInput);
}

fn i2c_display() -> Bench {
    Bench::new()
        .pin("D11", I2cScl)
        .pin("D12", I2cSda)
        .part("DS1", "ssd1306", json!({}))
        .wire("3V3", "DS1.vcc")
        .wire("GND", "DS1.gnd")
        .wire("SCL", "DS1.scl U1.D11")
        .wire("SDA", "DS1.sda U1.D12")
}

fn with_pullups(bench: Bench) -> Bench {
    bench
        .resistor("R1", 4_700.0)
        .resistor("R2", 4_700.0)
        .wire("3V3", "R1.1 R2.1")
        .wire("SCL", "R1.2")
        .wire("SDA", "R2.2")
}

#[test]
fn i2c_bus_without_pullups() {
    let report = i2c_display().check();
    only_error(&report, Rule::MissingPullup);
    assert_eq!(
        report.find(Rule::MissingPullup).count(),
        2,
        "one per line, not per pin"
    );
    no_errors(&with_pullups(i2c_display()).check());
}

#[test]
fn i2c_bus_pulled_down_instead_of_up() {
    let report = i2c_display()
        .resistor("R1", 4_700.0)
        .resistor("R2", 4_700.0)
        .wire("GND", "R1.1 R2.1")
        .wire("SCL", "R1.2")
        .wire("SDA", "R2.2")
        .check();
    only_error(&report, Rule::MissingPullup);
}

// --- Supplies --------------------------------------------------------------

#[test]
fn mcu_supply_range() {
    let vin = |volts| {
        Bench::new()
            .rail("VIN", volts)
            .wire("VIN", "U1.VIN")
            .check()
    };
    only_error(&vin(3.3), Rule::SupplyOutOfRange);
    only_error(&vin(24.0), Rule::SupplyOutOfRange);
    only_error(&vin(-9.0), Rule::SupplyOutOfRange);
    for volts in [5.0, 9.0, 12.0, 17.0] {
        no_errors(&vin(volts));
    }
}

#[test]
fn part_supply_range() {
    let sensor = |volts| {
        Bench::new()
            .part("U2", "spi_device", json!({}))
            .pin("D7", SpiCs)
            .pin("D8", SpiSck)
            .pin("D9", SpiMiso)
            .pin("D10", SpiMosi)
            .rail("SUPPLY", volts)
            .wire("SUPPLY", "U2.vcc")
            .wire("GND", "U2.gnd")
            .wire("CS", "U1.D7 U2.cs")
            .wire("SCK", "U1.D8 U2.sck")
            .wire("MISO", "U1.D9 U2.miso")
            .wire("MOSI", "U1.D10 U2.mosi")
            .check()
    };
    only_error(&sensor(5.0), Rule::SupplyOutOfRange);
    only_error(&sensor(1.8), Rule::SupplyOutOfRange);
    no_errors(&sensor(3.3));
}

#[test]
fn part_without_supply_or_ground() {
    let mut no_supply = with_pullups(i2c_display());
    no_supply
        .board
        .nets
        .iter_mut()
        .for_each(|n| n.pins.retain(|p| p.to_string() != "DS1.vcc"));
    only_error(&no_supply.check(), Rule::UnpoweredPart);

    let mut no_ground = with_pullups(i2c_display());
    no_ground
        .board
        .nets
        .iter_mut()
        .for_each(|n| n.pins.retain(|p| p.to_string() != "DS1.gnd"));
    only_error(&no_ground.check(), Rule::UnpoweredPart);
}

#[test]
fn power_switch_in_the_supply_line_is_fine() {
    let report = Bench::new()
        .part("SW1", "pushbutton", json!({}))
        .rail("BATTERY", 9.0)
        .wire("BATTERY", "SW1.1")
        .wire("VIN", "SW1.2 U1.VIN")
        .check();
    no_errors(&report);
}

#[test]
fn analog_and_digital_ground_must_be_joined() {
    only_error(&Bench::bare().check(), Rule::GroundsNotJoined);
    let split = Bench::bare().wire("GND", "U1.DGND").wire("AGND", "U1.AGND");
    only_error(&split.check(), Rule::GroundsNotJoined);
    let link = split
        .resistor("R1", 0.0)
        .wire("GND", "R1.1")
        .wire("AGND", "R1.2");
    no_errors(&link.check());
}

#[test]
fn external_supply_without_a_common_ground() {
    let report = Bench::new()
        .resistor("R1", 1e3)
        .rail("BENCH_GND", 0.0)
        .wire("BENCH_GND", "R1.1")
        .wire("GND", "R1.2")
        .check();
    let message = only_error(&report, Rule::GroundsNotJoined);
    assert!(message.contains("BENCH_GND"), "{message}");
}

// --- LEDs ------------------------------------------------------------------

#[test]
fn led_without_a_resistor() {
    let from_supply = Bench::new()
        .part("D1", "led", json!({}))
        .wire("3V3", "D1.anode")
        .wire("GND", "D1.cathode");
    only_error(&from_supply.check(), Rule::LedWithoutResistor);

    let from_pin = Bench::new()
        .pin("D7", GpioOut)
        .part("D1", "led", json!({}))
        .wire("LED", "U1.D7 D1.anode")
        .wire("GND", "D1.cathode");
    only_error(&from_pin.check(), Rule::LedWithoutResistor);
}

#[test]
fn rgb_led_without_resistors() {
    let bench = |ohms: f64| {
        Bench::new()
            .part("D1", "rgb_led", json!({ "series_ohms": ohms }))
            .wire("3V3", "D1.common")
            .wire("GND", "D1.red")
    };
    only_error(&bench(0.0).check(), Rule::LedWithoutResistor);
    no_errors(&bench(330.0).check());
}

#[test]
fn led_with_a_resistor_on_either_side() {
    let high_side = Bench::new()
        .pin("D7", GpioOut)
        .part("D1", "led", json!({}))
        .resistor("R1", 330.0)
        .wire("DRIVE", "U1.D7 R1.1")
        .wire("LED", "R1.2 D1.anode")
        .wire("GND", "D1.cathode");
    no_errors(&high_side.check());

    let low_side = Bench::new()
        .part("D1", "led", json!({}))
        .resistor("R1", 330.0)
        .wire("3V3", "D1.anode")
        .wire("LED", "D1.cathode R1.1")
        .wire("GND", "R1.2");
    no_errors(&low_side.check());
}

#[test]
fn led_dimmer_pot_without_a_fixed_resistor() {
    let report = Bench::new()
        .part("D1", "led", json!({}))
        .pot("RV1")
        .wire("3V3", "RV1.a")
        .wire("LED", "RV1.wiper D1.anode")
        .wire("GND", "D1.cathode")
        .check();
    only_error(&report, Rule::LedWithoutResistor);
}

// --- Pin configuration and buses -------------------------------------------

#[test]
fn modes_the_pin_does_not_support() {
    let knob_on = |pin: &str| {
        Bench::new()
            .pin(pin, Adc)
            .pot("RV1")
            .wire("3V3", "RV1.b")
            .wire("GND", "RV1.a")
            .wire("KNOB", &format!("RV1.wiper U1.{pin}"))
            .check()
    };
    let message = only_error(&knob_on("D0"), Rule::UnsupportedPinMode);
    assert!(message.contains("use one of A0, A1"), "{message}");
    no_errors(&knob_on("D15"));

    let dac = Bench::new().pin("A0", Dac).check();
    let message = only_error(&dac, Rule::UnsupportedPinMode);
    assert!(message.ends_with("use one of A7, A8"), "{message}");

    let audio = Bench::new().pin("AUDIO_OUT_L", GpioOut).check();
    only_error(&audio, Rule::UnsupportedPinMode);
}

#[test]
fn peripheral_that_does_not_reach_the_pin() {
    let on = |peripheral: &str| {
        let config = PinConfig {
            peripheral: Some(peripheral.into()),
            ..PinConfig::new(Pwm)
        };
        Bench::new().pin_config("D9", config).check()
    };
    no_errors(&on("TIM3"));
    let message = only_error(&on("TIM4"), Rule::UnsupportedPinMode);
    assert!(message.contains("D11, D12, D13, D14"), "{message}");
}

#[test]
fn internal_pull_in_a_mode_without_one() {
    let bench = i2c_display()
        .pin_pull("D11", I2cScl, Pull::Up)
        .pin_pull("D12", I2cSda, Pull::Up);
    // The pull is ignored, so the bus still lacks pull-ups.
    let report = bench.check();
    assert_eq!(
        error_codes(&report),
        [Rule::MissingPullup.code(), Rule::UnsupportedPinMode.code()],
        "{report}"
    );
    only_error(&with_pullups(bench).check(), Rule::UnsupportedPinMode);
}

#[test]
fn one_timer_channel_on_two_pins() {
    let pwm = |a: &str, b: &str| Bench::new().pin(a, Pwm).pin(b, Pwm).check();
    let message = only_error(&pwm("D9", "D19"), Rule::PeripheralConflict);
    assert!(message.contains("TIM3_CH1"), "{message}");
    no_errors(&pwm("D9", "D10"));
}

#[test]
fn swapped_i2c_lines() {
    let report = with_pullups(i2c_display())
        .pin("D11", I2cScl)
        .pin("D12", I2cSda);
    no_errors(&report.check());

    let swapped = with_pullups(
        Bench::new()
            .pin("D11", I2cScl)
            .pin("D12", I2cSda)
            .part("DS1", "ssd1306", json!({}))
            .wire("3V3", "DS1.vcc")
            .wire("GND", "DS1.gnd")
            .wire("SCL", "DS1.scl U1.D12")
            .wire("SDA", "DS1.sda U1.D11"),
    );
    let report = swapped.check();
    only_error(&report, Rule::BusMiswired);
    assert_eq!(report.find(Rule::BusMiswired).count(), 2);
}

#[test]
fn i2c_lines_on_different_peripherals() {
    let sda = PinConfig {
        peripheral: Some("I2C4".into()),
        ..PinConfig::new(I2cSda)
    };
    let report = with_pullups(i2c_display()).pin_config("D12", sda).check();
    let message = only_error(&report, Rule::BusMiswired);
    assert!(message.contains("scl on I2C1, sda on I2C4"), "{message}");
}

#[test]
fn duplicate_i2c_addresses() {
    let second_display = |address: u8| {
        with_pullups(i2c_display())
            .part("DS2", "ssd1306", json!({ "address": address }))
            .wire("3V3", "DS2.vcc")
            .wire("GND", "DS2.gnd")
            .wire("SCL", "DS2.scl")
            .wire("SDA", "DS2.sda")
            .check()
    };
    let message = only_error(&second_display(0x3C), Rule::I2cAddressConflict);
    assert!(
        message.contains("DS1 and DS2") && message.contains("0x3c"),
        "{message}"
    );
    no_errors(&second_display(0x3D));
}

// --- Warnings --------------------------------------------------------------

#[test]
fn wired_pin_without_a_mode() {
    let report = Bench::new()
        .resistor("R1", 1e3)
        .wire("X", "U1.D7 R1.1")
        .wire("GND", "R1.2")
        .check();
    no_errors(&report);
    assert_eq!(warning_codes(&report), [Rule::UnconfiguredPin.code()]);
}

#[test]
fn unconfigured_pins_are_still_protected_from_overvoltage() {
    let report = Bench::new().rail("5V", 5.0).wire("5V", "U1.D7").check();
    only_error(&report, Rule::Overvoltage);
}

#[test]
fn nets_that_go_nowhere() {
    let report = Bench::new().wire("EMPTY", "").wire("3V3", "").check();
    no_errors(&report);
    assert_eq!(warning_codes(&report), [Rule::DanglingNet.code()]);
    assert_eq!(report.find(Rule::DanglingNet).count(), 2);
}

// --- Reporting -------------------------------------------------------------

#[test]
fn independent_faults_are_all_reported_with_their_locations() {
    let report = Bench::new()
        .pin("A0", Adc)
        .pin("D7", GpioIn)
        .rail("5V", 5.0)
        .wire("5V", "U1.A0")
        .wire("GND", "U1.3V3D")
        .check();
    let codes: BTreeSet<_> = error_codes(&report).into_iter().collect();
    assert_eq!(
        codes,
        BTreeSet::from(["rail_short", "overvoltage", "floating_input"])
    );

    let overvoltage = report.find(Rule::Overvoltage).next().unwrap();
    assert_eq!(overvoltage.nets, ["5V"]);
    assert_eq!(overvoltage.pins[0].to_string(), "U1.A0");
}

/// Keeps this file honest: a new rule needs a test that mentions it.
#[test]
fn every_rule_is_exercised_here() {
    let source = include_str!("faults.rs");
    for rule in Rule::ALL {
        let name = format!("Rule::{rule:?}");
        assert!(source.contains(&name), "no test for {name}");
    }
}
