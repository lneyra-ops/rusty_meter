use crate::multimeter::MeterMode;

/// Compact XDM1041/1241 `MEAS?` open-line value, and the Victor OL flag.
/// This is *not* a universal ceiling: 1 GΩ / 1 GHz are valid on other meters.
pub const METER_OVERLOAD_VALUE: f64 = 1e9;

/// Firmware sentinels such as XDM1051 `~1e31` / Keysight `9.9e37`.
/// Below this, GΩ and GHz readings must still graph as numbers.
pub const SCPI_OVERLOAD_MAGNITUDE: f64 = 1e20;

/// Open/OL: huge SCPI sentinels in any mode, or the 1041 `1e9` flag in ohms-family modes.
pub fn is_meter_overload(value: f64, mode: MeterMode) -> bool {
    if !value.is_finite() {
        return true;
    }
    let mag = value.abs();
    if mag >= SCPI_OVERLOAD_MAGNITUDE {
        return true;
    }
    mag == METER_OVERLOAD_VALUE
        && matches!(
            mode,
            MeterMode::Diod | MeterMode::Cont | MeterMode::Res | MeterMode::Fres
        )
}

pub fn format_measurement(
    value: f64,
    max_digits: usize,
    sci_threshold_high: f64,
    sci_threshold_low: f64,
    meter_mode: &MeterMode,
    auto_scale_units: bool,
    lcd_override: Option<(&str, &str)>,
) -> (String, String) {
    if value.is_nan() {
        return ("    NaN".to_string(), "".to_string());
    }

    if is_meter_overload(value, *meter_mode) {
        return ("OL".to_string(), "".to_string());
    }

    // Victor 6000-count meters: show wire-decoded LCD text (4 digits), unit from annunciator.
    if let Some((lcd, unit)) = lcd_override {
        if !lcd.is_empty() {
            return (
                format!("{:>width$}", lcd, width = max_digits),
                unit.to_string(),
            );
        }
    }

    let abs_value = value.abs();
    let mut display_value = value;
    let mut display_unit = meter_mode.default_unit().to_string();

    // Adjust value and unit based on mode and magnitude. The unit follows the
    // OWON XDM ranges, so the app shows the same unit as the meter's screen:
    // V: 50 mV / 500 mV / 5 V …, Ω: 500 Ω / 5 kΩ … 50 MΩ (never mΩ),
    // A: 500 µA / 5 mA … 500 mA / 5 A, F: 50 nF / 500 nF / 5 µF … 50 mF.
    // A range reads up to 10 % over its size, hence the 550 / 0.55 limits.
    if auto_scale_units {
        match meter_mode {
            MeterMode::Vdc | MeterMode::Vac if abs_value < 0.55 => {
                display_value = value * 1000.0;
                display_unit = if matches!(meter_mode, MeterMode::Vdc) {
                    "mVDC"
                } else {
                    "mVAC"
                }
                .to_string();
            }
            MeterMode::Adc | MeterMode::Aac if abs_value < 0.55 => {
                display_value = value * 1000.0;
                display_unit = if matches!(meter_mode, MeterMode::Adc) {
                    "mADC"
                } else {
                    "mAAC"
                }
                .to_string();
            }
            MeterMode::Res | MeterMode::Fres => {
                if abs_value >= 550_000.0 {
                    display_value = value / 1_000_000.0;
                    display_unit = "MOhm".to_string();
                } else if abs_value >= 550.0 {
                    display_value = value / 1_000.0;
                    display_unit = "kOhm".to_string();
                }
            }
            MeterMode::Cap => {
                if abs_value >= 0.000_55 {
                    display_value = value * 1000.0;
                    display_unit = "mF".to_string();
                } else if abs_value >= 0.000_000_55 {
                    display_value = value * 1_000_000.0;
                    display_unit = "μF".to_string();
                } else if abs_value > 0.0 {
                    display_value = value * 1_000_000_000.0;
                    display_unit = "nF".to_string();
                }
            }
            MeterMode::Per if abs_value < 1.0 => {
                display_value = value * 1000.0;
                display_unit = "ms".to_string();
            }
            _ => {}
        }
    }

    let abs_display_value = display_value.abs();

    // Format the value
    let formatted_value = if abs_display_value >= sci_threshold_high
        || (abs_display_value < sci_threshold_low && abs_display_value > 0.0)
    {
        format!("{:>width$.3e}", display_value, width = max_digits)
    } else {
        let precision = if abs_display_value >= 1000.0 {
            2
        } else if abs_display_value >= 100.0 {
            3
        } else if abs_display_value >= 10.0 {
            4
        } else {
            5
        };
        format!("{:>width$.*}", precision, display_value, width = max_digits)
    };

    (formatted_value, display_unit)
}

