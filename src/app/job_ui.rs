//! Job header (title, click-to-edit, New / Misc / Open / Save) and the
//! always-on recording hook.

use egui::text::{CCursor, CCursorRange};
use egui::{Color32, Key, RichText};

use super::job::{self, JobInfo, Recorder, Row, SearchScope};
use crate::multimeter::MeterMode;

const YELLOW: Color32 = Color32::from_rgb(0xff, 0xd1, 0x66);
pub const MISC_BLUE: Color32 = Color32::from_rgb(0x9e, 0xcb, 0xff);
const DIM: Color32 = Color32::from_rgb(0x8a, 0x8a, 0x8a);
const RED: Color32 = Color32::from_rgb(0xff, 0x80, 0x80);
const GREEN: Color32 = Color32::from_rgb(0x7e, 0xe2, 0xa8);

/// Screen state for the job header (not saved).
#[derive(Default)]
pub struct JobUi {
    /// Job that was open before "New job", restored if the new one is cancelled.
    pub undo_job: Option<(String, String)>,
    /// Last save error already shown as a message (show each one once).
    pub shown_rec_err: Option<String>,
    pub recorder: Recorder,
    pub last_auto: f64,
    pub rec_since: Option<f64>,
    pub editing: bool,
    pub edit_frames: u32,
    pub edit_wo: String,
    pub edit_dev: String,
    pub before: (String, String),
    pub wo_error: bool,
    /// 0 = none, 1 = work order box, 2 = device box
    pub focus_next: u8,
    pub armed: [bool; 2],
    pub open_dialog: bool,
    pub search: String,
    pub scope: SearchScope,
    pub jobs: Vec<JobInfo>,
    pub saved: bool,
}

impl super::MyApp {
    /// Readings are only saved to a file for a work order or a Misc job (and
    /// for temperature calibration, which has its own file). Without a job the
    /// readings and Marks are only on screen and are gone when the app closes.
    pub(super) fn job_saves(&self) -> bool {
        !self.job.wo.is_empty() || self.metermode == MeterMode::Temp
    }

    /// Current recording file for the open job.
    pub(super) fn job_csv_path(&self) -> std::path::PathBuf {
        if self.metermode == MeterMode::Temp {
            return self.cal_csv_path();
        }
        let today = chrono::Local::now().date_naive();
        self.job
            .folder_path()
            .join(job::csv_name(&self.job.wo, &self.job.device, today))
    }

    fn job_row(&self, kind: &'static str, line: &str, note: &str) -> Row {
        // saved exactly as the big display shows it (= the meter's screen)
        let (shown_v, shown_u) = if matches!(self.metermode, MeterMode::Diod | MeterMode::Cont) {
            self.dib_lcd_text() // as on the screen: 0.9711 V, 0000.2 Ω
        } else {
            self.lcd_text()
        };
        Row {
            kind,
            mode: self.metermode.button_label().to_owned(),
            value: self.curr_meas,
            unit: self.metermode.default_unit().to_owned(),
            shown: format!("{} {}", shown_v.trim(), shown_u).trim().to_owned(),
            line: line.to_owned(),
            note: note.to_owned(),
            diode_type: if self.metermode == MeterMode::Diod {
                if self.job.diode_direct {
                    "Direct".to_owned()
                } else {
                    "Indirect".to_owned()
                }
            } else {
                String::new()
            },
            wo: if self.metermode == MeterMode::Temp {
                "CAL".to_owned()
            } else {
                self.job.wo.clone()
            },
            device: if self.metermode == MeterMode::Temp {
                self.cal_tool().map(|t| t.name.clone()).unwrap_or_default()
            } else {
                self.job.device.clone()
            },
        }
    }

    /// Write one row now (auto or mark). Errors show in the header.
    /// Write one row to the job's file. true = it is in the file (or being saved).
    pub(super) fn job_write(&mut self, kind: &'static str, line: &str, note: &str) -> bool {
        if !self.curr_meas.is_finite() || self.scpi_is_psu || !self.job_saves() {
            return false;
        }
        // closing: no more automatic rows (a Mark is still kept, and saved
        // before the window closes)
        if self.dib.closing.is_some() && kind == "auto" {
            return false;
        }
        let row = self.job_row(kind, line, note);
        let path = self.job_csv_path();
        let ok = self.job_ui.recorder.write(&path, &row).is_ok();
        if ok {
            self.job_ui.saved = false;
        }
        ok
    }

