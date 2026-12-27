//! Electrosmith Daisy Seed (STM32H750) pin map.
//!
//! Pad order, voltage limits and 5 V tolerance come from the Daisy Seed
//! datasheet v1.1.5, tables 1 to 3:
//! <https://daisy.nyc3.cdn.digitaloceanspaces.com/products/seed/Daisy_Seed_datasheet_v1-1-5.pdf>
//!
//! Peripheral routing follows what libDaisy accepts at run time rather than
//! everything the STM32 could do (`src/per/{i2c,spi,uart,pwm}.cpp`), because
//! firmware that asks libDaisy for any other pin fails to initialise:
//! <https://github.com/electro-smith/libDaisy>

use std::sync::LazyLock;

use crate::mcu::{AltFunction, McuPin, McuPinKind, McuProfile, PinMode};

/// Profile for the 40-pin Daisy Seed (Rev4, Rev5/1.1 and Rev7/1.2 share it).
#[derive(Debug, Clone, Copy, Default)]
pub struct DaisySeed;

impl McuProfile for DaisySeed {
    fn id(&self) -> &str {
        "daisy_seed"
    }

    fn display_name(&self) -> &str {
        "Electrosmith Daisy Seed"
    }

    fn pins(&self) -> &[McuPin] {
        &PINS
    }

    /// "For all applications, AGND must be connected to DGND" (datasheet, fig. 1.1).
    fn required_ties(&self) -> &[(&'static str, &'static str)] {
        &[("AGND", "DGND")]
    }

    /// Port times 16 plus pin, so `PA0` is 0 and `PB12` is 28.
    fn user_led(&self) -> Option<u16> {
        // PC7
        Some(2 * 16 + 7)
    }

    fn gpio_number(&self, pin: usize) -> Option<u16> {
        let port_name = |alias: &String| {
            let mut chars = alias.strip_prefix('P')?.chars();
            let port = chars.next().filter(|c| ('A'..='K').contains(c))?;
            let pin = chars.as_str().parse::<u16>().ok().filter(|&p| p < 16)?;
            Some((port as u16 - 'A' as u16) * 16 + pin)
        };
        self.pins().get(pin)?.aliases.iter().find_map(port_name)
    }
}

/// Codec full scale: 3.6 Vpp at the inputs, 1 Vrms at the outputs.
const AUDIO_IN_MAX: f64 = 1.8;
const AUDIO_OUT_PEAK: f64 = std::f64::consts::SQRT_2;

static PINS: LazyLock<Vec<McuPin>> = LazyLock::new(|| {
    let ft = true; // 5 V tolerant
    let tt = false; // 3.3 V only
    vec![
        io(1, "D0", "PB12", ft, "UART5_RX SPI2_CS"),
        io(2, "D1", "PC11", ft, "USART3_RX UART4_RX SPI3_MISO"),
        io(3, "D2", "PC10", ft, "USART3_TX UART4_TX SPI3_SCK"),
        io(4, "D3", "PC9", ft, "TIM3_CH4"),
        io(5, "D4", "PC8", ft, "TIM3_CH3"),
        io(6, "D5", "PD2", ft, "UART5_RX"),
        io(7, "D6", "PC12", ft, "UART5_TX SPI3_MOSI"),
        io(8, "D7", "PG10", ft, "SPI1_CS"),
        io(9, "D8", "PG11", ft, "SPI1_SCK"),
        io(
            10,
            "D9",
            "PB4",
            ft,
            "SPI1_MISO SPI3_MISO SPI6_MISO SPI2_CS UART7_TX TIM3_CH1",
        ),
        io(
            11,
            "D10",
            "PB5",
            ft,
            "SPI1_MOSI SPI3_MOSI SPI6_MOSI UART5_RX TIM3_CH2",
        ),
        io(12, "D11", "PB8", ft, "I2C1_SCL I2C4_SCL UART4_RX TIM4_CH3"),
        io(
            13,
            "D12",
            "PB9",
            ft,
            "I2C1_SDA I2C4_SDA UART4_TX SPI2_CS TIM4_CH4",
        ),
        io(
            14,
            "D13",
            "PB6",
            ft,
            "USART1_TX LPUART1_TX UART5_TX I2C1_SCL I2C4_SCL TIM4_CH1",
        ),
        io(
            15,
            "D14",
            "PB7",
            ft,
            "USART1_RX LPUART1_RX I2C1_SDA I2C4_SDA TIM4_CH2",
        ),
        audio_in(16, "AUDIO_IN_L", "IN_L"),
        audio_in(17, "AUDIO_IN_R", "IN_R"),
        audio_out(18, "AUDIO_OUT_L", "OUT_L"),
        audio_out(19, "AUDIO_OUT_R", "OUT_R"),
        pad(20, "AGND", &[], McuPinKind::Ground),
        pad(
            21,
            "3V3A",
            &["+3V3A", "3V3_A"],
            McuPinKind::PowerOut { volts: 3.3 },
        ),
        analog(22, 0, "D15", "PC0", ft, ""),
        analog(23, 1, "D16", "PA3", ft, "USART2_RX TIM5_CH4"),
        analog(24, 2, "D17", "PB1", tt, "TIM3_CH4"),
        analog(25, 3, "D18", "PA7", tt, "SPI1_MOSI SPI6_MOSI TIM3_CH2"),
        analog(26, 4, "D19", "PA6", ft, "SPI1_MISO SPI6_MISO TIM3_CH1"),
        analog(27, 5, "D20", "PC1", ft, "SPI2_MOSI"),
        analog(28, 6, "D21", "PC4", tt, ""),
        analog(29, 7, "D22", "PA5", tt, "DAC1_OUT2 SPI1_SCK SPI6_SCK"),
        analog(30, 8, "D23", "PA4", tt, "DAC1_OUT1 SPI1_CS SPI3_CS SPI6_CS"),
        analog(31, 9, "D24", "PA1", ft, "UART4_RX TIM5_CH2"),
        analog(32, 10, "D25", "PA0", ft, "UART4_TX TIM5_CH1"),
        io(33, "D26", "PD11", ft, ""),
        io(34, "D27", "PG9", ft, "USART6_RX SPI1_MISO"),
        analog(35, 11, "D28", "PA2", ft, "USART2_TX TIM5_CH3"),
        io(36, "D29", "PB14", ft, "USART1_TX SPI2_MISO"),
        io(37, "D30", "PB15", ft, "USART1_RX SPI2_MOSI"),
        pad(
            38,
            "3V3D",
            &["+3V3D", "3V3_D"],
            McuPinKind::PowerOut { volts: 3.3 },
        ),
        pad(
            39,
            "VIN",
            &[],
            McuPinKind::PowerIn {
                min_volts: 5.0,
                max_volts: 17.0,
            },
        ),
        pad(40, "DGND", &["GND"], McuPinKind::Ground),
    ]
});

