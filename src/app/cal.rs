//! Temp = calibration mode (full window only): tools, calibration
//! temperatures, heat-up timer (reached / stable / overshoot), results,
//! suggested offset and per-tool history with a drift line.

use std::path::{Path, PathBuf};

use egui::{Align, Color32, CornerRadius, Key, Layout, RichText, Sense, Stroke, Vec2};
use serde::{Deserialize, Serialize};

use super::dib::{BLUE_BTN, CYAN, DIM, GREEN, RED, YELLOW};
use super::job;

pub const TYPES: [&str; 5] = [
    "Soldering station",
    "Hot air station",
    "Preheater",
    "Reflow oven",
    "Other",
];

/// Default calibration temperatures and tolerance for a tool type.
pub fn type_defaults(kind: &str) -> (Vec<f64>, f64) {
    match kind {
        "Soldering station" => (vec![300.0, 350.0, 400.0], 5.0),
        "Hot air station" => (vec![300.0, 350.0, 400.0], 10.0),
        "Preheater" => (vec![100.0, 150.0, 200.0], 5.0),
        "Reflow oven" => (vec![150.0, 200.0, 245.0], 5.0),
        _ => (vec![100.0, 200.0, 300.0], 5.0),
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct CalPoint {
    pub set: f64,
    pub measured: f64,
    pub heat_secs: Option<f64>,
    pub overshoot: Option<f64>,
}

impl CalPoint {
    pub fn diff(&self) -> f64 {
        self.measured - self.set
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct CalSession {
    pub date: String,
    pub points: Vec<CalPoint>,
    pub offset: f64,
    pub passed: bool,
}

impl CalSession {
    pub fn avg_diff(&self) -> f64 {
        if self.points.is_empty() {
            return 0.0;
        }
        self.points.iter().map(|p| p.diff()).sum::<f64>() / self.points.len() as f64
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Tool {
    pub id: u64,
    pub name: String,
    pub kind: String,
    pub model: String,
    pub temps: Vec<f64>,
    pub tol: f64,
    pub every_days: u32,
    pub probe: String,
    pub notes: String,
    pub sessions: Vec<CalSession>,
}

impl Default for Tool {
    fn default() -> Self {
        let (temps, tol) = type_defaults(TYPES[0]);
        Self {
            id: 0,
            name: String::new(),
            kind: TYPES[0].to_owned(),
            model: String::new(),
            temps,
            tol,
            every_days: 30,
            probe: "K-type".to_owned(),
            notes: String::new(),
            sessions: Vec::new(),
        }
    }
}

impl Tool {
    /// Days until the next calibration is due (negative = overdue). None = never calibrated.
    pub fn due_in(&self, today: chrono::NaiveDate) -> Option<i64> {
        let last = self.sessions.last()?;
        // hand-edited files: never slice blindly / overflow
        let d = chrono::NaiveDate::parse_from_str(last.date.get(..10)?, "%Y-%m-%d").ok()?;
        let due = d.checked_add_signed(chrono::Duration::try_days(self.every_days as i64)?)?;
        Some((due - today).num_days())
    }
}

/// Suggested offset to enter on the station: the average of set - measured.
pub fn suggested_offset(points: &[CalPoint]) -> Option<f64> {
    if points.is_empty() {
        return None;
    }
    // + 0.0 turns a rounded -0 into 0
    Some(
        (points.iter().map(|p| p.set - p.measured).sum::<f64>() / points.len() as f64).round()
            + 0.0,
    )
}

pub fn tools_path(folder: &Path) -> PathBuf {
    folder.join("calibration").join("tools.json")
}

/// A temperature reading that can be recorded: finite and not a meter
/// overload / open sentinel (1e9 and bigger).
pub fn usable_temp(v: f64) -> bool {
    v.is_finite() && v.abs() < crate::helpers::METER_OVERLOAD_VALUE
}

/// Parse a typed temperature; rejects nan / inf / empty.
pub fn parse_temp(s: &str) -> Option<f64> {
    s.trim()
        .trim_end_matches("°C")
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
}

pub fn load_tools(folder: &Path) -> Vec<Tool> {
    let p = tools_path(folder);
    let Ok(text) = std::fs::read_to_string(&p) else {
        return Vec::new();
    };
    match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(_) => {
            // keep the unreadable file so the next save cannot overwrite it
            let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
            let bad = p.with_extension(format!("json.bad-{stamp}"));
            let _ = std::fs::rename(&p, bad);
            Vec::new()
        }
    }
}

pub fn save_tools(folder: &Path, tools: &[Tool]) -> std::io::Result<()> {
    let p = tools_path(folder);
    std::fs::create_dir_all(p.parent().unwrap())?;
    if p.exists() {
        let _ = std::fs::copy(&p, p.with_extension("json.bak"));
    }
    let tmp = p.with_extension("json.tmp");
    std::fs::write(
        &tmp,
        serde_json::to_string_pretty(tools).unwrap_or_default(),
    )?;
    std::fs::rename(tmp, p)
}

/// The heat-up timer for one set temperature.
#[derive(Clone, Debug, Default)]
pub struct Heat {
    pub start: f64,
    pub set: f64,
    pub reached: Option<f64>,
    pub peak: f64,
    /// (since, value it settled at)
    pub stable_since: Option<(f64, f64)>,
    pub stable_at: Option<f64>,
    /// Set once a reading below the target band was seen. "Reached" only counts
    /// after this, so a tool that starts hot (cooling down to the target) does
    /// not report an instant "reached" and a bogus overshoot from its start temp.
    pub below_seen: bool,
    /// Time of the last usable reading (probe on the tip).
    pub last_ok: Option<f64>,
}

impl Heat {
    pub const STABLE_BAND: f64 = 1.0;
    pub const STABLE_SECS: f64 = 10.0;

    /// Feed one reading at time `now`.
    pub fn feed(&mut self, now: f64, t: f64, tol: f64) {
        // probe off / open sensor (the meter's OL value): not a temperature
        if !usable_temp(t) {
            return;
        }
        // probe lifted for a while: "stable" starts counting again
        if self.last_ok.is_some_and(|l| now - l > 2.0) {
            self.stable_since = None;
            self.stable_at = None;
        }
        self.last_ok = Some(now);
        if t < self.set - tol {
            self.below_seen = true;
        }
        // Heating: reached when it climbs to the target. Cooling down from a
        // hotter point: reached once it is back within tolerance (no overshoot
        // is counted for a cool-down, so the start temperature isn't a "peak").
        if self.reached.is_none()
            && ((self.below_seen && t >= self.set - tol)
                || (!self.below_seen && (t - self.set).abs() <= tol))
        {
            self.reached = Some(now - self.start);
        }
        if self.reached.is_some() && self.below_seen {
            self.peak = self.peak.max(t);
        }
        // stable: within ±1 °C of where it settles for 10 s
        match self.stable_since {
            Some((since, base)) if (t - base).abs() <= Self::STABLE_BAND => {
                if self.stable_at.is_none() && now - since >= Self::STABLE_SECS {
                    self.stable_at = Some(now - self.start);
                }
            }
            _ => {
                if self.reached.is_some() {
                    self.stable_since = Some((now, t));
                    self.stable_at = None;
                }
            }
        }
    }

    pub fn overshoot(&self) -> Option<f64> {
        self.reached.map(|_| {
            if self.peak.is_finite() && self.peak > f64::MIN {
                (self.peak - self.set).max(0.0)
            } else {
                0.0
            }
        })
    }
}

/// Screen state for calibration.
#[derive(Default)]
pub struct CalUi {
    pub loaded: bool,
    pub tools: Vec<Tool>,
    pub selected: Option<u64>,
    pub edit: Option<(Tool, String)>,
    pub set: Option<f64>,
    pub other: String,
    pub heat: Option<Heat>,
    pub points: Vec<CalPoint>,
    pub confirm_delete: bool,
}

impl super::MyApp {
    fn cal(&mut self) -> &mut CalUi {
        &mut self.dib.cal
    }

    fn cal_load(&mut self) {
        if !self.dib.cal.loaded {
            let f = self.job.folder_path();
            self.dib.cal.tools = load_tools(&f);
            self.dib.cal.loaded = true;
            let sel = self.dib.cal.selected;
            if sel.is_none() || !self.dib.cal.tools.iter().any(|t| Some(t.id) == sel) {
                self.dib.cal.selected = self.dib.cal.tools.first().map(|t| t.id);
            }
            if self.dib.cal.selected != sel {
                // another tool (new folder): its points must not carry over
                self.dib.cal.points.clear();
                self.dib.cal.heat = None;
                self.dib.cal.set = None;
            }
        }
    }

    fn cal_save(&mut self, now: f64) {
        let f = self.job.folder_path();
        if save_tools(&f, &self.dib.cal.tools).is_err() {
            self.dib_toast(
                crate::brand::tr(
                    "⚠ Could not save the tools list",
                    "⚠ No se pudo guardar la lista de herramientas",
                ),
                now,
            );
        }
    }

    pub(super) fn cal_tool(&self) -> Option<&Tool> {
        let id = self.dib.cal.selected?;
        self.dib.cal.tools.iter().find(|t| t.id == id)
    }

    /// Title for the header while in Temp.
    pub(super) fn cal_title(&self) -> String {
        match self.cal_tool() {
            Some(t) => crate::trf!("Calibration · {}", "Calibración · {}", t.name),
            None => crate::brand::tr("Calibration", "Calibración").to_owned(),
        }
    }

    /// Recording file while in Temp: CAL_<tool>_<date>.xlsx
    pub(super) fn cal_csv_path(&self) -> PathBuf {
        let name = self
            .cal_tool()
            .map(|t| job::file_part(&t.name))
            .unwrap_or_else(|| "no-tool".into());
        self.job.folder_path().join(format!(
            "CAL_{name}_{}.xlsx",
            chrono::Local::now().format("%Y-%m-%d")
        ))
    }

    pub(super) fn cal_target(&self) -> Option<f64> {
        self.dib.cal.set
    }

    /// Left column in Temp: the tools.
    pub(super) fn cal_tools_list(&mut self, ui: &mut egui::Ui, _now: f64) {
        self.cal_load();
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(crate::brand::tr("TOOLS", "HERRAMIENTAS"))
                    .size(10.5)
                    .color(Color32::from_gray(120)),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .button(crate::brand::tr("+ Add tool", "+ Agregar herramienta"))
                    .clicked()
                {
                    self.dib.cal.edit = Some((Tool::default(), "300, 350, 400".into()));
                }
            });
        });
        let today = chrono::Local::now().date_naive();
        let mut pick = None;
        egui::ScrollArea::vertical().id_salt("cal_tools").auto_shrink([false, false]).show(ui, |ui| {
            for t in &self.dib.cal.tools {
                let cur = Some(t.id) == self.dib.cal.selected;
                let fill = if cur { Color32::from_rgb(0x2a, 0x1f, 0x10) } else { Color32::from_rgb(0x1a, 0x1a, 0x1a) };
                let stroke = if cur { Color32::from_rgb(0xff, 0xcf, 0x9a) } else { Color32::from_gray(48) };
                let r = egui::Frame::new().fill(fill).stroke(Stroke::new(1.0, stroke)).corner_radius(CornerRadius::same(6)).inner_margin(egui::Margin::symmetric(10, 6)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.add(egui::Label::new(RichText::new(&t.name).strong().color(Color32::from_rgb(0xff, 0xcf, 0x9a))).selectable(false).truncate());
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let (txt, c) = match t.due_in(today) {
                                None => (crate::brand::tr("never calibrated", "nunca calibrada").to_owned(), DIM),
                                Some(d) if d < 0 => (crate::trf!(
"overdue {} d", "vencida {} d", -d), RED),
                                Some(0) => (crate::brand::tr("due today", "vence hoy").to_owned(), YELLOW),
                                Some(d) => (crate::trf!(
"due in {d} d", "vence en {d} d"), GREEN),
                            };
                            ui.add(egui::Label::new(RichText::new(txt).size(11.0).color(c)).selectable(false));
                        });
                    });
                    let sub = [crate::brand::word(&t.kind), t.model.as_str()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" · ");
                    ui.add(egui::Label::new(RichText::new(sub).size(11.5).color(DIM)).selectable(false).truncate());
                });
                let resp = ui.interact(r.response.rect, ui.id().with(("tool", t.id)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                if resp.clicked() {
                    pick = Some(t.id);
                }
                ui.add_space(4.0);
            }
            if self.dib.cal.tools.is_empty() {
                ui.label(RichText::new(crate::brand::tr("No tools yet. Press + Add tool to add your soldering or hot air station.", "Aún no hay herramientas. Pulsa + Agregar herramienta para agregar tu cautín o estación de aire caliente.")).color(DIM));
            }
        });
        if let Some(id) = pick {
            if self.dib.cal.selected != Some(id) {
                self.job_ui.recorder.close_background();
                let c = self.cal();
                c.selected = Some(id);
                c.points.clear();
                c.heat = None;
                c.set = None;
            }
        }
    }

    /// Right column in Temp: calibrate the selected tool.
    pub(super) fn cal_panel(&mut self, ui: &mut egui::Ui, now: f64) {
        self.cal_load();
        let Some(tool) = self.cal_tool().cloned() else {
            ui.add_space(30.0);
            ui.label(
                RichText::new(crate::brand::tr(
                    "Temperature calibration",
                    "Calibración de temperatura",
                ))
                .size(18.0)
                .strong(),
            );
            ui.label(RichText::new(crate::brand::tr("Add a tool on the left (soldering station, hot air, preheater…), pick it, then follow the steps here.", "Agrega una herramienta a la izquierda (cautín, aire caliente, precalentador…), elígela y sigue los pasos aquí.")).color(DIM));
            return;
        };
        let meas = self.curr_meas;
        let connected = self.connection_state == super::ConnectionState::Connected;
        // header
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(&tool.name)
                        .size(18.0)
                        .strong()
                        .color(Color32::from_rgb(0xff, 0xcf, 0x9a)),
                );
                ui.label(
                    RichText::new(crate::trf!(
                        "{} · {} · ±{} °C · probe {}",
                        "{} · {} · ±{} °C · sonda {}",
                        crate::brand::word(&tool.kind),
                        if tool.model.is_empty() {
                            crate::brand::tr("no model", "sin modelo")
                        } else {
                            &tool.model
                        },
                        tool.tol,
                        tool.probe
                    ))
                    .small()
                    .color(DIM),
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                if ui.button(crate::brand::tr("Edit", "Editar")).clicked() {
                    let temps = tool
                        .temps
                        .iter()
                        .map(|t| format!("{t}"))
                        .collect::<Vec<_>>()
                        .join(", ");
                    self.dib.cal.edit = Some((tool.clone(), temps));
                }
            });
        });
        ui.add_space(6.0);
        // 1. set temperature
        ui.label(
            RichText::new(crate::brand::tr(
                "1 · Set the station to",
                "1 · Pon la estación en",
            ))
            .small()
            .color(DIM),
        );
        ui.horizontal_wrapped(|ui| {
            for &t in &tool.temps {
                let on = self.dib.cal.set == Some(t);
                let b = egui::Button::new(crate::brand::ink(
                    RichText::new(format!("{t:.0} °C")).size(15.0),
                    on,
                ))
                .selected(on)
                .min_size(Vec2::new(78.0, 30.0));
                let b = if on { b.fill(BLUE_BTN) } else { b };
                if ui.add(b).clicked() {
                    self.cal_pick_set(t);
                }
            }
            let r = ui.add(
                egui::TextEdit::singleline(&mut self.dib.cal.other)
                    .hint_text(crate::brand::tr("other °C", "otra °C"))
                    .desired_width(70.0),
            );
            if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                if let Some(v) = parse_temp(&self.dib.cal.other) {
                    self.cal_pick_set(v);
                }
            }
        });
        ui.add_space(8.0);
        // 2. live numbers
        let set = self.dib.cal.set;
        let diff = set.filter(|_| meas.is_finite()).map(|s| meas - s);
        let diff_col = match diff {
            Some(d) if d.abs() <= tool.tol => GREEN,
            Some(_) => RED,
            None => DIM,
        };
        ui.columns(3, |cols| {
            let cell = |ui: &mut egui::Ui, label: &str, txt: String, c: Color32| {
                egui::Frame::new()
                    .fill(Color32::from_rgb(0x14, 0x14, 0x14))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(egui::Margin::same(8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(label).small().color(DIM));
                        ui.label(RichText::new(txt).size(24.0).monospace().color(c));
                    });
            };
            cell(
                &mut cols[0],
                crate::brand::tr("Set", "Puesta"),
                set.map(|s| format!("{s:.0} °C")).unwrap_or("—".into()),
                Color32::WHITE,
            );
            cell(
                &mut cols[1],
                crate::brand::tr("Measured", "Medida"),
                if !connected || meas.is_nan() {
                    "—".into()
                } else if usable_temp(meas) {
                    format!("{meas:.1} °C")
                } else {
                    "OL".into() // probe off / open sensor
                },
                CYAN,
            );
            cell(
                &mut cols[2],
                crate::brand::tr("Difference", "Diferencia"),
                diff.map(|d| format!("{d:+.1} °C")).unwrap_or("—".into()),
                diff_col,
            );
        });
        ui.add_space(8.0);
        // 3. heat-up timer
        ui.label(
            RichText::new(crate::brand::tr("2 · Heat up", "2 · Calentar"))
                .small()
                .color(DIM),
        );
        if let (Some(h), true) = (self.dib.cal.heat.as_mut(), meas.is_finite()) {
            h.feed(now, meas, tool.tol);
        }
        ui.horizontal(|ui| {
            let running = self.dib.cal.heat.is_some();
            if ui
                .add_enabled(
                    set.is_some() && connected,
                    egui::Button::new(crate::brand::ink(
                        RichText::new(if running {
                            crate::brand::tr("Restart timer", "Reiniciar contador")
                        } else {
                            crate::brand::tr(
                                "Start heat-up timer",
                                "Iniciar contador de calentamiento",
                            )
                        }),
                        !running,
                    ))
                    .fill(if running {
                        Color32::from_gray(45)
                    } else {
                        BLUE_BTN
                    }),
                )
                .on_hover_text(crate::brand::tr(
                    "Press when you turn the station on or change its temperature",
                    "Pulsa cuando enciendas la estación o cambies su temperatura",
                ))
                .clicked()
            {
                self.dib.cal.heat = Some(Heat {
                    start: now,
                    set: set.unwrap_or(0.0),
                    peak: f64::MIN,
                    ..Default::default()
                });
            }
            if let Some(h) = &self.dib.cal.heat {
                ui.label(
                    RichText::new(format!("{:.0} s", now - h.start))
                        .monospace()
                        .size(16.0),
                );
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(250));
            }
        });
        if let Some(h) = self.dib.cal.heat.clone() {
            let fmt_s = |v: Option<f64>| v.map(|s| format!("{s:.0} s")).unwrap_or("…".into());
            ui.horizontal(|ui| {
                for (l, v, done) in [
                    (
                        crate::brand::tr("Reached", "Alcanzada"),
                        fmt_s(h.reached),
                        h.reached.is_some(),
                    ),
                    (
                        crate::brand::tr("Stable ±1 °C 10 s", "Estable ±1 °C 10 s"),
                        fmt_s(h.stable_at),
                        h.stable_at.is_some(),
                    ),
                    (
                        crate::brand::tr("Overshoot", "Sobrepaso"),
                        h.overshoot()
                            .map(|o| format!("{o:.1} °C"))
                            .unwrap_or("…".into()),
                        h.reached.is_some(),
                    ),
                ] {
                    egui::Frame::new()
                        .fill(if done {
                            Color32::from_rgb(0x13, 0x26, 0x1a)
                        } else {
                            Color32::from_gray(28)
                        })
                        .corner_radius(CornerRadius::same(4))
                        .inner_margin(egui::Margin::symmetric(8, 4))
                        .show(ui, |ui| {
                            ui.label(RichText::new(format!("{l}: {v}")).color(if done {
                                GREEN
                            } else {
                                DIM
                            }));
                        });
                }
            });
        }
        ui.add_space(6.0);
        let stable = self
            .dib
            .cal
            .heat
            .as_ref()
            .is_some_and(|h| h.stable_at.is_some());
        ui.horizontal(|ui| {
            let b = egui::Button::new(crate::brand::ink(
                RichText::new(crate::brand::tr("Record point", "Registrar punto")).strong(),
                stable,
            ))
            .fill(if stable {
                BLUE_BTN
            } else {
                Color32::from_gray(45)
            })
            .min_size(Vec2::new(120.0, 28.0));
            let r = ui
                .add_enabled(stable && set.is_some(), b)
                .on_disabled_hover_text(crate::brand::tr(
                    "Waits until the reading is stable (±1 °C for 10 s)",
                    "Espera hasta que la lectura esté estable (±1 °C por 10 s)",
                ));
            if r.clicked() && usable_temp(meas) {
                let h = self.dib.cal.heat.clone().unwrap_or_default();
                let p = CalPoint {
                    set: set.unwrap_or(0.0),
                    measured: (meas * 10.0).round() / 10.0,
                    heat_secs: h.reached,
                    overshoot: h.overshoot(),
                };
                let note = crate::trf!(
                    "set {:.0} °C, diff {:+.1} °C",
                    "puesta {:.0} °C, dif {:+.1} °C",
                    p.set,
                    p.diff()
                );
                self.dib.cal.points.retain(|q| q.set != p.set);
                self.dib.cal.points.push(p);
                self.dib.cal.points.sort_by(|a, b| a.set.total_cmp(&b.set));
                let line = tool.name.clone();
                self.job_write("mark", &line, &note);
                self.dib_toast(crate::trf!("Recorded {note}", "Registrado {note}"), now);
                // next temperature
                if let Some(next) = tool
                    .temps
                    .iter()
                    .find(|t| !self.dib.cal.points.iter().any(|p| p.set == **t))
                {
                    self.cal_pick_set(*next);
                }
            }
            if !stable {
                ui.label(
                    RichText::new(crate::brand::tr(
                        "enabled when the reading is stable",
                        "se activa cuando la lectura está estable",
                    ))
                    .small()
                    .color(DIM),
                );
            }
        });
        ui.add_space(8.0);
        // 4. results
        ui.label(
            RichText::new(crate::brand::tr("3 · Results", "3 · Resultados"))
                .small()
                .color(DIM),
        );
        let pts = self.dib.cal.points.clone();
        egui::Grid::new("cal_results")
            .striped(true)
            .spacing([16.0, 4.0])
            .show(ui, |ui| {
                for h in [
                    crate::brand::tr("Set", "Puesta"),
                    crate::brand::tr("Measured", "Medida"),
                    crate::brand::tr("Diff", "Dif"),
                    crate::brand::tr("Heat-up", "Calentamiento"),
                    crate::brand::tr("Overshoot", "Sobrepaso"),
                    "",
                ] {
                    ui.label(RichText::new(h).small().strong());
                }
                ui.end_row();
                for p in &pts {
                    let ok = p.diff().abs() <= tool.tol;
                    ui.label(format!("{:.0} °C", p.set));
                    ui.label(RichText::new(format!("{:.1} °C", p.measured)).monospace());
                    ui.label(
                        RichText::new(format!("{:+.1}", p.diff()))
                            .monospace()
                            .color(if ok { GREEN } else { RED }),
                    );
                    ui.label(
                        p.heat_secs
                            .map(|s| format!("{s:.0} s"))
                            .unwrap_or("—".into()),
                    );
                    ui.label(
                        p.overshoot
                            .map(|s| format!("{s:.1} °C"))
                            .unwrap_or("—".into()),
                    );
                    ui.label(
                        RichText::new(if ok {
                            crate::brand::tr("Pass", "Bien")
                        } else {
                            crate::brand::tr("Out", "Fuera")
                        })
                        .color(if ok { GREEN } else { RED }),
                    );
                    ui.end_row();
                }
            });
        if pts.is_empty() {
            ui.label(
                RichText::new(crate::brand::tr("No points yet", "Aún no hay puntos")).color(DIM),
            );
        }
        if let Some(off) = suggested_offset(&pts) {
            let all_ok = pts.iter().all(|p| p.diff().abs() <= tool.tol);
            ui.label(if all_ok && off.abs() < 1.0 {
                RichText::new(crate::brand::tr(
                    "All points within tolerance · no offset needed",
                    "Todos los puntos dentro de la tolerancia · no hace falta ajuste",
                ))
                .color(GREEN)
            } else {
                RichText::new(crate::trf!(
                    "Suggested offset: {off:+.0} °C (enter it in the station's calibration menu)",
                    "Ajuste sugerido: {off:+.0} °C (ponlo en el menú de calibración de la estación)"
                ))
                .color(YELLOW)
            });
        }
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    !pts.is_empty(),
                    egui::Button::new(crate::brand::ink(
                        RichText::new(crate::brand::tr("Save calibration", "Guardar calibración")),
                        true,
                    ))
                    .fill(BLUE_BTN),
                )
                .clicked()
            {
                let off = suggested_offset(&pts).unwrap_or(0.0);
                let passed = pts.iter().all(|p| p.diff().abs() <= tool.tol);
                let s = CalSession {
                    date: chrono::Local::now().format("%Y-%m-%d %H:%M").to_string(),
                    points: pts.clone(),
                    offset: off,
                    passed,
                };
                if let Some(t) = self.dib.cal.tools.iter_mut().find(|t| t.id == tool.id) {
                    t.sessions.push(s);
                }
                self.dib.cal.points.clear();
                self.dib.cal.heat = None;
                self.cal_save(now);
                self.dib_toast(
                    crate::trf!(
                        "Calibration saved for {}",
                        "Calibración guardada para {}",
                        tool.name
                    ),
                    now,
                );
            }
            if !pts.is_empty() && ui.button(crate::brand::tr("Clear", "Borrar")).clicked() {
                self.dib.cal.points.clear();
            }
        });
        ui.add_space(10.0);
        // 5. history + drift
        let tool = self.cal_tool().cloned().unwrap_or(tool);
        ui.label(
            RichText::new(crate::trf!(
                "History · {} calibrations",
                "Historial · {} calibraciones",
                tool.sessions.len()
            ))
            .small()
            .color(DIM),
        );
        if tool.sessions.len() >= 2 {
            let (rect, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 70.0), Sense::hover());
            let p = ui.painter();
            p.rect_filled(rect, 4.0, Color32::from_rgb(0x14, 0x14, 0x14));
            let vals: Vec<f64> = tool.sessions.iter().map(|s| s.avg_diff()).collect();
            // never 0 (tolerance 0 in a hand-edited file): no NaN in the chart
            let m = (vals.iter().fold(tool.tol, |a, v| a.max(v.abs())) * 1.2).max(0.1);
            let y = |v: f64| rect.center().y - (v / m) as f32 * (rect.height() / 2.0 - 6.0);
            for band in [tool.tol, -tool.tol] {
                p.line_segment(
                    [
                        egui::pos2(rect.left(), y(band)),
                        egui::pos2(rect.right(), y(band)),
                    ],
                    Stroke::new(1.0, Color32::from_gray(60)),
                );
            }
            p.line_segment(
                [
                    egui::pos2(rect.left(), y(0.0)),
                    egui::pos2(rect.right(), y(0.0)),
                ],
                Stroke::new(1.0, Color32::from_gray(90)),
            );
            let n = vals.len();
            let pts: Vec<egui::Pos2> = vals
                .iter()
                .enumerate()
                .map(|(i, v)| {
                    egui::pos2(
                        rect.left() + 10.0 + (rect.width() - 20.0) * i as f32 / (n - 1) as f32,
                        y(*v),
                    )
                })
                .collect();
            p.add(egui::Shape::line(
                pts.clone(),
                Stroke::new(2.0, Color32::from_rgb(0xff, 0xcf, 0x9a)),
            ));
            for q in pts {
                p.circle_filled(q, 3.0, Color32::from_rgb(0xff, 0xcf, 0x9a));
            }
            p.text(
                rect.left_bottom() + Vec2::new(4.0, -2.0),
                egui::Align2::LEFT_BOTTOM,
                crate::brand::tr(
                    "drift (avg diff °C) · band = tolerance",
                    "deriva (dif. prom. °C) · banda = tolerancia",
                ),
                egui::FontId::proportional(10.0),
                DIM,
            );
        }
        egui::ScrollArea::vertical()
            .id_salt("cal_hist")
            .max_height((ui.available_height() - 4.0).max(120.0))
            .show(ui, |ui| {
                for s in tool.sessions.iter().rev() {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&s.date).monospace().small());
                        ui.label(
                            RichText::new(if s.passed {
                                crate::brand::tr("Pass", "Bien")
                            } else {
                                crate::brand::tr("Out", "Fuera")
                            })
                            .color(if s.passed { GREEN } else { RED }),
                        );
                        ui.label(
                            RichText::new(crate::trf!(
                                "avg {:+.1} °C · offset {:+.0}",
                                "prom {:+.1} °C · ajuste {:+.0}",
                                s.avg_diff(),
                                s.offset
                            ))
                            .small()
                            .color(DIM),
                        );
                        ui.label(
                            RichText::new(
                                s.points
                                    .iter()
                                    .map(|p| format!("{:.0}:{:+.1}", p.set, p.diff()))
                                    .collect::<Vec<_>>()
                                    .join("  "),
                            )
                            .small()
                            .color(DIM),
                        );
                    });
                }
            });
    }

    fn cal_pick_set(&mut self, t: f64) {
        let c = &mut self.dib.cal;
        if c.set != Some(t) {
            c.set = Some(t);
            c.heat = None;
        }
    }

    /// Add / edit tool dialog.
    pub(super) fn cal_dialogs(&mut self, ctx: &egui::Context, now: f64) {
        let Some((mut t, mut temps)) = self.dib.cal.edit.take() else {
            return;
        };
        let new = t.id == 0;
        let mut keep = true;
        let mut save = false;
        let mut delete = false;
        egui::Modal::new(egui::Id::new("cal_edit")).show(ctx, |ui| {
            ui.set_width(440.0);
            ui.label(
                RichText::new(if new {
                    crate::brand::tr("Add tool", "Agregar herramienta")
                } else {
                    crate::brand::tr("Edit tool", "Editar herramienta")
                })
                .size(18.0)
                .strong(),
            );
            ui.add_space(6.0);
            egui::Grid::new("cal_edit_grid")
                .num_columns(2)
                .spacing([12.0, 8.0])
                .show(ui, |ui| {
                    ui.label(crate::brand::tr("Name", "Nombre"));
                    ui.add(
                        egui::TextEdit::singleline(&mut t.name)
                            .hint_text("Hakko FX-888D (bench 1)")
                            .desired_width(280.0),
                    );
                    ui.end_row();
                    ui.label(crate::brand::tr("Type", "Tipo"));
                    let before = t.kind.clone();
                    egui::ComboBox::from_id_salt("cal_kind")
                        .selected_text(crate::brand::word(&t.kind))
                        .width(280.0)
                        .show_ui(ui, |ui| {
                            for k in TYPES {
                                ui.selectable_value(
                                    &mut t.kind,
                                    k.to_owned(),
                                    crate::brand::word(k),
                                );
                            }
                        });
                    if t.kind != before {
                        let (d, tol) = type_defaults(&t.kind);
                        temps = d
                            .iter()
                            .map(|v| format!("{v}"))
                            .collect::<Vec<_>>()
                            .join(", ");
                        t.tol = tol;
                    }
                    ui.end_row();
                    ui.label(crate::brand::tr("Model", "Modelo"));
                    ui.add(
                        egui::TextEdit::singleline(&mut t.model)
                            .hint_text("FX-888D")
                            .desired_width(280.0),
                    );
                    ui.end_row();
                    ui.label(crate::brand::tr(
                        "Calibration temps",
                        "Temperaturas de calibración",
                    ));
                    ui.add(
                        egui::TextEdit::singleline(&mut temps)
                            .hint_text("300, 350, 400")
                            .desired_width(280.0),
                    );
                    ui.end_row();
                    ui.label(crate::brand::tr("Tolerance ± °C", "Tolerancia ± °C"));
                    ui.add(
                        egui::DragValue::new(&mut t.tol)
                            .range(0.5..=50.0)
                            .speed(0.5),
                    );
                    ui.end_row();
                    ui.label(crate::brand::tr("Recalibrate every", "Recalibrar cada"));
                    ui.horizontal(|ui| {
                        ui.add(egui::DragValue::new(&mut t.every_days).range(1..=365));
                        ui.label("days");
                    });
                    ui.end_row();
                    ui.label(crate::brand::tr("Probe", "Sonda"));
                    egui::ComboBox::from_id_salt("cal_probe")
                        .selected_text(&t.probe)
                        .show_ui(ui, |ui| {
                            for p in [
                                "K-type",
                                "PT100",
                                crate::brand::tr(
                                    "Tip thermometer (FG-100)",
                                    "Termómetro de punta (FG-100)",
                                ),
                            ] {
                                ui.selectable_value(&mut t.probe, p.to_owned(), p);
                            }
                        });
                    ui.end_row();
                    ui.label(crate::brand::tr("Notes", "Notas"));
                    ui.add(
                        egui::TextEdit::multiline(&mut t.notes)
                            .desired_rows(2)
                            .desired_width(280.0),
                    );
                    ui.end_row();
                });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if !new {
                    if self.dib.cal.confirm_delete {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(crate::brand::tr(
                                        "Really delete?",
                                        "¿Seguro que quieres borrar?",
                                    ))
                                    .color(Color32::WHITE),
                                )
                                .fill(Color32::from_rgb(0x8b, 0, 0)),
                            )
                            .clicked()
                        {
                            delete = true;
                        }
                    } else if ui.button(crate::brand::tr("Delete", "Borrar")).clicked() {
                        self.dib.cal.confirm_delete = true;
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add_enabled(
                            !t.name.trim().is_empty(),
                            egui::Button::new(crate::brand::ink(
                                RichText::new(crate::brand::tr("Save", "Guardar")),
                                true,
                            ))
                            .fill(BLUE_BTN),
                        )
                        .clicked()
                    {
                        save = true;
                    }
                    if ui.button(crate::brand::tr("Cancel", "Cancelar")).clicked()
                        || ui.input(|i| i.key_pressed(Key::Escape))
                    {
                        keep = false;
                    }
                });
            });
        });
        if delete {
            self.dib.cal.tools.retain(|x| x.id != t.id);
            if self.dib.cal.selected == Some(t.id) {
                self.dib.cal.selected = self.dib.cal.tools.first().map(|x| x.id);
                // the points belonged to the deleted tool
                self.dib.cal.points.clear();
                self.dib.cal.heat = None;
                self.dib.cal.set = None;
            }
            self.dib.cal.confirm_delete = false;
            self.cal_save(now);
            self.dib_toast(crate::trf!("Deleted {}", "Borrado {}", t.name), now);
            return;
        }
        if save {
            let mut list: Vec<f64> = temps
                .split([',', ' ', ';'])
                .filter_map(parse_temp)
                .collect();
            list.sort_by(|a, b| a.total_cmp(b));
            list.dedup();
            t.temps = list;
            t.name = t.name.trim().to_owned();
            if new {
                t.id = self.dib.cal.tools.iter().map(|x| x.id).max().unwrap_or(0) + 1;
                self.dib.cal.selected = Some(t.id);
                // a new tool starts with no points (not the last tool's)
                self.dib.cal.points.clear();
                self.dib.cal.heat = None;
                self.dib.cal.set = None;
                self.dib.cal.tools.push(t.clone());
            } else if let Some(x) = self.dib.cal.tools.iter_mut().find(|x| x.id == t.id) {
                *x = t.clone();
            }
            self.dib.cal.confirm_delete = false;
            self.cal_save(now);
            self.dib_toast(crate::trf!("Saved {}", "Guardado {}", t.name), now);
            return;
        }
        if keep {
            self.dib.cal.edit = Some((t, temps));
        } else {
            self.dib.cal.confirm_delete = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heat_reached_stable_overshoot() {
        let mut h = Heat {
            start: 0.0,
            set: 350.0,
            peak: f64::MIN,
            ..Default::default()
        };
        let mut t = 0.0;
        let mut temp = 25.0;
        while t < 60.0 {
            temp = if t < 20.0 {
                25.0 + t * 17.0
            } else if t < 24.0 {
                358.0
            } else {
                351.0
            };
            h.feed(t, temp, 5.0);
            t += 0.5;
        }
        let _ = temp;
        assert!(h.reached.is_some_and(|r| (19.0..=20.0).contains(&r)));
        assert!(h.stable_at.is_some_and(|s| s >= 34.0));
        assert!((h.overshoot().unwrap() - 8.0).abs() < 0.01);
    }

    #[test]
    fn heat_cooling_down_reaches_without_false_overshoot() {
        let mut h = Heat {
            set: 200.0,
            peak: f64::MIN,
            ..Default::default()
        };
        h.feed(0.0, 300.0, 5.0);
        h.feed(1.0, 280.0, 5.0);
        h.feed(1.5, 9.9e37, 5.0); // probe lifted: ignored
        assert!(h.reached.is_none() && h.overshoot().is_none());
        h.feed(2.0, 203.0, 5.0);
        assert_eq!(h.reached, Some(2.0));
        assert_eq!(h.overshoot(), Some(0.0));
        // and it can still become stable
        for i in 3..20 {
            h.feed(i as f64, 202.0, 5.0);
        }
        assert!(h.stable_at.is_some());
    }

    #[test]
    fn nan_and_overload_not_recordable_and_not_parsed() {
        assert!(!usable_temp(f64::NAN));
        assert!(!usable_temp(f64::INFINITY));
        assert!(!usable_temp(1e9));
        assert!(usable_temp(350.2));
        assert_eq!(parse_temp("nan"), None);
        assert_eq!(parse_temp("inf"), None);
        assert_eq!(parse_temp(" 350 °C"), Some(350.0));
    }

    #[test]
    fn bad_tools_json_is_renamed_and_save_keeps_bak() {
        let dir = std::env::temp_dir().join(format!("rm_cal_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = tools_path(&dir);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, "{ not json").unwrap();
        assert!(load_tools(&dir).is_empty());
        assert!(!p.exists());
        let bad = std::fs::read_dir(p.parent().unwrap())
            .unwrap()
            .filter_map(|e| e.ok())
            .any(|e| e.file_name().to_string_lossy().contains("tools.json.bad-"));
        assert!(bad);
        let t = vec![Tool {
            id: 1,
            name: "a".into(),
            ..Default::default()
        }];
        save_tools(&dir, &t).unwrap();
        save_tools(&dir, &t).unwrap();
        assert!(p.with_extension("json.bak").exists());
        assert_eq!(load_tools(&dir), t);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn due_in_survives_garbage_dates() {
        let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 28).unwrap();
        for d in ["", "é", "2026", "ééééééééééé", "9999-12-31 00:00"] {
            let mut t = Tool {
                every_days: u32::MAX,
                ..Default::default()
            };
            t.sessions.push(CalSession {
                date: d.into(),
                points: vec![],
                offset: 0.0,
                passed: true,
            });
            let _ = t.due_in(today);
        }
    }

    #[test]
    fn offset_and_due() {
        let pts = vec![
            CalPoint {
                set: 300.0,
                measured: 296.0,
                heat_secs: None,
                overshoot: None,
            },
            CalPoint {
                set: 350.0,
                measured: 344.0,
                heat_secs: None,
                overshoot: None,
            },
        ];
        assert_eq!(suggested_offset(&pts), Some(5.0));
        let mut t = Tool {
            every_days: 30,
            ..Default::default()
        };
        t.sessions.push(CalSession {
            date: "2026-11-01 10:00".into(),
            points: pts,
            offset: 5.0,
            passed: false,
        });
        let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 28).unwrap();
        assert_eq!(t.due_in(today), Some(3));
        assert_eq!(type_defaults("Hot air station").1, 10.0);
    }
}
