//! Interprets component values and power-net names.

use crate::parts::Taper;

/// Reads a resistance or capacitance such as `4k7`, `100nF`, `2.2 uF` or `220R`.
pub fn parse_quantity(text: &str) -> Option<f64> {
    let text = text.trim();
    let digits_end = text
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(text.len());
    let (whole, rest) = text.split_at(digits_end);
    let mut rest = rest.trim_start().chars();
    let multiplier = match rest.next() {
        None => 1.0,
        Some('p') => 1e-12,
        Some('n') => 1e-9,
        Some('u' | '\u{b5}' | '\u{3bc}') => 1e-6,
        Some('m') => 1e-3,
        Some('k' | 'K') => 1e3,
        Some('M') => 1e6,
        Some('R' | 'r' | 'F' | '\u{3a9}' | '\u{2126}') => 1.0,
        // A tolerance, voltage rating or similar follows the bare number.
        Some('/' | ',') => return whole.parse().ok(),
        Some(_) if text[digits_end..].trim().eq_ignore_ascii_case("ohm") => 1.0,
        Some(_) => return None,
    };
    // `4k7` puts the decimal point where the multiplier is.
    let rest = rest.as_str();
    let fraction_len = rest.chars().take_while(char::is_ascii_digit).count();
    let number = if fraction_len > 0 && !whole.contains('.') {
        format!("{whole}.{}", &rest[..fraction_len])
    } else {
        whole.to_owned()
    };
    Some(number.parse::<f64>().ok()? * multiplier)
}

/// Reads a potentiometer value, honouring the usual taper letters: `B10K` is
/// linear, `A100K` logarithmic, `C10K` reverse logarithmic.
pub fn parse_pot(text: &str) -> Option<(f64, Taper)> {
    let text = text.trim();
    let taper = match text.chars().next()? {
        'A' | 'a' => Taper::Log,
        'B' | 'b' => Taper::Linear,
        'C' | 'c' => Taper::ReverseLog,
        _ => return Some((parse_quantity(text)?, Taper::Linear)),
    };
    Some((parse_quantity(&text[1..])?, taper))
}

/// Voltage implied by a power-net name such as `GND`, `+3V3`, `+5V` or `-12V`.
///
/// Sheet-local labels (`/5V_SENSE`) are signals, not rails.
pub fn rail_volts(net: &str) -> Option<f64> {
    let upper = net.to_ascii_uppercase();
    if matches!(
        upper.as_str(),
        "GND" | "GNDA" | "GNDD" | "GNDREF" | "AGND" | "DGND" | "VSS" | "0V"
    ) {
        return Some(0.0);
    }
    let (sign, rest) = match upper.strip_prefix('-') {
        Some(rest) => (-1.0, rest),
        None => (1.0, upper.strip_prefix('+').unwrap_or(&upper)),
    };
    let (whole, fraction) = rest.split_once('V')?;
    // Analog and digital variants of a rail carry a suffix, as in `+3V3A`.
    let fraction = fraction.trim_end_matches(['A', 'D', 'P']);
    let is_number = |s: &str| s.chars().all(|c| c.is_ascii_digit() || c == '.');
    if whole.is_empty() || !is_number(whole) || !is_number(fraction) {
        return None;
    }
    let number = if fraction.is_empty() {
        whole.to_owned()
    } else {
        format!("{whole}.{fraction}")
    };
    Some(sign * number.parse::<f64>().ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantities() {
        let cases = [
            ("10k", 10e3),
            ("4k7", 4.7e3),
            ("4.7K", 4.7e3),
            ("220", 220.0),
            ("220R", 220.0),
            ("4R7", 4.7),
            ("0", 0.0),
            ("1M", 1e6),
            ("10k\u{3a9}", 10e3),
            ("100 ohm", 100.0),
            ("10k 1%", 10e3),
            ("220/0.25W", 220.0),
            ("100nF", 100e-9),
            ("4u7", 4.7e-6),
            ("2.2 uF", 2.2e-6),
            ("10\u{b5}F", 10e-6),
            ("22pF", 22e-12),
        ];
        for (text, expected) in cases {
            let value = parse_quantity(text).unwrap_or_else(|| panic!("{text}"));
            assert!(
                (value - expected).abs() <= expected * 1e-9,
                "{text}: {value}"
            );
        }
        for text in ["", "DNP", "k", "abc", "1.2.3", "10 bananas"] {
            assert_eq!(parse_quantity(text), None, "{text}");
        }
    }

    #[test]
    fn pots() {
        assert_eq!(parse_pot("B10K"), Some((10e3, Taper::Linear)));
        assert_eq!(parse_pot("A100k"), Some((100e3, Taper::Log)));
        assert_eq!(parse_pot("C50K"), Some((50e3, Taper::ReverseLog)));
        assert_eq!(parse_pot("10k"), Some((10e3, Taper::Linear)));
        assert_eq!(parse_pot("R_Potentiometer"), None);
    }

    #[test]
    fn rails() {
        let cases = [
            ("GND", 0.0),
            ("AGND", 0.0),
            ("+3V3", 3.3),
            ("+3.3V", 3.3),
            ("+3V3A", 3.3),
            ("+5V", 5.0),
            ("5V", 5.0),
            ("-12V", -12.0),
            ("+12VA", 12.0),
        ];
        for (net, expected) in cases {
            assert_eq!(rail_volts(net), Some(expected), "{net}");
        }
        for net in [
            "/5V_SENSE",
            "/+5V",
            "CV_IN",
            "VIN",
            "VCC",
            "Net-(R1-Pad1)",
            "V",
            "5V_USB",
        ] {
            assert_eq!(rail_volts(net), None, "{net}");
        }
    }
}
