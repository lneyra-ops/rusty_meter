//! The two editions built from this code: RailMeter (Luiggy Neyra ||
//! Dibary Belmopan, English) and RSR Medidor (Edgar · Repara Sin Rodeos,
//! Spanish). `cargo build --features edgar` makes RSR Medidor.
//!
//! Each edition keeps its own settings and files, so both can be installed
//! on one PC.

use egui::Color32;

#[cfg(not(feature = "edgar"))]
mod edition {
    use egui::Color32;
    pub const APP_NAME: &str = "RailMeter";
    pub const APP_BYLINE: &str = "by Luiggy Neyra || Dibary Belmopan";
    /// eframe app id (settings folder); keeps the old name so nothing is lost.
    pub const DATA_ID: &str = "RustyMeter";
    /// Folder under Documents for recordings and reports.
    pub const DOCS_DIR: &str = "RustyMeter";
    pub const WO_PREFIX: &str = "BMP-WO-";
    pub const REPORT_LANG: &str = "en";
    pub const REPORT_SHOP: &str = "Dibary Belmopan · Repair Lab";
    /// Selected buttons, Mark, Save.
    pub const ACCENT: Color32 = Color32::from_rgb(0x0b, 0x5d, 0x8a);
    /// The live readout digits and the graph line.
    pub const READOUT: Color32 = Color32::from_rgb(0x2e, 0xe6, 0xf0);
    /// Work order number in the header.
    pub const JOB: Color32 = Color32::from_rgb(0xff, 0xd1, 0x66);
    pub const LOGO_PNG: Option<&[u8]> = None;
    pub const ICON_PNG: &[u8] = include_bytes!("../assets/railmeter.png");
    pub const SMALL_ICON: egui::ImageSource<'static> =
        egui::include_image!("../assets/railmeter-64.png");
    /// Credit line at the bottom of Settings.
    pub const CREDIT: &str = "RailMeter · by Luiggy Neyra || Dibary Belmopan";
}

#[cfg(feature = "edgar")]
mod edition {
    use egui::Color32;
    pub const APP_NAME: &str = "RSR Medidor";
    pub const APP_BYLINE: &str = "Repara Sin Rodeos";
    pub const DATA_ID: &str = "RSRMedidor";
    pub const DOCS_DIR: &str = "RSR Medidor";
    pub const WO_PREFIX: &str = "RSR-OT-";
    pub const REPORT_LANG: &str = "es";
    pub const REPORT_SHOP: &str = "Repara Sin Rodeos";
    /// Lime from the Repara Sin Rodeos logo.
    pub const ACCENT: Color32 = Color32::from_rgb(0xc6, 0xf2, 0x21);
    pub const READOUT: Color32 = Color32::from_rgb(0xc6, 0xf2, 0x21);
    pub const JOB: Color32 = Color32::from_rgb(0xe8, 0xe9, 0xe9);
    pub const LOGO_PNG: Option<&[u8]> = Some(include_bytes!("../assets/rsr-logo.png"));
    pub const ICON_PNG: &[u8] = include_bytes!("../assets/rsr-icon.png");
    pub const SMALL_ICON: egui::ImageSource<'static> =
        egui::include_image!("../assets/rsr-icon-64.png");
    pub const CREDIT: &str =
        "Edición Repara Sin Rodeos · personalizado por Luiggy Neyra || Dibary Belmopan";
}

pub use edition::*;

/// The edition's logo as an egui image source (RSR Medidor only).
pub fn logo() -> Option<egui::ImageSource<'static>> {
    LOGO_PNG.map(|b| egui::ImageSource::Bytes {
        uri: "bytes://brand-logo.png".into(),
        bytes: egui::load::Bytes::Static(b),
    })
}

/// True for the Spanish edition.
pub const SPANISH: bool = cfg!(feature = "edgar");

/// Text for a button that is filled with ACCENT. RSR Medidor's lime needs
/// dark text; RailMeter keeps egui's own colour (no change).
pub fn ink(text: egui::RichText, filled: bool) -> egui::RichText {
    if filled && SPANISH {
        text.color(Color32::from_rgb(0x0a, 0x0b, 0x0d))
    } else {
        text
    }
}

/// Window colours. RailMeter keeps egui's dark theme; RSR Medidor uses the
/// near-black of the Repara Sin Rodeos logo.
pub fn apply_visuals(ctx: &egui::Context) {
    if !SPANISH {
        return;
    }
    ctx.style_mut_of(egui::Theme::Dark, |s| {
        let v = &mut s.visuals;
        v.panel_fill = Color32::from_rgb(0x0e, 0x0f, 0x11);
        v.window_fill = Color32::from_rgb(0x0e, 0x0f, 0x11);
        v.extreme_bg_color = Color32::from_rgb(0x07, 0x08, 0x0a);
        v.faint_bg_color = Color32::from_rgb(0x16, 0x17, 0x1a);
        v.widgets.noninteractive.bg_fill = Color32::from_rgb(0x16, 0x17, 0x1a);
        v.widgets.inactive.bg_fill = Color32::from_rgb(0x1f, 0x21, 0x24);
        v.widgets.inactive.weak_bg_fill = Color32::from_rgb(0x1f, 0x21, 0x24);
        v.widgets.hovered.bg_fill = Color32::from_rgb(0x2b, 0x2e, 0x32);
        v.widgets.hovered.weak_bg_fill = Color32::from_rgb(0x2b, 0x2e, 0x32);
        v.hyperlink_color = ACCENT;
        // Ticked boxes / switches: lime with a dark tick.
        v.selection.bg_fill = Color32::from_rgb(0x4a, 0x5c, 0x0d);
        v.selection.stroke = egui::Stroke::new(1.0, ACCENT);
    });
}

/// Screen text: English for RailMeter, Spanish for RSR Medidor.
pub const fn tr(en: &'static str, es: &'static str) -> &'static str {
    if SPANISH { es } else { en }
}

/// Like `format!`, with the English and Spanish templates side by side.
#[macro_export]
macro_rules! trf {
    ($en:literal, $es:literal $(, $($a:tt)*)?) => {
        if $crate::brand::SPANISH {
            format!($es $(, $($a)*)?)
        } else {
            format!($en $(, $($a)*)?)
        }
    };
}

/// Words that come from data (sampling rates, tool types) and are only
/// translated where they are drawn.
pub fn word(en: &str) -> &str {
    if !SPANISH {
        return en;
    }
    match en {
        "Slow" => "Lento",
        "Medium" => "Medio",
        "Fast" => "Rápido",
        "Diode" => "Diodo",
        "Direct" => "Directo",
        "Indirect" => "Indirecto",
        "Soldering station" => "Cautín",
        "Hot air station" => "Estación de aire caliente",
        "Preheater" => "Precalentador",
        "Reflow oven" => "Horno de reflujo",
        "Other" => "Otra",
        _ => en,
    }
}
