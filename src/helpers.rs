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

/// The reading as the OWON XDM screen shows it: same unit (with the meter's
/// auto-range hysteresis: up at 110 % of a range, back down below 10 % of the
/// range above) and the same number of digits (55,000 counts = 5 digits on
/// Slow/Medium, fewer on Fast). `held` is the unit power shown last time.
/// Returns (text, unit, power) or None for modes this doesn't cover.
pub fn owon_text(
    value: f64,
    mode: MeterMode,
    held: Option<i32>,
    digits: usize,
) -> Option<(String, String, i32)> {
    if !value.is_finite() || is_meter_overload(value, mode) {
        return None;
    }
    let a = value.abs();
    let (base, steps): (i32, &[i32]) = match mode {
        MeterMode::Vdc | MeterMode::Vac | MeterMode::Adc | MeterMode::Aac => {
            (if a >= 0.55 { 0 } else { -3 }, &[-3, 0])
        }
        MeterMode::Res | MeterMode::Fres => (
            if a >= 550_000.0 {
                6
            } else if a >= 550.0 {
                3
            } else {
                0
            },
            &[0, 3, 6],
        ),
        _ => return None,
    };
    // still in the higher range until the reading drops below 10 % of it
    let exp = match held {
        Some(h) if h == base + 3 && steps.contains(&h) && a >= 0.5 * 10f64.powi(h) => h,
        _ => base,
    };
    let n = value / 10f64.powi(exp);
    let int_digits = |x: f64| format!("{}", x.abs().trunc() as u64).len();
    let mut dec = digits.saturating_sub(int_digits(n));
    let mut text = format!("{n:.dec$}");
    // rounding can add a digit (9.99996 → 10.0000): drop one decimal
    if let Ok(r) = text.parse::<f64>() {
        if int_digits(r) > int_digits(n) && dec > 0 {
            dec -= 1;
            text = format!("{n:.dec$}");
        }
    }
    let unit = match (mode, exp) {
        (MeterMode::Res | MeterMode::Fres, 6) => "MOhm".to_owned(),
        (MeterMode::Res | MeterMode::Fres, 3) => "kOhm".to_owned(),
        (_, -3) => format!("m{}", mode.default_unit()),
        _ => mode.default_unit().to_owned(),
    };
    Some((format!("{text:>10}"), unit, exp))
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
        let t = |v: f64, m: MeterMode, held: Option<i32>, d: usize| {
            let (x, u, _) = owon_text(v, m, held, d).unwrap();
            format!("{} {u}", x.trim())
        };
        assert_eq!(t(4.72428, MeterMode::Res, None, 5), "4.7243 Ohm");
        assert_eq!(t(472.428, MeterMode::Res, None, 5), "472.43 Ohm");
        assert_eq!(t(12513.8, MeterMode::Res, None, 5), "12.514 kOhm");
        assert_eq!(t(1.14673, MeterMode::Vdc, None, 5), "1.1467 VDC");
        assert_eq!(
            t(0.942058, MeterMode::Vdc, None, 5),
            "0.94206 VDC".replace("0.94206", "0.9421").as_str()
        );
        assert_eq!(t(0.0123456, MeterMode::Vdc, None, 5), "12.346 mVDC");
        assert_eq!(t(12.5138, MeterMode::Vdc, None, 5), "12.514 VDC");
        assert_eq!(t(1.14673, MeterMode::Vdc, None, 4), "1.147 VDC");
        // coming down from the 5 V range: stays in V until below 0.5 V
        assert_eq!(t(0.52, MeterMode::Vdc, Some(0), 5), "0.5200 VDC");
        assert_eq!(t(0.52, MeterMode::Vdc, Some(-3), 5), "520.00 mVDC");
        assert_eq!(t(0.49, MeterMode::Vdc, Some(0), 5), "490.00 mVDC");
        assert_eq!(t(520.0, MeterMode::Res, Some(3), 5), "0.5200 kOhm");
        assert_eq!(t(9.99996, MeterMode::Vdc, None, 5), "10.000 VDC");
        assert!(owon_text(9.9e37, MeterMode::Res, None, 5).is_none());
        assert!(owon_text(0.45, MeterMode::Diod, None, 5).is_none());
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