/// "100mV" → (100.0, "m"), "1kOhm" → (1.0, "k"), "10V" → (10.0, "").
fn range_label_parts(label: &str) -> Option<(f64, &str)> {
    let cut = label.find(|c: char| !(c.is_ascii_digit() || c == '.'))?;
    let num: f64 = label[..cut].parse().ok()?;
    let unit = &label[cut..];
    let first = unit.chars().next()?;
    let prefix =
        if unit.len() > first.len_utf8() && matches!(first, 'u' | 'µ' | 'μ' | 'm' | 'k' | 'M') {
            &unit[..first.len_utf8()]
        } else {
            ""
        };
    Some((num, prefix))
}

fn prefix_power(prefix: &str) -> i32 {
    match prefix {
        "u" | "µ" | "μ" => -6,
        "m" => -3,
        "k" => 3,
        "M" => 6,
        _ => 0,
    }
}

/// The reading as the OWON XDM screen shows it: the unit and the number of
/// decimals belong to the meter's range, not to the size of the reading
/// (XDM1051, 1 kΩ range: 500 Ω reads "0.50000 kΩ"; 10 V range: "00.003 VDC",
/// with the same leading zeros as the meter).
/// `ranges` are the meter's range names for this mode ("100mV", "1V", …),
/// `live` is the range the meter says it is on (RANGE?), `digits` is how many
/// digits a full range shows (6 = 1.00000, 5 = 5.0000), `over` how far a range
/// reads past its size (1.5 = 150,000 counts). None = mode not covered.
pub fn owon_text(
    value: f64,
    mode: MeterMode,
    ranges: &[&str],
    live: Option<&str>,
    digits: usize,
    over: f64,
) -> Option<(String, String)> {
    if !value.is_finite() || is_meter_overload(value, mode) {
        return None;
    }
    if !matches!(
        mode,
        MeterMode::Vdc
            | MeterMode::Vac
            | MeterMode::Adc
            | MeterMode::Aac
            | MeterMode::Res
            | MeterMode::Fres
    ) {
        return None;
    }
    let a = value.abs();
    let size = |l: &str| range_label_parts(l).map(|(n, p)| n * 10f64.powi(prefix_power(p)));
    // the meter's own range when it fits, else the smallest range that does
    let label = live
        .filter(|l| size(l).is_some_and(|r| a <= r * (over + 0.1)))
        .or_else(|| {
            ranges
                .iter()
                .copied()
                .find(|l| size(l).is_some_and(|r| a <= r * over))
        })
        .or_else(|| ranges.last().copied())?;
    let (num, prefix) = range_label_parts(label)?;
    let dec = (digits as i32 - 1 - num.log10().floor() as i32).max(0) as usize;
    let n = value / 10f64.powi(prefix_power(prefix));
    let prefix = if prefix == "u" { "μ" } else { prefix };
    let unit = match mode {
        MeterMode::Res | MeterMode::Fres => format!("{prefix}Ohm"),
        _ => format!("{prefix}{}", mode.default_unit()),
    };
    // leading zeros like the meter: the 10 V range always shows two digits
    // before the point ("00.003"), the 100 V range three ("000.12")
    let int_digits = (num.log10().floor() as i32 + 1).max(1) as usize;
    let width = int_digits + if dec > 0 { dec + 1 } else { 0 };
    let sign = if n < 0.0
        && !format!("{:.dec$}", n.abs())
            .trim_matches(['0', '.'])
            .is_empty()
    {
        "-"
    } else if matches!(mode, MeterMode::Vdc | MeterMode::Adc)
        && n > 0.0
        && !format!("{:.dec$}", n).trim_matches(['0', '.']).is_empty()
    {
        // the XDM shows "+04.1032 VDC" on positive DC readings
        "+"
    } else {
        ""
    };
    let body = format!("{sign}{:0width$.dec$}", n.abs());
    Some((format!("{body:>10}"), unit))
}