fn pad(number: u8, name: &str, aliases: &[&str], kind: McuPinKind) -> McuPin {
    McuPin {
        pad: number.to_string(),
        name: name.to_owned(),
        aliases: aliases.iter().map(|&a| a.to_owned()).collect(),
        kind,
        functions: Vec::new(),
    }
}

fn audio_in(number: u8, name: &str, alias: &str) -> McuPin {
    let kind = McuPinKind::AudioIn {
        max_abs_volts: AUDIO_IN_MAX,
    };
    pad(number, name, &[alias], kind)
}

fn audio_out(number: u8, name: &str, alias: &str) -> McuPin {
    let kind = McuPinKind::AudioOut {
        peak_volts: AUDIO_OUT_PEAK,
    };
    pad(number, name, &[alias], kind)
}

fn io(number: u8, name: &str, port: &str, five_volt_tolerant: bool, functions: &str) -> McuPin {
    let kind = McuPinKind::Io {
        max_volts: 3.3,
        five_volt_tolerant,
    };
    McuPin {
        functions: functions.split_whitespace().map(function).collect(),
        ..pad(number, name, &[port], kind)
    }
}

fn analog(number: u8, channel: u8, digital: &str, port: &str, ft: bool, functions: &str) -> McuPin {
    let mut pin = io(number, &format!("A{channel}"), port, ft, functions);
    pin.aliases.push(digital.to_owned());
    pin.functions.push(AltFunction {
        mode: PinMode::Adc,
        peripheral: "ADC".to_owned(),
        signal: channel.to_string(),
    });
    pin
}