    /// Called every frame: one automatic row per interval while recording.
    pub(super) fn job_record_tick(&mut self, now: f64) {
        // finish / start background saves even when no new rows come in
        self.job_ui.recorder.tick();
        let live = self.connection_state == super::ConnectionState::Connected;
        if !self.job.rec_on || !live || !self.curr_meas.is_finite() || self.scpi_is_psu {
            return;
        }
        if now - self.dib.mode_changed_at < 2.5 || self.dib_mode_label() != self.dib.trace_mode {
            return; // the first reading after a mode change can still be the old mode
        }
        if self.metermode == MeterMode::Temp && self.cal_tool().is_none() {
            return; // calibration: nothing to record until a tool is picked
        }
        if self.job_ui.rec_since.is_none() {
            self.job_ui.rec_since = Some(now);
        }
        let every = self.job.rec_every_ms.max(100) as f64 / 1000.0;
        if now - self.job_ui.last_auto >= every {
            self.job_ui.last_auto = now;
            self.job_write("auto", "", "");
        }
    }

    fn job_toast(&mut self, msg: impl Into<String>, now: f64) {
        self.dib_toast(msg, now);
    }

    fn job_set(&mut self, wo: String, device: String, now: f64) {
        let changed = wo != self.job.wo || device != self.job.device;
        let old_path = self.job_csv_path();
        let same_job = wo == self.job.wo && !wo.is_empty();
        self.job.wo = wo;
        self.job.device = device;
        if changed && !self.job.wo.is_empty() && self.dib.marks.iter().any(|m| m.unsaved) {
            self.dib.move_ask = true;
        }
        if changed {
            self.job_ui.saved = false;
            if self.dib.init_done {
                self.dib_write_marker();
            }
            // Same job, device typed or changed: keep one file by renaming
            // today's file (it must be complete on disk first).
            let new_path = self.job_csv_path();
            if same_job && old_path != new_path {
                self.job_ui.recorder.close();
            } else {
                self.job_ui.recorder.close_background();
            }
            let mut rename_failed = false;
            if same_job && old_path != new_path && old_path.exists() && !new_path.exists() {
                rename_failed |= std::fs::rename(&old_path, &new_path).is_err();
                let (o2, n2) = (job::part2_path(&old_path), job::part2_path(&new_path));
                if o2.exists() && !n2.exists() {
                    rename_failed |= std::fs::rename(o2, n2).is_err();
                }
            }
            let file = self.job_csv_path();
            let name = file
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            // Marks in memory still point at the old file names.
            self.dib_reload_marks();
            if rename_failed {
                let old = old_path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                self.job_toast(
                    crate::trf!(
"⚠ Could not rename {old} (open in Excel?) – new readings go to {name}", "⚠ No se pudo renombrar {old} (¿abierto en Excel?) – las nuevas lecturas van a {name}"
                    ),
                    now,
                );
            } else {
                self.job_toast(
                    crate::trf!("Now saving to {name}", "Ahora guardando en {name}"),
                    now,
                );
            }
        }
    }

    fn job_start_edit(&mut self, focus_device: bool) {
        let ui = &mut self.job_ui;
        ui.editing = true;
        ui.edit_frames = 0;
        ui.edit_wo = self.job.wo.clone();
        ui.edit_dev = self.job.device.clone();
        ui.before = (self.job.wo.clone(), self.job.device.clone());
        ui.wo_error = false;
        ui.focus_next = if focus_device { 2 } else { 1 };
        ui.armed = [true, true];
        if focus_device {
            ui.armed[1] = false;
        }
    }

    /// Finish editing. Returns false (keeps editing) when the work order is wrong.
    fn job_finish_edit(&mut self, now: f64) -> bool {
        let wo = job::fix_wo_with(
            &self.job_ui.edit_wo,
            &self.job.wo_prefix,
            self.job.wo_digits,
        );
        self.job_ui.edit_wo = wo.clone();
        if !job::wo_ok_with(&wo, &self.job.wo_prefix, self.job.wo_digits) && !job::is_misc_id(&wo) {
            self.job_ui.wo_error = true;
            self.job_ui.focus_next = 1;
            return false;
        }
        let dev = self.job_ui.edit_dev.trim().to_owned();
        self.job_ui.editing = false;
        self.job_ui.undo_job = None;
        // A different work order typed in place is a job change: finish the old one.
        if !self.job.wo.is_empty() && wo != self.job.wo {
            self.job_before_switch();
        }
        self.job_set(wo, dev, now);
        true
    }

    fn job_cancel_edit(&mut self, now: f64) {
        self.job_ui.editing = false;
        self.job_ui.wo_error = false;
        // Cancelled "New job": go back to the job that was open.
        if let Some((wo, dev)) = self.job_ui.undo_job.take()
            && self.job.wo.is_empty()
            && self.job.device.is_empty()
        {
            self.job_set(wo, dev, now);
        }
    }

    fn job_new(&mut self, now: f64) {
        if !self.job.wo.is_empty() || !self.job.device.is_empty() {
            self.job_ui.undo_job = Some((self.job.wo.clone(), self.job.device.clone()));
        }
        self.job_before_switch();
        self.job_ui.recorder.close_background();
        self.job_set(String::new(), String::new(), now);
        self.job_toast(
            crate::brand::tr(
                "New job – type the work order",
                "Trabajo nuevo – escribe la orden de trabajo",
            ),
            now,
        );
        self.job_start_edit(false);
    }