/// DC readings like the XDM screen, for text not made by `owon_text`
/// ("Units like the meter" off): "+" on a positive reading, no sign on a
/// reading that shows as zero.
pub fn dc_sign_like_meter(text: &str) -> String {
    let t = text.trim();
    let (neg, body) = match t.strip_prefix('-') {
        Some(b) => (true, b),
        None => (false, t.strip_prefix('+').unwrap_or(t)),
    };
    let mantissa = body.split(['e', 'E']).next().unwrap_or(body);
    let is_number = mantissa.chars().any(|c| c.is_ascii_digit())
        && mantissa.chars().all(|c| c.is_ascii_digit() || c == '.');
    if !is_number {
        return text.to_owned(); // OL, NaN, dashes
    }
    let zero = mantissa.chars().all(|c| c == '0' || c == '.');
    let sign = match (zero, neg) {
        (true, _) => "",
        (false, true) => "-",
        (false, false) => "+",
    };
    format!("{sign}{body}")
}

pub fn powered_by(ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.label("Powered by ");
        ui.hyperlink_to("egui", "https://github.com/emilk/egui");
        ui.label(", ");
        ui.hyperlink_to(
            "eframe",
            "https://github.com/emilk/egui/tree/master/crates/eframe",
        );
        ui.label(", ");
        ui.hyperlink_to("B612 Font", "https://b612-font.com/");
        ui.label(" and ");
        ui.hyperlink_to(
            "TheHWCave",
            "https://github.com/TheHWcave/OWON-XDM1041/tree/main",
        );
        ui.label(".");
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::multimeter::MeterMode;

    #[test]
    fn dc_sign_without_meter_units() {
        assert_eq!(dc_sign_like_meter("  4.1032"), "+4.1032");
        assert_eq!(dc_sign_like_meter("-4.1032"), "-4.1032");
        assert_eq!(dc_sign_like_meter("-0.0000"), "0.0000");
        assert_eq!(dc_sign_like_meter("0.000"), "0.000");
        assert_eq!(dc_sign_like_meter("-4.000e-7"), "-4.000e-7");
        assert_eq!(dc_sign_like_meter("OL"), "OL");
        assert_eq!(dc_sign_like_meter("    NaN"), "    NaN");
    }

    #[test]
    fn xdm1041_1e9_is_ol_only_in_ohms_family() {
        assert!(is_meter_overload(1e9, MeterMode::Res));
        assert!(is_meter_overload(1e9, MeterMode::Cont));
        assert!(is_meter_overload(1e9, MeterMode::Diod));
        assert!(!is_meter_overload(1e9, MeterMode::Freq));
        assert!(!is_meter_overload(1e9, MeterMode::Vdc));
        assert!(!is_meter_overload(1e10, MeterMode::Res));
        assert!(!is_meter_overload(50e6, MeterMode::Res));
    }

    #[test]
    fn huge_scpi_sentinels_are_ol_in_every_mode() {
        for mode in MeterMode::ALL {
            assert!(is_meter_overload(9.9e31, mode));
            assert!(is_meter_overload(-9.9e37, mode));
            assert!(is_meter_overload(f64::INFINITY, mode));
            let (text, unit) = format_measurement(9.9e31, 10, 1e6, 1e-6, &mode, true, None);
            assert_eq!(text, "OL");
            assert_eq!(unit, "");
        }
    }

    #[test]
    fn owon_screen_digits_and_ranges() {
        let v51 = ["100mV", "1V", "10V", "100V", "1000V"];
        let r51 = [
            "100Ohm", "1kOhm", "10kOhm", "100kOhm", "1MOhm", "10MOhm", "100MOhm",
        ];
        let t = |v: f64, m: MeterMode, r: &[&str], live: Option<&str>, d: usize, o: f64| {
            let (x, u) = owon_text(v, m, r, live, d, o).unwrap();
            format!("{} {u}", x.trim())
        };
        // XDM1051 (150,000 counts): decimals belong to the range
        assert_eq!(
            t(4.72428, MeterMode::Res, &r51, None, 6, 1.5),
            "004.724 Ohm"
        );
        assert_eq!(
            t(500.0, MeterMode::Res, &r51, Some("1kOhm"), 6, 1.5),
            "0.50000 kOhm"
        );
        assert_eq!(t(500.0, MeterMode::Res, &r51, None, 6, 1.5), "0.50000 kOhm");
        assert_eq!(
            t(120.0, MeterMode::Res, &r51, Some("100Ohm"), 6, 1.5),
            "120.000 Ohm"
        );
        assert_eq!(
            t(12513.8, MeterMode::Res, &r51, None, 6, 1.5),
            "12.5138 kOhm"
        );
        assert_eq!(t(2.2e6, MeterMode::Res, &r51, None, 6, 1.5), "02.2000 MOhm");
        assert_eq!(
            t(1.146734, MeterMode::Vdc, &v51, Some("1V"), 6, 1.5),
            "+1.14673 VDC"
        );
        assert_eq!(
            t(0.0123456, MeterMode::Vdc, &v51, None, 6, 1.5),
            "+012.346 mVDC"
        );
        assert_eq!(
            t(0.0123456, MeterMode::Vdc, &v51, Some("1V"), 6, 1.5),
            "+0.01235 VDC"
        );
        assert_eq!(
            t(3.3012, MeterMode::Vdc, &v51, Some("10V"), 6, 1.5),
            "+03.3012 VDC"
        );
        assert_eq!(
            t(-3.3012, MeterMode::Vdc, &v51, Some("10V"), 5, 1.5),
            "-03.301 VDC"
        );
        // leading zeros and the "+" like the meter (10 V range, Medium: "+00.003")
        assert_eq!(
            t(0.003, MeterMode::Vdc, &v51, Some("10V"), 5, 1.5),
            "+00.003 VDC"
        );
        assert_eq!(
            t(-0.003, MeterMode::Vdc, &v51, Some("10V"), 5, 1.5),
            "-00.003 VDC"
        );
        assert_eq!(
            t(-0.0001, MeterMode::Vdc, &v51, Some("10V"), 5, 1.5),
            "00.000 VDC"
        );
        assert_eq!(
            t(1.5, MeterMode::Vdc, &v51, Some("100V"), 5, 1.5),
            "+001.50 VDC"
        );
        // the reported range no longer fits (reading jumped): use the one that does
        assert_eq!(
            t(12.0, MeterMode::Vdc, &v51, Some("1V"), 6, 1.5),
            "+12.0000 VDC"
        );
        // XDM1041 (55,000 counts)
        let v41 = ["50mV", "500mV", "5V", "50V", "500V", "1000V"];
        assert_eq!(
            t(1.14673, MeterMode::Vdc, &v41, None, 5, 1.1),
            "+1.1467 VDC"
        );
        assert_eq!(t(0.3, MeterMode::Vdc, &v41, None, 5, 1.1), "+300.00 mVDC");
        assert!(owon_text(9.9e37, MeterMode::Res, &r51, None, 6, 1.5).is_none());
        assert!(owon_text(0.45, MeterMode::Diod, &r51, None, 6, 1.5).is_none());
    }

    #[test]
    fn gigahertz_is_not_overload() {
        let (text, unit) = format_measurement(1e9, 10, 1e12, 1e-6, &MeterMode::Freq, true, None);
        assert_ne!(text, "OL");
        assert_eq!(unit, "Hz");
    }
}