fn function(name: &str) -> AltFunction {
    let (peripheral, signal) = name.split_once('_').expect("PERIPHERAL_SIGNAL");
    let mode = match (peripheral.trim_end_matches(char::is_numeric), signal) {
        ("I2C", "SCL") => PinMode::I2cScl,
        ("I2C", "SDA") => PinMode::I2cSda,
        ("SPI", "SCK") => PinMode::SpiSck,
        ("SPI", "MOSI") => PinMode::SpiMosi,
        ("SPI", "MISO") => PinMode::SpiMiso,
        ("SPI", "CS") => PinMode::SpiCs,
        ("UART" | "USART" | "LPUART", "TX") => PinMode::UartTx,
        ("UART" | "USART" | "LPUART", "RX") => PinMode::UartRx,
        ("TIM", _) => PinMode::Pwm,
        ("DAC", _) => PinMode::Dac,
        _ => unreachable!("unknown function {name} in the Daisy Seed pin table"),
    };
    AltFunction {
        mode,
        peripheral: peripheral.to_owned(),
        signal: signal.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    fn pin(name: &str) -> &'static McuPin {
        &PINS[DaisySeed.find_pin(name).expect(name)]
    }

    #[test]
    fn has_forty_pads_in_physical_order() {
        assert_eq!(PINS.len(), 40);
        for (i, pin) in PINS.iter().enumerate() {
            assert_eq!(pin.pad, (i + 1).to_string());
        }
    }

    #[test]
    fn every_name_is_unambiguous() {
        let mut seen = HashSet::new();
        for pin in PINS.iter() {
            for name in [&pin.pad, &pin.name].into_iter().chain(&pin.aliases) {
                assert!(seen.insert(name.to_ascii_uppercase()), "duplicate {name}");
            }
        }
    }

    /// Mirrors the `daisy::seed` constants in libDaisy's `daisy_seed.h`.
    #[test]
    fn digital_names_match_libdaisy_ports() {
        let ports = [
            "PB12", "PC11", "PC10", "PC9", "PC8", "PD2", "PC12", "PG10", "PG11", "PB4", "PB5",
            "PB8", "PB9", "PB6", "PB7", "PC0", "PA3", "PB1", "PA7", "PA6", "PC1", "PC4", "PA5",
            "PA4", "PA1", "PA0", "PD11", "PG9", "PA2", "PB14", "PB15",
        ];
        for (i, port) in ports.iter().enumerate() {
            assert_eq!(
                DaisySeed.find_pin(&format!("D{i}")),
                DaisySeed.find_pin(port),
                "D{i} should be {port}"
            );
        }
    }

    #[test]
    fn analog_names_match_libdaisy() {
        let digital = [15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 28];
        for (a, d) in digital.iter().enumerate() {
            let pin = pin(&format!("A{a}"));
            assert!(pin.matches(&format!("D{d}")), "A{a} should be D{d}");
            assert_eq!(
                pin.function(PinMode::Adc, None).unwrap().signal,
                a.to_string()
            );
        }
        let adc_pins = PINS
            .iter()
            .filter(|p| p.function(PinMode::Adc, None).is_some());
        assert_eq!(adc_pins.count(), 12);
    }

    #[test]
    fn only_the_five_documented_pads_lack_5v_tolerance() {
        let intolerant: Vec<_> = PINS
            .iter()
            .filter(|p| {
                matches!(
                    p.kind,
                    McuPinKind::Io {
                        five_volt_tolerant: false,
                        ..
                    }
                )
            })
            .map(|p| p.pad.as_str())
            .collect();
        assert_eq!(intolerant, ["24", "25", "28", "29", "30"]);
    }

    #[test]
    fn gpio_numbers_are_port_times_16_plus_pin() {
        let number = |name| DaisySeed.gpio_number(DaisySeed.find_pin(name).unwrap());
        assert_eq!(number("PA0"), Some(0));
        assert_eq!(number("D0"), Some(16 + 12));
        assert_eq!(number("D27"), Some(6 * 16 + 9));
        assert_eq!(number("VIN"), None);
        assert_eq!(number("AUDIO_IN_L"), None);
        let gpios = (0..PINS.len()).filter_map(|p| DaisySeed.gpio_number(p));
        assert_eq!(gpios.collect::<HashSet<_>>().len(), 31);
    }

    #[test]
    fn buses_are_counted_from_zero() {
        for (name, index) in [("I2C1", 0), ("I2C4", 3), ("SPI6", 5), ("UART4", 3)] {
            assert_eq!(DaisySeed.bus_index(name), Some(index), "{name}");
        }
        assert_eq!(DaisySeed.bus_index("I2C"), None);
    }

    #[test]
    fn functions_can_be_restricted_to_a_peripheral() {
        let d11 = pin("D11");
        assert_eq!(
            d11.function(PinMode::I2cScl, None).unwrap().peripheral,
            "I2C1"
        );
        assert_eq!(
            d11.function(PinMode::I2cScl, Some("i2c4"))
                .unwrap()
                .peripheral,
            "I2C4"
        );
        assert!(d11.function(PinMode::I2cScl, Some("I2C2")).is_none());
        assert!(d11.function(PinMode::I2cSda, None).is_none());
    }

    #[test]
    fn recognises_kicad_part_names() {
        for part in ["Daisy_Seed", "DaisySeed", "ES_Daisy_Seed_Rev7"] {
            assert!(DaisySeed.matches_kicad_part(part), "{part}");
        }
        assert!(!DaisySeed.matches_kicad_part("Raspberry_Pi_Pico"));
    }
}