    fn job_misc(&mut self, now: f64) {
        self.job_before_switch();
        let today = chrono::Local::now().date_naive();
        let jobs = job::scan_jobs_live(&self.job.folder_path(), self.job_ui.recorder.live_stats());
        let mut used: Vec<String> = jobs.into_iter().map(|j| j.wo).collect();
        used.push(self.job.wo.clone());
        let id = job::next_misc_id(today, used.iter().map(|s| s.as_str()));
        self.job_set(id.clone(), String::new(), now);
        self.job_toast(
            crate::trf!(
                "Misc job {id} – type a device or press Enter",
                "Trabajo varios {id} – escribe un equipo o pulsa Enter"
            ),
            now,
        );
        self.job_start_edit(true);
    }

    pub(super) fn job_save(&mut self, now: f64) {
        self.job_ui.saved = true;
        if self.job_make_report_keep_open(true) {
            // the file is saved and the report built in the background
            self.job_toast(
                crate::brand::tr("Saving report…", "Guardando reporte…"),
                now,
            );
        } else {
            self.job_ui.recorder.flush();
            let path = self.job_csv_path();
            self.job_toast(
                crate::trf!("Saved · {}", "Guardado · {}", path.display()),
                now,
            );
        }
    }

    /// Text box: first click selects all, next click places the cursor.
    fn job_text_box(
        ui: &mut egui::Ui,
        text: &mut String,
        hint: &str,
        width: f32,
        armed: &mut bool,
        focus: bool,
        error: bool,
    ) -> egui::Response {
        let mut te = egui::TextEdit::singleline(text)
            .hint_text(hint)
            .desired_width(width)
            .font(egui::TextStyle::Heading)
            // room around the text so it sits in the middle of the box
            .margin(egui::Margin::symmetric(8, 5))
            .min_size(egui::vec2(width, 34.0))
            .vertical_align(egui::Align::Center);
        if error {
            te = te.text_color(RED);
        }
        let out = te.show(ui);
        let resp = out.response.response;
        if focus {
            resp.request_focus();
        }
        // Select all when the box opens with the cursor in it, and on the first
        // click into it; after that a click places the cursor.
        let first_click = *armed && resp.clicked();
        if focus || first_click {
            let mut state = out.state;
            let n = text.chars().count();
            state
                .cursor
                .set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(n))));
            state.store(ui.ctx(), resp.id);
        }
        if first_click {
            *armed = false;
        }
        resp
    }

    /// The job header: title (click to edit), REC line, and the job buttons.
    pub(super) fn show_job_header(&mut self, ui: &mut egui::Ui) {
        let now = ui.ctx().input(|i| i.time);
        ui.add_space(6.0);
        // mini: Full/Pinned/Compact sit on the title row (title shortens to fit)
        let mut right_done = false;
        ui.horizontal(|ui| {
            // RSR Medidor: the Repara Sin Rodeos logo at the left of the full window.
            if let (Some(logo), false) = (crate::brand::logo(), self.job.mini) {
                ui.add(egui::Image::new(logo).fit_to_exact_size(egui::vec2(126.0, 52.0)));
                ui.add_space(6.0);
                ui.separator();
            }
            ui.vertical(|ui| {
                if self.job_ui.editing {
                    self.job_ui.edit_frames += 1;
                    let (esc, enter) =
                        ui.input(|i| (i.key_pressed(Key::Escape), i.key_pressed(Key::Enter)));
                    let focus = std::mem::take(&mut self.job_ui.focus_next);
                    let mut wo_focus = false;
                    let mut dev_focus = false;
                    let edit_area = ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(RichText::new(crate::brand::tr("Work order", "Orden de trabajo")).small().color(DIM));
                            let r = Self::job_text_box(
                                ui,
                                &mut self.job_ui.edit_wo,
                                "BMP-WO-007307 (or just 7307)",
                                230.0,
                                &mut self.job_ui.armed[0],
                                focus == 1,
                                self.job_ui.wo_error,
                            );
                            if r.changed() {
                                self.job_ui.wo_error = false;
                            }
                            if r.lost_focus() && enter {
                                self.job_ui.edit_wo = job::fix_wo_with(
                                    &self.job_ui.edit_wo,
                                    &self.job.wo_prefix,
                                    self.job.wo_digits,
                                );
                                if job::wo_ok_with(
                                    &self.job_ui.edit_wo,
                                    &self.job.wo_prefix,
                                    self.job.wo_digits,
                                ) || job::is_misc_id(&self.job_ui.edit_wo)
                                {
                                    self.job_ui.focus_next = 2;
                                    self.job_ui.armed = [true, false];
                                } else {
                                    self.job_ui.wo_error = true;
                                    self.job_ui.focus_next = 1;
                                }
                            }
                            wo_focus = r.has_focus();
                        });
                        ui.vertical(|ui| {
                            ui.label(RichText::new(crate::brand::tr("Device", "Equipo")).small().color(DIM));
                            let r = Self::job_text_box(
                                ui,
                                &mut self.job_ui.edit_dev,
                                "iPhone 12 Pro",
                                260.0,
                                &mut self.job_ui.armed[1],
                                focus == 2,
                                false,
                            );
                            if r.lost_focus() && enter && !esc {
                                self.job_finish_edit(now);
                            }
                            dev_focus = r.has_focus();
                        });
                    });
                    let _ = (wo_focus, dev_focus);
                    let clicked_away = ui.input(|i| {
                        i.pointer.any_pressed()
                            && i.pointer
                                .interact_pos()
                                .is_some_and(|p| !edit_area.response.rect.expand(4.0).contains(p))
                    });
                    if esc {
                        self.job_cancel_edit(now);
                    } else if self.job_ui.editing && self.job_ui.edit_frames > 2 && clicked_away {
                        // Clicked somewhere else: keep a good entry, put back a wrong one.
                        if !self.job_finish_edit(now) {
                            let (w, d) = self.job_ui.before.clone();
                            self.job_ui.edit_wo = w;
                            self.job_ui.edit_dev = d;
                            self.job_cancel_edit(now);
                            let msg = crate::trf!(
"Work order not changed: use {} + {} digits", "Orden no cambiada: usa {} + {} dígitos",
                                self.job.wo_prefix, self.job.wo_digits
                            );
                            self.job_toast(msg, now);
                        }
                    }
                } else {
                    let (title, color, size) = if self.metermode == MeterMode::Temp {
                        (self.cal_title(), Color32::from_rgb(0xff, 0xcf, 0x9a), 22.0)
                    } else if self.job.wo.is_empty() {
                        (crate::brand::tr("Click to set a work order", "Clic para poner una orden de trabajo").to_owned(), DIM, 19.0)
                    } else if self.job.is_misc() {
                        (crate::brand::tr("Misc job", "Trabajo varios").to_owned(), MISC_BLUE, 22.0)
                    } else {
                        (self.job.wo.clone(), YELLOW, 22.0)
                    };
                    let dev = if self.metermode == MeterMode::Temp {
                        String::new()
                    } else if self.job.device.is_empty() {
                        crate::brand::tr("no device", "sin equipo").to_owned()
                    } else {
                        self.job.device.clone()
                    };
                    let mini = self.job.mini;
                    if mini {
                        let connected = self.connection_state == super::ConnectionState::Connected;
                        let dev_color = if self.job.device.is_empty() {
                            DIM
                        } else {
                            Color32::from_gray(230)
                        };
                        let mut title_rect = egui::Rect::NOTHING;
                        ui.horizontal(|ui| {
                            let avail = ui.available_width();
                            let left_w = (avail - self.dib.mini_btns_w - 8.0).max(60.0);
                            let left = ui.allocate_ui_with_layout(
                                egui::vec2(left_w, 30.0),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.set_max_width(left_w);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&title).size(size).strong().color(color),
                                        )
                                        .selectable(false)
                                        .truncate(),
                                    );
                                    let (r, _) = ui.allocate_exact_size(
                                        egui::vec2(12.0, 12.0),
                                        egui::Sense::hover(),
                                    );
                                    ui.painter().circle_filled(
                                        r.center(),
                                        5.0,
                                        if connected { GREEN } else { RED },
                                    );
                                },
                            );
                            title_rect = left.response.rect;
                            let right = ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let x0 = ui.max_rect().right();
                                    self.dib_header_right(ui, now);
                                    x0 - ui.min_rect().left()
                                },
                            );
                            self.dib.mini_btns_w = right.inner.max(60.0);
                        });
                        right_done = true;
                        let d = ui.add(
                            egui::Label::new(RichText::new(&dev).size(16.0).color(dev_color))
                                .selectable(false)
                                .truncate(),
                        );
                        title_rect = title_rect.union(d.rect);
                        let resp = ui
                            .interact(title_rect, ui.id().with("job_title"), egui::Sense::click())
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(crate::brand::tr("Click to change the work order or device", "Clic para cambiar la orden o el equipo"));
                        if resp.clicked() && self.metermode != MeterMode::Temp {
                            self.job_start_edit(false);
                        }
                    }
                    if !mini {
                        let row = ui.horizontal(|ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&title).size(size).strong().color(color),
                                )
                                .selectable(false),
                            );
                            ui.add(
                                egui::Label::new(RichText::new(&dev).size(16.0).color(
                                    if self.job.device.is_empty() {
                                        DIM
                                    } else {
                                        Color32::from_gray(230)
                                    },
                                ))
                                .selectable(false)
                                .truncate(),
                            );
                        });
                        let resp = ui
                            .interact(
                                row.response.rect,
                                ui.id().with("job_title"),
                                egui::Sense::click(),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(if self.job.is_misc() {
                                crate::trf!(
"{} · no work order – click to change", "{} · sin orden – clic para cambiar", self.job.wo)
                            } else {
                                crate::brand::tr("Click to change the work order or device", "Clic para cambiar la orden o el equipo").to_owned()
                            });
                        if resp.clicked() && self.metermode != MeterMode::Temp {
                            self.job_start_edit(false);
                        }
                    }
                }
                // REC line
                ui.horizontal(|ui| {
                    let on = self.job.rec_on;
                    let dot = if on { RED } else { DIM };
                    let label = if on { "REC" } else { crate::brand::tr("STOPPED", "DETENIDO") };
                    let (dot_rect, _) =
                        ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                    ui.painter().circle_filled(dot_rect.center(), 4.5, dot);
                    let r = ui
                        .add(
                            egui::Label::new(RichText::new(label).color(dot).strong())
                                .selectable(false)
                                .sense(egui::Sense::click()),
                        )
                        .on_hover_text(crate::brand::tr("Click to stop / start recording", "Clic para detener / iniciar la grabación"));
                    if r.clicked() {
                        self.job.rec_on = !on;
                        self.job_ui.rec_since = None;
                        self.job_toast(if on { crate::brand::tr("Recording stopped", "Grabación detenida") } else { crate::brand::tr("Recording", "Grabando") }, now);
                    }
                    let secs = self
                        .job_ui
                        .rec_since
                        .map(|s| (now - s).max(0.0) as u64)
                        .unwrap_or(0);
                    ui.label(
                        RichText::new(format!(
                            "{:02}:{:02}:{:02}",
                            secs / 3600,
                            secs / 60 % 60,
                            secs % 60
                        ))
                        .monospace()
                        .size(15.0),
                    );
                    if self.job.mini && !self.job_ui.editing {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add(
                                    egui::Button::new(crate::brand::ink(RichText::new(crate::brand::tr("Save", "Guardar")), true))
                                        .fill(crate::brand::ACCENT),
                                )
                                .clicked()
                            {
                                self.job_save(now);
                            }
                            if ui
                                .button(crate::brand::tr("Open", "Abrir"))
                                .on_hover_text(crate::brand::tr("Open an earlier job", "Abrir un trabajo anterior"))
                                .clicked()
                            {
                                self.job_ui.open_dialog = true;
                                self.job_ui.search.clear();
                                self.job_ui.jobs = job::scan_jobs_live(
                                    &self.job.folder_path(),
                                    self.job_ui.recorder.live_stats(),
                                );
                            }
                            if ui
                                .button(crate::brand::tr("Misc", "Varios"))
                                .on_hover_text(crate::brand::tr("Start a misc job (no work order)", "Empezar un trabajo varios (sin orden)"))
                                .clicked()
                            {
                                self.job_misc(now);
                            }
                            if ui.button(crate::brand::tr("New", "Nuevo")).on_hover_text(crate::brand::tr("Start a new job", "Empezar un trabajo nuevo")).clicked() {
                                self.job_new(now);
                            }
                        });
                        return;
                    }
                    let path = self.job_csv_path();
                    let name = if (self.metermode == MeterMode::Temp && self.cal_tool().is_none())
                        || !self.job_saves()
                    {
                        String::new()
                    } else {
                        path.file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default()
                    };
                    ui.label(RichText::new(name).size(13.0).color(DIM))
                        .on_hover_text(path.display().to_string());
                    if self.job_ui.editing {
                        if self.job_ui.wo_error {
                            ui.label(
                                RichText::new(crate::trf!(
"⚠ Work order is {} + {} digits (or just type the number)", "⚠ La orden es {} + {} dígitos (o escribe solo el número)",
                                    self.job.wo_prefix, self.job.wo_digits
                                ))
                                .size(13.0)
                                .color(RED),
                            );
                        } else {
                            ui.label(
                                RichText::new(crate::brand::tr("Enter = next / done · Esc = cancel", "Enter = siguiente / listo · Esc = cancelar"))
                                    .size(13.0)
                                    .color(Color32::from_rgb(0x99, 0xaa, 0xbb)),
                            );
                        }
                    } else if let Some(err) = &self.job_ui.recorder.last_error {
                        ui.label(
                            RichText::new(crate::trf!(
"⚠ Can't write the file: {err}", "⚠ No se puede escribir el archivo: {err}"))
                                .size(13.0)
                                .color(RED),
                        );
                    } else if !self.job_saves() {
                        ui.label(
                            RichText::new(crate::brand::tr("not saving – no work order or Misc job", "sin guardar – sin orden ni trabajo varios"))
                                .size(13.0)
                                .color(DIM),
                        );
                    } else if !self.job.rec_on {
                        ui.label(
                            RichText::new(crate::brand::tr("not recording – click STOPPED to start", "sin grabar – clic en DETENIDO para empezar"))
                                .size(13.0)
                                .color(DIM),
                        );
                    } else if self.metermode == MeterMode::Temp && self.cal_tool().is_none() {
                        ui.label(RichText::new(crate::brand::tr("pick a tool to start", "elige una herramienta para empezar")).size(13.0).color(DIM));
                    } else if self.job.rec_on
                        && self.connection_state != super::ConnectionState::Connected
                    {
                        ui.label(RichText::new(crate::brand::tr("waiting for the meter", "esperando el medidor")).size(13.0).color(DIM));
                    } else if self.job_ui.saved {
                        ui.label(RichText::new(crate::brand::tr("saved", "guardado")).size(13.0).color(GREEN));
                    } else {
                        ui.label(RichText::new(crate::brand::tr("recording to file", "grabando en el archivo")).size(13.0).color(YELLOW));
                    }
                });
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if right_done {
                    return;
                }
                self.dib_header_right(ui, now);
                if self.job.mini || self.metermode == MeterMode::Temp {
                    return;
                }
                if ui
                    .add(egui::Button::new(crate::brand::ink(RichText::new(crate::brand::tr("Save", "Guardar")), true)).fill(crate::brand::ACCENT))
                    .on_hover_text(crate::brand::tr("Save this job now", "Guardar este trabajo ahora"))
                    .clicked()
                {
                    self.job_save(now);
                }
                if ui
                    .button(crate::brand::tr("Open job", "Abrir trabajo"))
                    .on_hover_text(crate::brand::tr("Open an earlier job to keep working on it", "Abrir un trabajo anterior para seguir con él"))
                    .clicked()
                {
                    self.job_ui.open_dialog = true;
                    self.job_ui.search.clear();
                    self.job_ui.jobs = job::scan_jobs_live(
                        &self.job.folder_path(),
                        self.job_ui.recorder.live_stats(),
                    );
                }
                if ui
                    .button(crate::brand::tr("Misc job", "Trabajo varios"))
                    .on_hover_text(
                        crate::brand::tr("Start a job with no work order (bench test, own device, quick check)", "Empezar un trabajo sin orden (prueba de banco, equipo propio, revisión rápida)"),
                    )
                    .clicked()
                {
                    self.job_misc(now);
                }
                if ui
                    .button(crate::brand::tr("New job", "Nuevo trabajo"))
                    .on_hover_text(crate::brand::tr("Finish this job and start a new one", "Terminar este trabajo y empezar uno nuevo"))
                    .clicked()
                {
                    self.job_new(now);
                }
            });
        });
        // The full window shows messages in the footer; the mini window here.
        if let Some(e) = self.dib.net_err.lock().unwrap().take() {
            self.dib.toast_pending = Some(e);
        }
        // A save problem (file open in Excel → writing to _part2) is shown once
        // as a message, also in the mini window.
        if self.job_ui.recorder.last_error != self.job_ui.shown_rec_err {
            self.job_ui.shown_rec_err = self.job_ui.recorder.last_error.clone();
            if let Some(e) = &self.job_ui.shown_rec_err {
                self.dib.toast_pending = Some(format!("⚠ {e}"));
            }
        }
        if self.job.mini
            && let Some(msg) = self.dib.toast_pending.take()
        {
            self.dib.toast = Some((msg, now + 8.0));
        }
        if let Some((msg, until)) = self.dib.toast.as_ref().filter(|_| self.job.mini) {
            if now < *until {
                ui.label(
                    RichText::new(msg.clone())
                        .small()
                        .color(Color32::from_gray(220)),
                );
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(250));
            } else {
                self.dib.toast = None;
            }
        }
        ui.add_space(4.0);
        self.show_job_open_dialog(ui.ctx(), now);
    }

    fn show_job_open_dialog(&mut self, ctx: &egui::Context, now: f64) {
        if !self.job_ui.open_dialog {
            return;
        }
        let mut open = true;
        let mut pick: Option<(String, String)> = None;
        egui::Window::new(crate::brand::tr("Open a job", "Abrir un trabajo"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_TOP, [0.0, 70.0])
            .default_width(600.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut self.job_ui.search)
                            .hint_text(match self.job_ui.scope {
                                SearchScope::All => crate::brand::tr("Search…", "Buscar…"),
                                SearchScope::WorkOrder => crate::brand::tr("Work order number, e.g. 7270", "Número de orden, p. ej. 7270"),
                                SearchScope::Device => crate::brand::tr("Device, e.g. iPhone 13", "Equipo, p. ej. iPhone 13"),
                            })
                            .desired_width(260.0),
                    );
                    if self.job_ui.search.is_empty() && !r.has_focus() {
                        r.request_focus();
                    }
                    ui.selectable_value(&mut self.job_ui.scope, SearchScope::All, crate::brand::tr("All", "Todo"));
                    ui.selectable_value(&mut self.job_ui.scope, SearchScope::WorkOrder, crate::brand::tr("Work order", "Orden de trabajo"));
                    ui.selectable_value(&mut self.job_ui.scope, SearchScope::Device, crate::brand::tr("Device", "Equipo"));
                });
                let list: Vec<&JobInfo> = self
                    .job_ui
                    .jobs
                    .iter()
                    .filter(|j| job::job_matches(j, &self.job_ui.search, self.job_ui.scope))
                    .collect();
                let total = self.job_ui.jobs.len();
                ui.label(RichText::new(if self.job_ui.search.trim().is_empty() {
                    crate::trf!(
"{total} jobs · newest first · scroll for more", "{total} trabajos · más recientes primero · desliza para ver más")
                } else {
                    crate::trf!(
"{} of {total} jobs match", "{} de {total} trabajos coinciden", list.len())
                }).small().color(DIM));
                ui.separator();
                egui::ScrollArea::vertical().max_height(440.0).auto_shrink([false, true]).show(ui, |ui| {
                    if list.is_empty() {
                        ui.label(RichText::new(if total == 0 { crate::brand::tr("No jobs yet in this folder", "Aún no hay trabajos en esta carpeta") } else { crate::brand::tr("No jobs match", "Ningún trabajo coincide") }).color(DIM));
                    }
                    for j in list {
                        let cur = j.wo == self.job.wo;
                        let title = if job::is_misc_id(&j.wo) { crate::trf!(
"Misc job · {}", "Trabajo varios · {}", j.wo) } else { j.wo.clone() };
                        let resp = ui
                            .horizontal(|ui| {
                                ui.set_min_width(ui.available_width());
                                let q = self.job_ui.search.trim();
                                let wo_q = if self.job_ui.scope == SearchScope::Device { "" } else { q };
                                let dev_q = if self.job_ui.scope == SearchScope::WorkOrder { "" } else { q };
                                let col = if job::is_misc_id(&j.wo) { MISC_BLUE } else { YELLOW };
                                ui.add(egui::Label::new(highlight(&title, wo_q, col, true)).selectable(false));
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    ui.label(RichText::new(j.last.format("%a, %b %-d · %-I:%M %p").to_string()).small().color(DIM));
                                    ui.label(RichText::new(crate::trf!(
"{} readings · {} marked", "{} lecturas · {} marcadas", j.readings, j.marked)).small().color(DIM));
                                    if cur {
                                        ui.label(RichText::new(crate::brand::tr("open now", "abierto")).small().color(Color32::from_rgb(0x7f, 0xc7, 0xff)));
                                    }
                                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                        ui.add(egui::Label::new(highlight(&j.device, dev_q, Color32::from_gray(225), false)).selectable(false).truncate())
                                            .on_hover_text(&j.device);
                                    });
                                });
                            })
                            .response
                            .interact(egui::Sense::click());
                        if resp.hovered() {
                            ui.painter().rect_stroke(resp.rect, 4.0, egui::Stroke::new(1.0, Color32::from_gray(80)), egui::StrokeKind::Inside);
                        }
                        if resp.clicked() && !cur {
                            pick = Some((j.wo.clone(), j.device.clone()));
                        } else if resp.clicked() {
                            self.job_ui.open_dialog = false;
                        }
                        ui.separator();
                    }
                });
                ui.label(RichText::new(crate::brand::tr("Opening a job switches the title and recording file to it; new readings are added to it.", "Al abrir un trabajo, el título y el archivo de grabación cambian a él; las nuevas lecturas se agregan ahí.")).small().color(DIM));
            });
        if let Some((wo, dev)) = pick {
            self.job_open(wo, dev, now);
            open = false;
        }
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            open = false;
        }
        self.job_ui.open_dialog = open;
    }

    pub(super) fn job_row_pub(&self, kind: &'static str, line: &str, note: &str) -> Row {
        self.job_row(kind, line, note)
    }
    pub(super) fn job_new_pub(&mut self, now: f64) {
        self.job_new(now);
    }
    pub(super) fn job_misc_pub(&mut self, now: f64) {
        self.job_misc(now);
    }
    /// Open an earlier job (keeps recording into its file).
    pub(super) fn job_open(&mut self, wo: String, dev: String, now: f64) {
        self.job_before_switch();
        self.job_ui.editing = false;
        self.job_set(wo.clone(), dev, now);
        self.job_toast(crate::trf!("Opened {wo}", "Abierto {wo}"), now);
    }
    /// The app is closing: save and report in the background (the window
    /// waits for them before it closes).
    pub(super) fn job_on_close(&mut self) {
        if self.job.report_when == 0 {
            self.job_make_report(false);
        }
        self.job_ui.recorder.close_background();
    }
    /// Before switching to another job: report for the one we leave.
    pub(super) fn job_before_switch(&mut self) {
        if self.job.report_when <= 1 && !self.job.wo.is_empty() {
            self.job_make_report(false);
        }
    }
    /// Start the Excel report for the open job in the background: the day
    /// file is saved first, then the report, the master log and the network
    /// copy. `job_poll_reports` shows the result. False when there is no job.
    pub(super) fn job_make_report(&mut self, manual: bool) -> bool {
        self.job_report_start(manual, false)
    }
    /// Save button: the report, while recording goes on into the same file.
    fn job_make_report_keep_open(&mut self, manual: bool) -> bool {
        self.job_report_start(manual, true)
    }
    fn job_report_start(&mut self, manual: bool, keep_open: bool) -> bool {
        if self.job.wo.is_empty() {
            return false;
        }
        let saved = if keep_open {
            self.job_ui.recorder.checkpoint()
        } else {
            self.job_ui.recorder.close_background()
        };
        let folder = self.job.folder_path();
        let (wo, device) = (self.job.wo.clone(), self.job.device.clone());
        let (lang, shop) = (self.job.report_lang.clone(), self.job.report_shop.clone());
        let net = self.job.net_copy.then(|| self.job.net_folder.clone());
        let err_slot = self.dib.net_err.clone();
        let handle = std::thread::spawn(move || {
            saved.wait();
            // one report at a time: two (Save twice, switch then Save) would
            // write the same temporary files and could mix them
            static REPORT_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
            let _one = REPORT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let inp = super::report::ReportInput {
                folder: &folder,
                wo: &wo,
                device: &device,
                lang: &lang,
                shop: &shop,
            };
            let p = super::report::make_job_report(&inp)?;
            let _ = super::report::make_master_log(&folder);
            // A missing server can take many seconds to answer: copy on its
            // own thread and report a failure as a message.
            let copy = net.map(|net| {
                let files = [p.clone(), folder.join("RustyMeter-log.xlsx")];
                std::thread::spawn(move || {
                    for f in files {
                        if let Err(e) = super::report::net_copy(&f, &net) {
                            *err_slot.lock().unwrap() = Some(crate::trf!(
                                "⚠ Network copy failed: {e}",
                                "⚠ Falló la copia a la red: {e}"
                            ));
                            break;
                        }
                    }
                })
            });
            Ok((p, copy))
        });
        self.dib
            .reports
            .push(super::dib::ReportTask { handle, manual });
        true
    }

    /// Show the result of reports that finished in the background.
    pub(super) fn job_poll_reports(&mut self, now: f64) {
        let mut i = 0;
        while i < self.dib.reports.len() {
            if !self.dib.reports[i].handle.is_finished() {
                i += 1;
                continue;
            }
            let t = self.dib.reports.remove(i);
            match t.handle.join() {
                Ok(Ok((p, copy))) => {
                    self.dib.net_threads.extend(copy);
                    if t.manual {
                        self.job_toast(
                            crate::trf!("Saved · {}", "Guardado · {}", p.display()),
                            now,
                        );
                    }
                }
                Ok(Err(err)) => {
                    log::warn!("report failed: {err}");
                    let msg = if t.manual {
                        crate::trf!(
                            "⚠ Readings saved, but the Excel report failed: {err}",
                            "⚠ Lecturas guardadas, pero falló el reporte de Excel: {err}"
                        )
                    } else {
                        crate::trf!(
                            "⚠ Excel report not saved: {err}",
                            "⚠ Reporte de Excel no guardado: {err}"
                        )
                    };
                    self.dib.toast_pending = Some(msg);
                }
                Err(_) => {
                    self.dib.toast_pending = Some(
                        crate::brand::tr(
                            "⚠ Excel report stopped unexpectedly",
                            "⚠ El reporte de Excel se detuvo inesperadamente",
                        )
                        .into(),
                    )
                }
            }
        }
        self.dib.net_threads.retain(|h| !h.is_finished());
        if let Some(msg) = self.job_ui.recorder.take_close_errors().pop() {
            self.dib.toast_pending = Some(msg);
        }
    }
}

/// Text with the part that matches `q` highlighted (digits-only query also
/// matches inside the number, e.g. 7270 in BMP-WO-007270).
fn highlight(text: &str, q: &str, color: Color32, strong: bool) -> egui::text::LayoutJob {
    use egui::text::{LayoutJob, TextFormat};
    let font = egui::FontId::proportional(14.0);
    let mut job = LayoutJob::default();
    let normal = TextFormat {
        font_id: font.clone(),
        color,
        ..Default::default()
    };
    let hit = TextFormat {
        font_id: font,
        color: Color32::BLACK,
        background: Color32::from_rgb(0xff, 0xd1, 0x66),
        ..Default::default()
    };
    let q = q.trim();
    let pos = if q.is_empty() {
        None
    } else {
        text.to_lowercase().find(&q.to_lowercase())
    };
    let _ = strong;
    match pos {
        Some(i) if text.is_char_boundary(i) && text.is_char_boundary(i + q.len()) => {
            job.append(&text[..i], 0.0, normal.clone());
            job.append(&text[i..i + q.len()], 0.0, hit);
            job.append(&text[i + q.len()..], 0.0, normal);
        }
        _ => job.append(text, 0.0, normal),
    }
    job
}