#[cfg(test)]
mod meter_unit_tests {
    use super::*;
    fn unit(v: f64, m: MeterMode) -> String {
        format_measurement(v, 8, 1e9, 1e-9, &m, true, None).1
    }
    #[test]
    fn units_match_the_owon_ranges() {
        // never milliohms: the meter shows 1.12 Ω, not 1117 mΩ
        assert_eq!(unit(1.1177, MeterMode::Res), MeterMode::Res.default_unit());
        assert_eq!(unit(0.05, MeterMode::Res), MeterMode::Res.default_unit());
        assert_eq!(unit(499.0, MeterMode::Res), MeterMode::Res.default_unit());
        assert_eq!(unit(600.0, MeterMode::Res), "kOhm");
        assert_eq!(unit(2.2e6, MeterMode::Res), "MOhm");
        assert_eq!(unit(1.4, MeterMode::Cont), MeterMode::Cont.default_unit());
        // 0.94 V is on the 5 V range → V; 0.4 V on the 500 mV range → mV
        assert_eq!(unit(0.942, MeterMode::Vdc), MeterMode::Vdc.default_unit());
        assert_eq!(unit(0.4, MeterMode::Vdc), "mVDC");
        assert_eq!(unit(0.8e-6, MeterMode::Cap), "μF");
        assert_eq!(unit(0.3e-6, MeterMode::Cap), "nF");
    }
}
