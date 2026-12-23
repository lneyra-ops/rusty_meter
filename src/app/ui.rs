use egui::{AtomExt, FontFamily, FontId, SliderClamping, TextWrapMode, Vec2};
use egui_dock::{DockArea, DockState, Style, TabViewer};
use egui_dropdown::DropDownBox;
use mio_serial::{DataBits, SerialPort, SerialPortBuilderExt};
use std::collections::VecDeque;

use crate::helpers::{format_measurement, powered_by};
use crate::multimeter::{GenScpi, MeterMode};

/// Mode-grid button size. Macro buttons use this as a minimum.
const MODE_BUTTON_SIZE: Vec2 = Vec2 { x: 70.0, y: 20.0 };
/// Wrap main-window macro buttons after this many mode-grid columns.
const MACRO_GRID_COLUMNS: usize = 4;
/// PSU V/I sliders: ~100 mA per pixel at 20 A full scale.
const PSU_SLIDER_WIDTH: f32 = 250.0;
/// Rail click/drag grid. A 60 V / 250 px bar is ~0.25 V/pixel, so some tenths
/// are skipped. Typing in the number box is still millivolts.
const PSU_RAIL_STEP: f64 = 0.1;

/// Rail snaps to `PSU_RAIL_STEP` from the pointer (no extra drag state).
/// `SliderClamping::Edits` so a typed milli value is not rounded on the next frame.
fn psu_setpoint_row(ui: &mut egui::Ui, val: &mut f32, max: f32, label: &str) -> egui::Response {
    ui.horizontal(|ui| {
        let rail = ui.add(
            egui::Slider::new(val, 0.0..=max)
                .show_value(false)
                .step_by(PSU_RAIL_STEP)
                .smart_aim(false)
                .clamping(SliderClamping::Edits),
        );
        let num = ui.add(
            egui::DragValue::new(val)
                .range(0.0..=max)
                .speed(PSU_RAIL_STEP)
                .min_decimals(3)
                .fixed_decimals(3),
        );
        ui.label(label);
        rail.union(num)
    })
    .inner
}

fn psu_drag_value_min_x(ui: &egui::Ui, max: f32, decimals: usize) -> f32 {
    let sample = format!("{max:.decimals$}");
    let font_id = ui.style().drag_value_text_style.resolve(ui.style());
    let text_w = ui
        .painter()
        .layout_no_wrap(sample, font_id, egui::Color32::WHITE)
        .size()
        .x;
    text_w + 2.0 * ui.spacing().button_padding.x
}

fn psu_slider_commit(resp: &egui::Response, editing: &mut bool) -> bool {
    if resp.has_focus() || resp.dragged() {
        *editing = true;
    }
    if *editing && (resp.drag_stopped() || resp.lost_focus()) {
        *editing = false;
        true
    } else {
        false
    }
}

/// Outer width of two mode buttons plus the gap between them.
fn two_mode_button_span(ui: &egui::Ui) -> f32 {
    2.0 * MODE_BUTTON_SIZE.x + ui.spacing().item_spacing.x
}

fn macro_name_fits_one_cell(ui: &egui::Ui, name: &str) -> bool {
    let font_id = egui::TextStyle::Button.resolve(ui.style());
    let galley = ui
        .painter()
        .layout_no_wrap(name.to_owned(), font_id, ui.visuals().text_color());
    galley.size().x + 2.0 * ui.spacing().button_padding.x <= MODE_BUTTON_SIZE.x
}

// Enum to represent tab types
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum PlotTab {
    Graph,
    Histogram,
}

// Tab viewer implementation for PlotTab
struct PlotTabViewer<'a> {
    values: &'a mut VecDeque<f64>,
    psu_curr: Option<&'a mut VecDeque<f64>>,
    psu_power: Option<&'a mut VecDeque<f64>>,
    psu_style: Option<super::graph::PsuGraphStyle>,
    hist_values: &'a mut VecDeque<f64>,
    reverse_graph: &'a mut bool,
    graph_line_color: egui::Color32,
    hist_bar_color: egui::Color32,
    mem_depth: &'a mut usize,
    curr_meas: f64,
    metermode: MeterMode,
    graph_config: &'a mut super::graph::GraphConfig,
    hist_collect_active: &'a mut bool,
    hist_collect_interval_ms: &'a mut u64,
    hist_mem_depth: &'a mut usize,
    mem_depth_max: usize,
    graph_update_interval_ms: &'a mut u64,
    graph_update_interval_max: u64,
    hist_mem_depth_max: usize,
    curr_unit: &'a str,
}

impl TabViewer for PlotTabViewer<'_> {
    type Tab = PlotTab;

    fn id(&mut self, tab: &mut Self::Tab) -> egui::Id {
        egui::Id::new(&*tab)
    }

    fn title(&mut self, tab: &mut Self::Tab) -> egui::WidgetText {
        match tab {
            PlotTab::Graph => crate::brand::tr("Graph", "Gráfica").into(),
            PlotTab::Histogram => crate::brand::tr("Histogram", "Histograma").into(),
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, tab: &mut Self::Tab) {
        match tab {
            PlotTab::Graph => {
                if let (Some(curr), Some(power), Some(style)) = (
                    self.psu_curr.as_mut(),
                    self.psu_power.as_mut(),
                    self.psu_style,
                ) {
                    super::graph::show_psu_graphs(
                        ui,
                        super::graph::PsuGraph {
                            volt: self.values,
                            curr,
                            power,
                            set_v: style.set_v,
                            set_i: style.set_i,
                            set_p: style.set_p,
                            color_v: style.color_v,
                            color_i: style.color_i,
                            color_p: style.color_p,
                        },
                        *self.reverse_graph,
                        self.mem_depth,
                        self.graph_update_interval_ms,
                        self.reverse_graph,
                        self.mem_depth_max,
                        self.graph_update_interval_max,
                    );
                } else {
                    super::graph::show_line_graph(
                        ui,
                        self.values,
                        *self.reverse_graph,
                        self.graph_line_color,
                        self.mem_depth,
                        self.graph_update_interval_ms,
                        self.reverse_graph,
                        self.mem_depth_max,
                        self.graph_update_interval_max,
                        self.curr_unit,
                        self.metermode,
                    );
                }
            }
            PlotTab::Histogram => super::graph::show_histogram(
                ui,
                self.hist_values,
                self.curr_meas,
                self.metermode,
                self.graph_config,
                self.hist_bar_color,
                self.hist_collect_active,
                self.hist_collect_interval_ms,
                self.hist_mem_depth,
                self.hist_mem_depth_max,
            ),
        }
    }
}

impl super::MyApp {
    /// Local CONT/DIOD threshold sliders. When `send_to_meter` is true, changes are sent via SCPI.
    fn show_cont_diod_threshold_sliders(&mut self, ui: &mut egui::Ui, send_to_meter: bool) {
        if self.metermode == MeterMode::Cont {
            let threshold_slider = ui.add(
                egui::Slider::new(&mut self.cont_threshold, 0..=1000)
                    .text(crate::brand::tr("Threshold (Ω)", "Umbral (Ω)"))
                    .step_by(1.0)
                    .clamping(SliderClamping::Always),
            );
            if send_to_meter && (threshold_slider.drag_stopped() || threshold_slider.lost_focus()) {
                self.queue_scpi(format!("CONT:THREshold {}\n", self.cont_threshold), true);
            }
        } else if self.metermode == MeterMode::Diod {
            let threshold_slider = ui.add(
                egui::Slider::new(&mut self.diod_threshold, 0.0..=3.0)
                    .text(crate::brand::tr("Threshold (V)", "Umbral (V)"))
                    .step_by(0.1)
                    .clamping(SliderClamping::Always),
            );
            if send_to_meter && (threshold_slider.drag_stopped() || threshold_slider.lost_focus()) {
                self.queue_scpi(format!("DIOD:THREshold {}\n", self.diod_threshold), true);
            }
        }
    }

    fn scpi_macros_on_main(&self) -> bool {
        self.connection_type == super::ConnectionType::ScpiSerial
            && self.connection_state == super::ConnectionState::Connected
            && !self.is_read_only()
    }

    fn show_record_macro_button(&mut self, ui: &mut egui::Ui) {
        if !self.scpi_macros_on_main() {
            return;
        }
        let rec_label = if self.macro_recording {
            crate::brand::tr("Stop recording", "Detener grabación")
        } else {
            crate::brand::tr("Record macro", "Grabar macro")
        };
        let rec_btn = egui::Button::new(rec_label).selected(self.macro_recording);
        if ui.add(rec_btn).clicked() {
            if self.macro_recording {
                self.finish_macro_recording();
            } else {
                self.macro_recording = true;
                self.macro_record_buffer.clear();
            }
        }
        if self.macro_recording {
            ui.colored_label(egui::Color32::RED, "REC");
        }
    }

    fn matching_button_macros(&self) -> Vec<(String, String)> {
        let idn = self.device.lock().unwrap().clone();
        if idn.is_empty() {
            return Vec::new();
        }
        self.scpi_macros
            .iter()
            .filter(|m| m.show_as_button && m.applies_to.matches(&idn))
            .map(|m| (m.id.clone(), m.name.clone()))
            .collect()
    }

    fn show_macro_buttons(&mut self, ui: &mut egui::Ui, separator: bool) {
        let buttons = self.matching_button_macros();
        if buttons.is_empty() {
            return;
        }
        // `separator` / `horizontal_wrapped` expand to available width. This
        // box sits in a horizontal row, so that would stretch infinitely.
        let width = ui.min_rect().width();
        let two_cell = two_mode_button_span(ui).min(width);
        let two_cell_text = (two_cell - 2.0 * ui.spacing().button_padding.x).max(1.0);
        let mut rows: Vec<Vec<(String, String, bool)>> = vec![Vec::new()];
        let mut row_cols = 0usize;
        for (id, name) in buttons {
            let two_wide = !macro_name_fits_one_cell(ui, &name);
            let cols = if two_wide { 2 } else { 1 };
            if row_cols > 0 && row_cols + cols > MACRO_GRID_COLUMNS {
                rows.push(Vec::new());
                row_cols = 0;
            }
            rows.last_mut().unwrap().push((id, name, two_wide));
            row_cols += cols;
        }
        ui.scope(|ui| {
            ui.set_width(width);
            if separator {
                ui.separator();
            }
            for row in rows {
                ui.horizontal(|ui| {
                    for (id, name, two_wide) in row {
                        let clicked = ui
                            .scope(|ui| {
                                let (slot_w, label, min_size) = if two_wide {
                                    (
                                        two_cell,
                                        name.atom_max_width(two_cell_text)
                                            .atom_shrink(true)
                                            .atom_align(egui::Align2::CENTER_CENTER),
                                        Vec2::new(two_cell, MODE_BUTTON_SIZE.y),
                                    )
                                } else {
                                    (
                                        MODE_BUTTON_SIZE.x,
                                        name.atom_align(egui::Align2::CENTER_CENTER),
                                        MODE_BUTTON_SIZE,
                                    )
                                };
                                ui.set_min_width(slot_w);
                                ui.set_max_width(slot_w);
                                let btn = egui::Button::new(label)
                                    .wrap_mode(TextWrapMode::Wrap)
                                    .min_size(min_size);
                                ui.add(btn).clicked()
                            })
                            .inner;
                        if clicked
                            && let Some(body) = self
                                .scpi_macros
                                .iter()
                                .find(|m| m.id == id)
                                .map(|m| m.body.clone())
                        {
                            self.run_macro_body(&body, false);
                        }
                    }
                });
            }
        });
    }

    fn show_psu_panel(&mut self, ui: &mut egui::Ui) {
        let frame = |fill: egui::Color32| egui::Frame {
            inner_margin: 12.0.into(),
            outer_margin: 24.0.into(),
            corner_radius: 5.0.into(),
            shadow: epaint::Shadow {
                offset: [8, 12],
                blur: 16,
                spread: 0,
                color: egui::Color32::from_black_alpha(180),
            },
            fill,
            stroke: egui::Stroke::new(1.0, egui::Color32::GRAY),
        };
        let model = self.psu_model;
        let fault = self.psu.ovp_fault || self.psu.ocp_fault || self.psu.otp_fault;
        ui.horizontal(|ui| {
            frame(self.box_background_color).show(ui, |ui| {
                ui.style_mut().wrap_mode = Some(TextWrapMode::Extend);
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        let num_font = FontId {
                            size: 28.0,
                            family: FontFamily::Name("B612Mono-Bold".into()),
                        };
                        let unit_font = FontId {
                            size: 14.0,
                            family: FontFamily::Name("B612Mono-Bold".into()),
                        };
                        let col_w = ui
                            .painter()
                            .layout_no_wrap(
                                "00000.000".into(),
                                num_font.clone(),
                                egui::Color32::WHITE,
                            )
                            .size()
                            .x;
                        for (val, unit, color) in [
                            (self.psu.meas_v, "V", self.graph_line_color),
                            (self.psu.meas_i, "A", self.graph_line_color_secondary),
                            (self.psu.meas_p, "W", self.graph_line_color_tertiary),
                        ] {
                            let (num, u) = crate::psu::format_qty(val, unit);
                            ui.allocate_ui_with_layout(
                                Vec2 { x: col_w, y: 48.0 },
                                egui::Layout::top_down(egui::Align::RIGHT),
                                |ui| {
                                    ui.label(
                                        egui::RichText::new(num)
                                            .color(color)
                                            .font(num_font.clone()),
                                    );
                                    ui.label(
                                        egui::RichText::new(u).color(color).font(unit_font.clone()),
                                    );
                                },
                            );
                            ui.add_space(12.0);
                        }
                    });
                    ui.horizontal(|ui| {
                        let fault_red = egui::Color32::from_rgb(220, 40, 40);
                        let (label, color) = if fault {
                            (
                                format!(
                                    "FAULT{}",
                                    match (
                                        self.psu.ovp_fault,
                                        self.psu.ocp_fault,
                                        self.psu.otp_fault
                                    ) {
                                        (true, _, _) => " OVP",
                                        (_, true, _) => " OCP",
                                        _ => " OTP",
                                    }
                                ),
                                fault_red,
                            )
                        } else {
                            let c = match self.psu.run {
                                crate::psu::PsuRunMode::Cv => self.graph_line_color,
                                crate::psu::PsuRunMode::Cc => self.graph_line_color_secondary,
                                crate::psu::PsuRunMode::Standby => egui::Color32::GRAY,
                                crate::psu::PsuRunMode::Fault => fault_red,
                            };
                            (self.psu.run.label().to_owned(), c)
                        };
                        ui.colored_label(color, label);
                        ui.label(model.display_name());
                    });
                });
            });

            let ovp_max = model.ovp_max().max(self.psu.ovp);
            let ocp_max = model.ocp_max().max(self.psu.ocp);
            let num_max = model.v_max.max(model.i_max).max(ovp_max).max(ocp_max);
            let drag_w = psu_drag_value_min_x(ui, num_max, 3);

            frame(self.box_background_color).show(ui, |ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().slider_width = PSU_SLIDER_WIDTH;
                    ui.spacing_mut().interact_size.x = drag_w;
                    ui.label(crate::brand::tr("Setpoints", "Valores fijados"));
                    let mut v = self.psu.set_v;
                    let v_slider = psu_setpoint_row(ui, &mut v, model.v_max, "V");
                    if v_slider.changed() {
                        self.psu.set_v = v;
                        if v_slider.dragged() || v_slider.drag_started() {
                            self.psu_plot_v = v;
                        }
                    }
                    if psu_slider_commit(&v_slider, &mut self.psu_edit.set_v) {
                        self.psu_plot_v = self.psu.set_v;
                        self.queue_scpi(crate::psu::set_volt(self.psu.set_v), true);
                    }
                    let mut i = self.psu.set_i;
                    let i_slider = psu_setpoint_row(ui, &mut i, model.i_max, "A");
                    if i_slider.changed() {
                        self.psu.set_i = i;
                        if i_slider.dragged() || i_slider.drag_started() {
                            self.psu_plot_i = i;
                        }
                    }
                    if psu_slider_commit(&i_slider, &mut self.psu_edit.set_i) {
                        self.psu_plot_i = self.psu.set_i;
                        self.queue_scpi(crate::psu::set_curr(self.psu.set_i), true);
                    }
                    let mut ovp = self.psu.ovp;
                    let ovp_sl = psu_setpoint_row(ui, &mut ovp, ovp_max, "OVP");
                    if ovp_sl.changed() {
                        self.psu.ovp = ovp;
                    }
                    if psu_slider_commit(&ovp_sl, &mut self.psu_edit.ovp) {
                        self.queue_scpi(crate::psu::set_ovp(self.psu.ovp), true);
                    }
                    let mut ocp = self.psu.ocp;
                    let ocp_sl = psu_setpoint_row(ui, &mut ocp, ocp_max, "OCP");
                    if ocp_sl.changed() {
                        self.psu.ocp = ocp;
                    }
                    if psu_slider_commit(&ocp_sl, &mut self.psu_edit.ocp) {
                        self.queue_scpi(crate::psu::set_ocp(self.psu.ocp), true);
                    }
                    let on = self.psu.output_on;
                    let out_label = if on { "OUTPUT ON" } else { "OUTPUT OFF" };
                    let out_btn = egui::Button::new(out_label)
                        .selected(on)
                        .min_size(Vec2 { x: 140.0, y: 28.0 });
                    if ui.add(out_btn).clicked() {
                        self.psu.output_on = !on;
                        self.queue_scpi(crate::psu::set_output(self.psu.output_on), true);
                    }
                });
            });

            if !self.matching_button_macros().is_empty() {
                let macros_w = MACRO_GRID_COLUMNS as f32 * MODE_BUTTON_SIZE.x
                    + (MACRO_GRID_COLUMNS - 1) as f32 * ui.spacing().item_spacing.x;
                frame(self.box_background_color).show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.set_min_width(macros_w);
                        ui.set_max_width(macros_w);
                        ui.label(crate::brand::tr("Macros", "Macros"));
                        self.show_macro_buttons(ui, false);
                    });
                });
            }
        });
    }

    /// Sampling rate, range, beeper and auto-scale controls.
    pub(super) fn show_meter_options(&mut self, ui: &mut egui::Ui) {
        if self.is_read_only() {
            ui.label(
                egui::RichText::new(crate::brand::tr(
                    "Range controlled on device",
                    "Rango controlado en el equipo",
                ))
                .italics(),
            );
            self.show_cont_diod_threshold_sliders(ui, false);
        } else {
            let ratebox = egui::ComboBox::from_label(crate::brand::tr("Sampling Rate", "Muestreo"))
                .show_index(ui, &mut self.curr_rate, self.ratecmd.len(), |i| {
                    self.ratecmd.get_opt(i).0
                });
            if ratebox.changed() {
                self.confstring = self
                    .ratecmd
                    .gen_scpi(self.ratecmd.get_opt(self.curr_rate).0);
                self.queue_scpi(self.confstring.clone(), true);
                if self.value_debug {
                    println!("Selected Rate changed: {}", self.confstring);
                }
            }
            if let Some(rangecmd) = &self.rangecmd {
                let rangebox = egui::ComboBox::from_label(crate::brand::tr("Range", "Rango"))
                    .show_index(ui, &mut self.curr_range, rangecmd.len(), |i| {
                        rangecmd.get_opt(i).0
                    });
                if rangebox.changed() {
                    self.meter_auto_range = self.curr_range == 0;
                    self.confstring = rangecmd.gen_scpi(rangecmd.get_opt(self.curr_range).0);
                    self.queue_scpi(self.confstring.clone(), true);
                    if self.value_debug {
                        println!("Selected Range changed: {}", self.confstring);
                    }
                }
            }
            // Beeper + thresholds for SCPI CONT/DIOD
            if self.metermode == MeterMode::Cont || self.metermode == MeterMode::Diod {
                let mut beeper = self.beeper_enabled;
                // continuity always beeps: locked while the meter's beeper is on
                let cont = self.metermode == MeterMode::Cont && self.beeper_enabled;
                if cont {
                    beeper = true;
                }
                if ui
                    .add_enabled(
                        !cont,
                        egui::Checkbox::new(&mut beeper, crate::brand::tr("Beeper", "Pitido")),
                    )
                    .on_disabled_hover_text(crate::brand::tr(
                        "Always on in continuity",
                        "Siempre activo en continuidad",
                    ))
                    .changed()
                {
                    self.beeper_enabled = beeper;
                    self.cont_beep_tries = 0; // a click is a fresh try
                    self.queue_scpi(
                        if beeper {
                            "SYST:BEEP:STATe ON\n"
                        } else {
                            "SYST:BEEP:STATe OFF\n"
                        },
                        true,
                    );
                }
                self.show_cont_diod_threshold_sliders(ui, true);
            }
        }

        // SI-based meters (SCPI, 86E): same auto-scale control.
        // LCD/HID Victors use fixed glass text / no magnitude auto-scale.
        let show_auto_scale = match self.connection_type {
            #[cfg(not(target_arch = "wasm32"))]
            super::ConnectionType::Victor86bcdSerial | super::ConnectionType::VictorHid => false,
            _ => true,
        };
        if show_auto_scale {
            let mut auto_scale = self.auto_scale_units(&self.metermode);
            if ui
                .checkbox(
                    &mut auto_scale,
                    crate::brand::tr("Units like the meter", "Unidades como el medidor"),
                )
                .on_hover_text(crate::brand::tr(
                    "Auto scale values and show prefixed units like mV/mΩ/kΩ",
                    "Escalar valores automáticamente y mostrar unidades como mV/mΩ/kΩ",
                ))
                .changed()
            {
                self.set_auto_scale_units(self.metermode, auto_scale);
            }
        }
    }

    /// Value and unit as the big display shows them.
    pub(super) fn lcd_text(&self) -> (String, String) {
        #[cfg(not(target_arch = "wasm32"))]
        let (formatted_value, display_unit) = {
            // 86B/C/D only: glass text from segment decode.
            let lcd_override = if self.connection_type == super::ConnectionType::Victor86bcdSerial
                && !crate::helpers::is_meter_overload(self.curr_meas, self.metermode)
                && !self.victor_lcd_display.is_empty()
            {
                Some((self.victor_lcd_display.as_str(), self.curr_unit.as_str()))
            } else {
                None
            };
            // 86B/C/D: lcd_override. HID: no auto-scale.
            // SCPI: format_measurement(auto_scale).
            // 86E: ON → SI + magnitude auto; OFF → decoder unit (meter range).
            let auto_scale = match self.connection_type {
                super::ConnectionType::Victor86bcdSerial | super::ConnectionType::VictorHid => {
                    false
                }
                _ => self.auto_scale_units(&self.metermode),
            };
            let (formatted_value, mut display_unit) = {
                let use_meter_unit = self.connection_type == super::ConnectionType::Victor86eSerial
                    && !auto_scale
                    && !self.curr_unit.is_empty()
                    && self.curr_meas.is_finite()
                    && !crate::helpers::is_meter_overload(self.curr_meas, self.metermode);

                // OWON (SCPI): same unit and digits as the meter's own screen.
                let owon =
                    if self.connection_type == super::ConnectionType::ScpiSerial && auto_scale {
                        self.rangecmd.as_ref().and_then(|rc| {
                            let names: Vec<&str> = (0..rc.len())
                                .map(|i| rc.get_opt(i).0)
                                .filter(|n| !n.eq_ignore_ascii_case("auto"))
                                .collect();
                            let live = self
                                .live_range
                                .as_ref()
                                .filter(|(m, _)| *m == self.metermode)
                                .and_then(|(_, raw)| rc.index_of_param(raw))
                                .map(|i| rc.get_opt(i).0)
                                .filter(|n| !n.eq_ignore_ascii_case("auto"));
                            // 5½-digit models (XDM1051 / 3051) show one digit more
                            let big = self.curr_meter.contains("51");
                            let mut digits = if big { 6 } else { 5 };
                            // full resolution only on Slow (OWON manual)
                            if self.ratecmd.get_opt(self.curr_rate).1 != "S" {
                                digits -= 1;
                            }
                            let over = if self.curr_meter.contains("1051") {
                                1.5
                            } else {
                                1.1
                            };
                            crate::helpers::owon_text(
                                self.curr_meas,
                                self.metermode,
                                &names,
                                live,
                                digits,
                                over,
                            )
                        })
                    } else {
                        None
                    };
                if let Some((text, unit)) = owon {
                    (text, unit)
                } else if use_meter_unit {
                    // What the meter “sends” as unit for this range.
                    let scaled =
                        crate::victor_es519xx::si_to_meter_unit(self.curr_meas, &self.curr_unit);
                    let (num, _) = format_measurement(
                        scaled,
                        10,
                        1_000_000.0,
                        0.000001,
                        &self.metermode,
                        false,
                        None,
                    );
                    (num, self.curr_unit.clone())
                } else {
                    format_measurement(
                        self.curr_meas,
                        10,
                        1_000_000.0,
                        0.000001,
                        &self.metermode,
                        auto_scale,
                        lcd_override,
                    )
                }
            };
            // Temp unit from decoder (°C / °F); formatter defaults to °C.
            if self.metermode == MeterMode::Temp && !self.curr_unit.is_empty() {
                display_unit = self.curr_unit.clone();
            }
            (formatted_value, display_unit)
        };
        #[cfg(target_arch = "wasm32")]
        let (formatted_value, display_unit) = format_measurement(
            self.curr_meas,
            10,
            1_000_000.0,
            0.000001,
            &self.metermode,
            self.auto_scale_units(&self.metermode),
            None,
        );

        (formatted_value, display_unit)
    }

    /// Connection type, port and Connect/Disconnect (plus status line).
    pub(super) fn show_connection_block(
        &mut self,
        ui: &mut egui::Ui,
        connect_now: &mut bool,
        compact: bool,
    ) {
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    if !compact {
                        self.show_profile_combo(ui);
                        ui.separator();
                    }
                    ui.label(crate::brand::tr("Connection:", "Conexión:"));
                    // Can't switch type while connected: the old task would keep running.
                    let locked = self.connection_state != super::ConnectionState::Disconnected;
                    ui.add_enabled_ui(!locked, |ui| {
                        egui::ComboBox::from_id_salt("connection_type")
                            .selected_text(match self.connection_type {
                                super::ConnectionType::ScpiSerial => "SCPI Serial (OWON)",
                                super::ConnectionType::VictorHid => "Victor USB HID (86B/C/D)",
                                super::ConnectionType::Victor86bcdSerial => {
                                    "Victor Serial (86B/C/D)"
                                }
                                super::ConnectionType::Victor86eSerial => "Victor Serial (86E)",
                            })
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut self.connection_type,
                                    super::ConnectionType::ScpiSerial,
                                    "SCPI Serial (OWON)",
                                );
                                ui.selectable_value(
                                    &mut self.connection_type,
                                    super::ConnectionType::VictorHid,
                                    "Victor USB HID (86B/C/D)",
                                );
                                ui.selectable_value(
                                    &mut self.connection_type,
                                    super::ConnectionType::Victor86bcdSerial,
                                    "Victor Serial (86B/C/D)",
                                );
                                ui.selectable_value(
                                    &mut self.connection_type,
                                    super::ConnectionType::Victor86eSerial,
                                    "Victor Serial (86E)",
                                );
                            });
                    });
                    if !locked
                        && ui
                            .small_button("⟳")
                            .on_hover_text(crate::brand::tr(
                                "Refresh port list",
                                "Actualizar lista de puertos",
                            ))
                            .clicked()
                    {
                        self.refresh_serial_ports();
                    }
                }

                match self.connection_type {
                    #[cfg(target_arch = "wasm32")]
                    super::ConnectionType::ScpiSerial => {
                        ui.label(crate::brand::tr("Serial port:", "Puerto serie:"));
                        ui.add(
                            DropDownBox::from_iter(
                                &self.portlist,
                                "portlistbox",
                                &mut self.serial_port,
                                |ui, text| ui.selectable_label(false, text),
                            )
                            .desired_width(150.0)
                            .select_on_focus(true)
                            .filter_by_input(false),
                        );
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    super::ConnectionType::ScpiSerial
                    | super::ConnectionType::Victor86bcdSerial
                    | super::ConnectionType::Victor86eSerial => {
                        ui.label(crate::brand::tr("Serial port:", "Puerto serie:"));
                        ui.add(
                            DropDownBox::from_iter(
                                &self.portlist,
                                "portlistbox",
                                &mut self.serial_port,
                                |ui, text| ui.selectable_label(false, text),
                            )
                            .desired_width(150.0)
                            .select_on_focus(true)
                            .filter_by_input(false),
                        );
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    super::ConnectionType::VictorHid => {
                        ui.label(crate::brand::tr("HID device:", "Dispositivo HID:"));
                        let mut selected_idx = self
                            .hid_devicelist
                            .iter()
                            .position(|(path, _)| path == &self.hid_device_path)
                            .unwrap_or(0);
                        egui::ComboBox::from_id_salt("hid_devicelist")
                            .selected_text(
                                self.hid_devicelist
                                    .get(selected_idx)
                                    .map(|(_, l)| l.as_str())
                                    .unwrap_or(crate::brand::tr(
                                        "No Victor device found",
                                        "No se encontró un equipo Victor",
                                    )),
                            )
                            .show_ui(ui, |ui| {
                                for (idx, (path, label)) in self.hid_devicelist.iter().enumerate() {
                                    if ui.selectable_value(&mut selected_idx, idx, label).clicked()
                                    {
                                        self.hid_device_path = path.clone();
                                    }
                                }
                            });
                        if let Some((path, _)) = self.hid_devicelist.get(selected_idx) {
                            self.hid_device_path = path.clone();
                        }
                        if ui
                            .button(crate::brand::tr("Refresh", "Actualizar"))
                            .clicked()
                        {
                            self.refresh_hid_devices();
                        }
                    }
                }

                match self.connection_state {
                    super::ConnectionState::Disconnected => {
                        let clicked = ui.button(crate::brand::tr("Connect", "Conectar")).clicked();
                        if clicked {
                            self.user_disconnected = false;
                            // Meter got a new COM number: follow it.
                            if self.connection_type == super::ConnectionType::ScpiSerial {
                                self.refresh_serial_ports();
                                {
                                    if let Some(p) = self.moved_meter_port() {
                                        self.dib.toast_pending = Some(crate::trf!(
                                            "Meter moved to {} – connecting there",
                                            "El medidor pasó a {} – conectando ahí",
                                            p
                                        ));
                                        self.serial_port = p;
                                    }
                                }
                            }
                        }
                        if clicked || *connect_now {
                            *connect_now = false;
                            self.got_reading = false;
                            self.connection_state = super::ConnectionState::Connecting;
                            self.connection_error = None;
                            self.waiting_shown = false;

                            match self.connection_type {
                                super::ConnectionType::ScpiSerial => {
                                    match mio_serial::new(&self.serial_port, self.baud_rate)
                                        .open_native_async()
                                    {
                                        Ok(serial) => {
                                            self.serial = Some(serial);
                                            if let Some(ref mut serial) = self.serial {
                                                let _ = serial.set_data_bits(DataBits::Eight);
                                                let _ =
                                                    serial.set_stop_bits(mio_serial::StopBits::One);
                                                let _ = serial.set_parity(mio_serial::Parity::None);
                                                self.connection_state =
                                                    super::ConnectionState::Connected;
                                                self.curr_meter = "OWON XDM1041".to_owned();
                                                self.spawn_serial_task();
                                            }
                                        }
                                        Err(e) => {
                                            self.connection_state =
                                                super::ConnectionState::Disconnected;
                                            self.connection_error = Some(self.open_error_text(&e));
                                            self.waiting_shown = false;
                                        }
                                    }
                                }
                                #[cfg(not(target_arch = "wasm32"))]
                                super::ConnectionType::VictorHid => {
                                    if self.hid_device_path.is_empty() {
                                        self.connection_state =
                                            super::ConnectionState::Disconnected;
                                        self.connection_error = Some(
                                            crate::brand::tr(
                                                "No Victor HID device selected",
                                                "Ningún equipo Victor HID elegido",
                                            )
                                            .to_owned(),
                                        );
                                    } else {
                                        self.connection_state = super::ConnectionState::Connected;
                                        self.curr_meter = "Victor 86B/C/D".to_owned();
                                        self.rangecmd = None;
                                        self.spawn_hid_task();
                                    }
                                }
                                #[cfg(not(target_arch = "wasm32"))]
                                super::ConnectionType::Victor86bcdSerial => {
                                    match super::open_victor_8n1_serial(
                                        &self.serial_port,
                                        crate::victor_dm1107::VICTOR_86BCD_BAUD,
                                    ) {
                                        Ok(serial) => {
                                            self.serial = Some(serial);
                                            self.connection_state =
                                                super::ConnectionState::Connected;
                                            self.curr_meter = "Victor 86B/C/D (DM1107)".to_owned();
                                            self.rangecmd = None;
                                            self.spawn_victor_86bcd_serial_task();
                                        }
                                        Err(e) => {
                                            self.connection_state =
                                                super::ConnectionState::Disconnected;
                                            self.connection_error = Some(crate::trf!(
                                                "Failed to connect: {}",
                                                "No se pudo conectar: {}",
                                                e
                                            ));
                                        }
                                    }
                                }
                                #[cfg(not(target_arch = "wasm32"))]
                                super::ConnectionType::Victor86eSerial => {
                                    match super::open_victor_7o1_serial(
                                        &self.serial_port,
                                        crate::victor_es519xx::VICTOR_86E_BAUD,
                                    ) {
                                        Ok(serial) => {
                                            self.serial = Some(serial);
                                            self.connection_state =
                                                super::ConnectionState::Connected;
                                            self.curr_meter = "Victor 86E".to_owned();
                                            self.rangecmd = None;
                                            self.spawn_victor_86e_serial_task();
                                        }
                                        Err(e) => {
                                            self.connection_state =
                                                super::ConnectionState::Disconnected;
                                            self.connection_error = Some(crate::trf!(
                                                "Failed to connect: {}",
                                                "No se pudo conectar: {}",
                                                e
                                            ));
                                        }
                                    }
                                }
                            }
                        }
                    }
                    super::ConnectionState::Connecting => {
                        ui.label(crate::brand::tr("Connecting...", "Conectando..."));
                    }
                    super::ConnectionState::Connected => {
                        if ui
                            .button(crate::brand::tr("Disconnect", "Desconectar"))
                            .clicked()
                        {
                            self.user_disconnected = true; // stay off until Connect
                            self.reconnect_pending = false;
                            self.disconnect();
                        }
                    }
                }

                if !compact {
                    // Recording button
                    if ui
                        .button(crate::brand::tr("Start Recording", "Iniciar grabación"))
                        .clicked()
                    {
                        self.recording_open = true;
                    }
                    self.show_record_macro_button(ui);
                }
            });

            ui.horizontal(|ui| {
                let device = self.device.lock().unwrap();
                match self.connection_state {
                    super::ConnectionState::Disconnected => {
                        if let Some(ref error) = self.connection_error {
                            ui.label(egui::RichText::new(error).color(egui::Color32::RED));
                        } else {
                            ui.label(crate::brand::tr("Not connected.", "Sin conexión."));
                        }
                    }
                    super::ConnectionState::Connecting => {
                        ui.label(crate::brand::tr(
                            "Attempting to connect...",
                            "Intentando conectar...",
                        ));
                    }
                    super::ConnectionState::Connected => {
                        if !device.is_empty() {
                            ui.label(crate::brand::tr("Connected to: ", "Conectado a: "));
                            ui.label(&*device);
                        } else {
                            ui.label(crate::brand::tr(
                                "Connected, awaiting device ID...",
                                "Conectado, esperando el ID del equipo...",
                            ));
                        }
                    }
                }
                #[cfg(not(target_arch = "wasm32"))]
                self.show_profile_notice(ui);
            });
        });
    }

    /// Called by the framework to save state before shutdown.
    pub fn save(&mut self, storage: &mut dyn eframe::Storage) {
        // eframe calls this every 30 s too: only start a background save here.
        // (Closing the file rewrote the whole day on the screen thread and
        // read it back on the next row – a freeze that grew all day.) The
        // file is closed for good in app_close_requested.
        self.job_ui.recorder.flush();
        // Save recording data if recording is active (in the background,
        // only when there are new rows)
        if self.recording_active {
            self.save_recording_background();
        }
        if self.scpi_is_psu {
            self.remember_psu_setpoints();
        }
        eframe::set_value(storage, eframe::APP_KEY, self);
    }

    /// RAILMETER_FRAMELOG=1: print every pause of the window over 150 ms
    /// (test aid for the soak test; nothing happens without the variable).
    fn frame_log(&self) {
        use std::sync::{Mutex, OnceLock};
        static ON: OnceLock<bool> = OnceLock::new();
        static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
        if !*ON.get_or_init(|| std::env::var("RAILMETER_FRAMELOG").is_ok()) {
            return;
        }
        let now = std::time::Instant::now();
        let mut last = LAST.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(prev) = *last {
            let gap = now - prev;
            if gap > std::time::Duration::from_millis(150) {
                eprintln!(
                    "FRAMEGAP {} ms at {}",
                    gap.as_millis(),
                    chrono::Local::now().format("%H:%M:%S")
                );
            }
        }
        *last = Some(now);
    }

    /// Called each time the UI needs repainting, which may be many times per second.
    /// Take the readings the meter task sent (only the newest counts).
    /// `now`: egui time, or the stand-in clock while the window is hidden.
    pub(super) fn drain_serial(&mut self, now: f64) {
        let mut got_new = false;
        if let Some(ref mut rx) = self.serial_rx {
            loop {
                match rx.try_recv() {
                    Ok(Some(meas)) => {
                        self.curr_meas = meas;
                        self.last_sample_time = now;
                        got_new = true;
                        self.got_reading = true;
                    }
                    Ok(None) => {}
                    Err(tokio::sync::mpsc::error::TryRecvError::Empty) => break,
                    Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => {
                        self.meter_lost = true;
                        break;
                    }
                }
            }
        }
        if got_new && super::rawlog::active() {
            let (v, u) = self.dib_lcd_text(); // what the big display shows
            super::rawlog::note("shown", &format!("{} {u}", v.trim()));
        }
    }

    /// The window is minimized (or covered): eframe then calls only `logic`,
    /// never `ui`. Keep reading the meter, keep recording to the job file and
    /// handle a close from the taskbar, so nothing is missed while hidden.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn logic_hidden(&mut self, ctx: &egui::Context) {
        let hidden = std::mem::replace(&mut self.dib.logic_only, true);
        if !hidden {
            return; // a normal frame follows: ui() does the work
        }
        // egui's clock stands still while hidden: continue it from the last
        // shown frame with the wall clock
        let now = match self.dib.clock_anchor {
            Some((t, at)) => t + at.elapsed().as_secs_f64(),
            None => return,
        };
        if self.connection_type != super::ConnectionType::Victor86bcdSerial {
            self.drain_serial(now);
        }
        self.drain_meter_updates();
        self.meter_health_tick(now);
        // mode follows the meter while hidden too (recording waits for it)
        self.dib_push_trace(now);
        self.flush_cmd_backlog();
        self.job_record_tick(now);
        self.stream_tick();
        if ctx.input(|i| i.viewport().close_requested()) {
            self.app_close_requested(ctx);
        }
        self.app_close_tick(ctx, now);
        ctx.request_repaint_after(std::time::Duration::from_millis(
            std::cmp::min(self.graph_update_interval_ms, self.poll_interval_ms).max(50),
        ));
    }

    /// Meter lost (cable, power) and no-new-reading checks. Also runs while
    /// the window is hidden, so a frozen number is never recorded.
    pub(super) fn meter_health_tick(&mut self, now: f64) {
        // The meter task ended by itself: cable pulled, meter off or not answering.
        if self.meter_lost {
            self.meter_lost = false;
            let mut return_quiet = false;
            if self.connection_state == super::ConnectionState::Connected {
                // port there but never a reading (meter switched off): keep
                // trying quietly instead of "connected again / lost" every time
                let answered = self.got_reading;
                self.disconnect();
                if !answered && self.auto_connect && !self.user_disconnected {
                    self.connection_error = Some(crate::trf!(
                        "No answer from the meter on {} – is it switched on? Still trying…",
                        "El medidor en {} no responde – ¿está encendido? Sigo intentando…",
                        self.serial_port.trim()
                    ));
                    return_quiet = true;
                } else if self.auto_connect && !self.user_disconnected {
                    self.reconnect_pending = true;
                    self.connection_error = Some(
                        crate::brand::tr("Meter lost – it reconnects by itself when it's back (USB cable, power)", "Medidor perdido – se reconecta solo cuando vuelva (cable USB, corriente)")
                            .to_owned(),
                    );
                } else {
                    self.connection_error = Some(
                        crate::brand::tr(
                            "Meter lost – check the USB cable and power, then Connect",
                            "Medidor perdido – revisa el cable USB y la corriente, luego Conectar",
                        )
                        .to_owned(),
                    );
                }
                if !return_quiet {
                    self.dib.toast_pending = Some(
                        crate::brand::tr(
                            "⚠ Meter disconnected – readings stopped",
                            "⚠ Medidor desconectado – lecturas detenidas",
                        )
                        .to_owned(),
                    );
                }
            }
        }
        // No new reading for 3 s: show "no reading" instead of a frozen value,
        // so a stale number is never graphed, recorded or marked.
        if self.connection_state == super::ConnectionState::Connected && !self.scpi_is_psu {
            if self.last_sample_time == 0.0 {
                self.last_sample_time = now;
            } else if now - self.last_sample_time
                > (2.5 * self.poll_interval_ms as f64 / 1000.0).max(3.0)
                && self.curr_meas.is_finite()
            {
                self.curr_meas = f64::NAN;
            }
        }
    }

    /// Mode and status the meter task sent. Also called while the window is
    /// hidden, so the beeper rules keep working and the task never waits on
    /// a full channel.
    pub(super) fn drain_meter_updates(&mut self) {
        // Mode first: `adopt_mode` resets range to auto. The status snapshot
        // then applies AUTO?/RANGE? from the same poll.
        let mut mode_updates = Vec::new();
        if let Some(ref mut rx) = self.mode_rx {
            while let Ok(update) = rx.try_recv() {
                mode_updates.push(update);
            }
        }
        for (mode, unit) in mode_updates {
            let changed = mode != self.metermode;
            self.adopt_mode(mode, Some(&unit));
            if changed && self.value_debug {
                println!("Updated metermode to: {mode:?}");
            }
        }

        let mut status_updates = Vec::new();
        if let Some(ref mut rx) = self.status_rx {
            while let Ok(status) = rx.try_recv() {
                status_updates.push(status);
            }
        }
        for status in status_updates {
            self.apply_meter_status(status);
        }
    }

    pub fn update(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.frame_log();
        self.dib.logic_only = false;
        self.dib.clock_anchor = Some((ui.ctx().input(|i| i.time), std::time::Instant::now()));
        let is_web = cfg!(target_arch = "wasm32");
        let mut connect_now = false;

        #[cfg(not(target_arch = "wasm32"))]
        self.ensure_agent_io();

        // On startup, handle certain items once
        if !self.is_init {
            self.refresh_serial_ports();
            #[cfg(not(target_arch = "wasm32"))]
            self.refresh_hid_devices();
            // Apply initial sampling rate
            self.confstring = self
                .ratecmd
                .gen_scpi(self.ratecmd.get_opt(self.curr_rate).0);
            if let Some(tx) = self.serial_tx.clone() {
                let cmd = self.confstring.clone();
                let value_debug = self.value_debug;
                tokio::spawn(async move {
                    if let Err(e) = tx.send(cmd).await {
                        if value_debug {
                            println!("Failed to queue initial rate command: {}", e);
                        }
                    }
                });
            }
            // Initialize dock state
            let tabs = vec![PlotTab::Graph, PlotTab::Histogram];
            self.plot_dock_state = DockState::new(tabs);
            self.is_init = true;
        }
        // Connect automatically: on start and whenever the meter's port is back
        // (plugged in, switched on, freed by a closing window). Tries every 2 s
        // until Disconnect is pressed.
        if self.connection_state == super::ConnectionState::Connected && self.got_reading {
            self.remember_meter_usb();
        } else if self.connection_state != super::ConnectionState::Connected {
            self.usb_id_checked = false;
        }
        if self.reconnect_pending
            && self.connection_state == super::ConnectionState::Connected
            && self.got_reading
        {
            self.reconnect_pending = false;
            self.dib.toast_pending = Some(
                crate::brand::tr("Meter connected again", "Medidor conectado otra vez").to_owned(),
            );
        }
        #[cfg(not(target_arch = "wasm32"))]
        if self.auto_connect
            && !self.user_disconnected
            && self.connection_state == super::ConnectionState::Disconnected
        {
            let now = ui.ctx().input(|i| i.time);
            if now - self.auto_connect_last >= 2.0 {
                self.auto_connect_last = now;
                connect_now = self.auto_connect_ready();
            }
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(1000));
        }

        // Victor 86B/C/D serial: LCD text + mode from DM1107 frames (read-only, no SCPI ranges)
        #[cfg(not(target_arch = "wasm32"))]
        if self.connection_type == super::ConnectionType::Victor86bcdSerial {
            if let Some(rx) = &mut self.victor_86bcd_rx {
                loop {
                    let update = match rx.try_recv() {
                        Ok(u) => u,
                        Err(tokio::sync::mpsc::error::TryRecvError::Empty) => break,
                        Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => {
                            self.meter_lost = true;
                            break;
                        }
                    };
                    self.victor_lcd_display = update.display;
                    if let Some(v) = update.value {
                        self.curr_meas = v;
                        self.last_sample_time = ui.ctx().input(|i| i.time);
                        self.got_reading = true;
                    }
                    if update.mode != self.metermode {
                        self.metermode = update.mode;
                        self.curr_unit = update.unit;
                        self.values = VecDeque::new();
                        self.psu_curr_trace = VecDeque::new();
                        self.psu_power_trace = VecDeque::new();
                        self.hist_values = VecDeque::new();
                        self.rangecmd = None;
                        self.curr_range = 0;
                        if self.value_debug {
                            println!("Updated metermode to: {:?}", update.mode);
                        }
                    } else if self.curr_unit != update.unit {
                        self.curr_unit = update.unit;
                    }
                }
            }
        }

        // SCPI / Victor 86E / HID — all use serial_rx for the live value
        #[cfg(not(target_arch = "wasm32"))]
        let poll_serial_rx = self.connection_type != super::ConnectionType::Victor86bcdSerial;
        #[cfg(target_arch = "wasm32")]
        let poll_serial_rx = true;

        if poll_serial_rx {
            let now = ui.ctx().input(|i| i.time);
            self.drain_serial(now);
        }
        self.flush_cmd_backlog();
        #[cfg(not(target_arch = "wasm32"))]
        self.stream_tick();

        let now = ui.ctx().input(|i| i.time);
        self.meter_health_tick(now);

        // After *IDN? is stored on `device`, play dialect bootstrap then user connect macros.
        if self.connection_type == super::ConnectionType::ScpiSerial
            && self.connection_state == super::ConnectionState::Connected
        {
            let idn = self.device.lock().unwrap().clone();
            if !idn.is_empty()
                && crate::scpi_macro::looks_like_idn(&idn)
                && self.applied_idn.as_deref() != Some(idn.as_str())
            {
                self.apply_connect_sequence(&idn);
                self.applied_idn = Some(idn);
            }
        }

        self.drain_meter_updates();

        // Drain every pending PSU update. Sample and Status touch different
        // fields, so both kinds must be applied; within each kind only the last
        // value remains (graph/histogram also read curr_meas once per frame).
        let mut psu_updates = Vec::new();
        if let Some(ref mut rx) = self.psu_rx {
            while let Ok(update) = rx.try_recv() {
                psu_updates.push(update);
            }
        }
        for update in psu_updates {
            self.apply_psu_update(update);
        }

        // Handle graph and histogram updates and recording based on the configured interval
        let current_time = ui.ctx().input(|i| i.time); // Get current time in seconds
        let graph_interval = self.graph_update_interval_ms as f64 / 1000.0; // Convert ms to seconds
        if current_time - self.last_graph_update >= graph_interval {
            // Skip non-finite samples — histogram binning panics on Inf/NaN.
            if self.curr_meas.is_finite() {
                if !self.scpi_is_psu {
                    self.values.push_back(self.curr_meas);
                    #[cfg(not(target_arch = "wasm32"))]
                    self.observe_live_sample();
                }
                self.update_histogram(self.curr_meas); // Update histogram with new measurement
                self.trim_graph_traces();
                // Record measurement for fixed interval mode
                if self.recording_active
                    && matches!(self.recording_mode, super::RecordingMode::FixedInterval)
                    && current_time - self.last_record_time
                        >= self.recording_interval_ms as f64 / 1000.0
                {
                    self.record_measurement();
                    self.last_record_time = current_time;
                }
            }
            self.last_graph_update = current_time;
        }

        // Always-on job recording: one row per interval, written straight to the file.
        self.job_record_tick(current_time);

        #[cfg(not(target_arch = "wasm32"))]
        self.poll_agent(ui.ctx());

        #[cfg(not(target_arch = "wasm32"))]
        if ui.ctx().input(|i| i.viewport().close_requested()) {
            self.app_close_requested(ui.ctx());
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.app_close_tick(ui.ctx(), current_time);

        // Dibary layout (everything except a power supply).
        if !self.scpi_is_psu {
            self.dib_push_trace(current_time);
            self.dib_auto_mark_tick(current_time);
            self.show_dibary(ui, &mut connect_now);
            #[cfg(not(target_arch = "wasm32"))]
            {
                self.show_profile_save_as(ui.ctx());
                self.show_profile_manage(ui.ctx());
            }
            return;
        }

        egui::Panel::top("top_panel").show(ui, |ui| {
            egui::MenuBar::new().ui(ui, |ui| {
                ui.menu_button(crate::brand::tr("Menu", "Menú"), |ui| {
                    if ui.button(crate::brand::tr("Settings", "Ajustes")).clicked() {
                        self.settings_open = true;
                    }
                    if ui
                        .button(crate::brand::tr("SCPI macros", "Macros SCPI"))
                        .clicked()
                    {
                        self.macros_open = true;
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    if ui.button(crate::brand::tr("Agent", "Agente")).clicked() {
                        self.agent_open = true;
                    }
                    if !is_web && ui.button(crate::brand::tr("Quit", "Salir")).clicked() {
                        // the close path disconnects and waits for the release commands
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
                ui.add_space(16.0);
                egui::widgets::global_theme_preference_buttons(ui);
                #[cfg(not(target_arch = "wasm32"))]
                self.show_agent_banner(ui);
            });
        });

        egui::Panel::top("job_header").show(ui, |ui| {
            self.show_job_header(ui);
        });

        // Power-supply view: show messages (e.g. a failed recording save) here too.
        let now = ui.ctx().input(|i| i.time);
        if let Some(msg) = self.dib.toast_pending.take() {
            self.dib.toast = Some((msg, now + 8.0));
        }
        egui::Panel::bottom("bottom_panel").show(ui, |ui| {
            ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                if let Some((msg, until)) = &self.dib.toast {
                    if now < *until {
                        ui.label(egui::RichText::new(msg.clone()).color(egui::Color32::WHITE));
                        ui.ctx()
                            .request_repaint_after(std::time::Duration::from_millis(300));
                    } else {
                        self.dib.toast = None;
                    }
                }
                powered_by(ui);
                ui.hyperlink_to(
                    crate::trf!("Version: v{}", "Versión: v{}", super::VERSION),
                    format!(
                        "https://github.com/markusdd/rusty_meter/releases/tag/v{}",
                        super::VERSION
                    ),
                );
                egui::warn_if_debug_build(ui);
            });
        });

        egui::CentralPanel::default().show(ui, |ui| {
            if is_web {
                ui.heading(crate::brand::APP_NAME);
            }

            self.show_connection_block(ui, &mut connect_now, false);

            ui.separator();

            #[cfg(not(target_arch = "wasm32"))]
            if self.value_debug
                && self.connection_type == super::ConnectionType::Victor86bcdSerial
                && self.connection_state == super::ConnectionState::Connected
            {
                let capture_frame = egui::Frame {
                    inner_margin: 12.0.into(),
                    outer_margin: egui::Margin::symmetric(24, 8),
                    corner_radius: 5.0.into(),
                    shadow: epaint::Shadow::NONE,
                    fill: self.box_background_color,
                    stroke: egui::Stroke::new(1.0, egui::Color32::DARK_GRAY),
                };
                capture_frame.show(ui, |ui| {
                    self.show_victor_86bcd_capture_panel(ui);
                });
            }

            if self.scpi_is_psu {
                self.show_psu_panel(ui);
            } else {
                ui.horizontal(|ui| {
                    // Determine if the background and shadow should be dark red based on mode and threshold
                    let is_below_threshold = match self.metermode {
                        MeterMode::Cont => {
                            self.curr_meas.is_finite()
                                && self.curr_meas <= self.cont_threshold as f64
                        }
                        MeterMode::Diod => {
                            self.curr_meas.is_finite()
                                && self.curr_meas <= self.diod_threshold as f64
                        }
                        _ => false,
                    };
                    let background_color = if is_below_threshold {
                        egui::Color32::from_rgb(139, 0, 0) // Dark red for threshold condition
                    } else {
                        self.box_background_color // Use custom background color
                    };
                    let shadow_color = if is_below_threshold {
                        // don't do this for now egui::Color32::from_rgba_unmultiplied(139, 0, 0, 180) // Dark red shadow with alpha
                        egui::Color32::from_black_alpha(180) // Default black shadow
                    } else {
                        egui::Color32::from_black_alpha(180) // Default black shadow
                    };

                    let meter_frame = egui::Frame {
                        inner_margin: 12.0.into(),
                        outer_margin: 24.0.into(),
                        corner_radius: 5.0.into(),
                        shadow: epaint::Shadow {
                            offset: [8, 12],
                            blur: 16,
                            spread: 0,
                            color: shadow_color,
                        },
                        fill: background_color,
                        stroke: egui::Stroke::new(1.0, egui::Color32::GRAY),
                    };
                    meter_frame.show(ui, |ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                        ui.allocate_ui_with_layout(
                            Vec2 { x: 400.0, y: 300.0 },
                            egui::Layout::top_down(egui::Align::RIGHT).with_cross_justify(false),
                            |ui| {
                                let (formatted_value, display_unit) = self.lcd_text();
                                ui.label(
                                    egui::RichText::new(formatted_value)
                                        .color(self.measurement_font_color)
                                        .font(FontId {
                                            size: 60.0,
                                            family: FontFamily::Name("B612Mono-Bold".into()),
                                        }),
                                );
                                ui.label(
                                    egui::RichText::new(format!("{:>10}", display_unit))
                                        .color(self.measurement_font_color)
                                        .font(FontId {
                                            size: 20.0,
                                            family: FontFamily::Name("B612Mono-Bold".into()),
                                        }),
                                );
                            },
                        );
                    });

                    let control_frame = egui::Frame {
                        inner_margin: 12.0.into(),
                        outer_margin: 24.0.into(),
                        corner_radius: 5.0.into(),
                        shadow: epaint::Shadow {
                            offset: [8, 12],
                            blur: 16,
                            spread: 0,
                            color: egui::Color32::from_black_alpha(180),
                        },
                        fill: self.box_background_color,
                        stroke: egui::Stroke::new(1.0, egui::Color32::GRAY),
                    };
                    control_frame.show(ui, |ui| {
                        ui.vertical(|ui| {
                            if self.is_read_only() {
                                ui.label(
                                    egui::RichText::new(crate::brand::tr(
                                        "Read only — change mode on the meter",
                                        "Solo lectura — cambia el modo en el medidor",
                                    ))
                                    .italics(),
                                );
                            }
                            let read_only = self.is_read_only();
                            ui.add_enabled_ui(!read_only, |ui| {
                                const ROWS: [&[MeterMode]; 3] = [
                                    &[
                                        MeterMode::Vdc,
                                        MeterMode::Vac,
                                        MeterMode::Adc,
                                        MeterMode::Aac,
                                    ],
                                    &[
                                        MeterMode::Res,
                                        MeterMode::Cap,
                                        MeterMode::Freq,
                                        MeterMode::Per,
                                        MeterMode::Duty,
                                    ],
                                    &[
                                        MeterMode::Fres,
                                        MeterMode::Diod,
                                        MeterMode::Cont,
                                        MeterMode::Temp,
                                    ],
                                ];
                                for row in ROWS {
                                    ui.horizontal(|ui| {
                                        for &mode in row {
                                            if !self.mode_visible_in_ui(mode) {
                                                continue;
                                            }
                                            let btn = egui::Button::new(mode.button_label())
                                                .selected(self.metermode == mode)
                                                .min_size(MODE_BUTTON_SIZE);
                                            if ui.add(btn).clicked() {
                                                self.set_mode(mode);
                                            }
                                        }
                                    });
                                }
                            }); // add_enabled_ui
                            if self.scpi_macros_on_main() {
                                self.show_macro_buttons(ui, true);
                            }
                        });
                    });

                    let options_frame = egui::Frame {
                        inner_margin: 12.0.into(),
                        outer_margin: 24.0.into(),
                        corner_radius: 5.0.into(),
                        shadow: epaint::Shadow {
                            offset: [8, 12],
                            blur: 16,
                            spread: 0,
                            color: egui::Color32::from_black_alpha(180),
                        },
                        fill: self.box_background_color,
                        stroke: egui::Stroke::new(1.0, egui::Color32::GRAY),
                    };
                    options_frame.show(ui, |ui| {
                        ui.vertical(|ui| {
                            self.show_meter_options(ui);
                        });
                    });
                });
            }

            ui.separator();

            // Dock area for graph and histogram
            {
                // Scope to limit the mutable borrow of plot_dock_state
                let dock_state = &mut self.plot_dock_state;
                let mut viewer = PlotTabViewer {
                    values: &mut self.values,
                    psu_curr: if self.scpi_is_psu {
                        Some(&mut self.psu_curr_trace)
                    } else {
                        None
                    },
                    psu_power: if self.scpi_is_psu {
                        Some(&mut self.psu_power_trace)
                    } else {
                        None
                    },
                    psu_style: self.scpi_is_psu.then_some(super::graph::PsuGraphStyle {
                        set_v: f64::from(self.psu_plot_v),
                        set_i: f64::from(self.psu_plot_i),
                        set_p: f64::from(self.psu_plot_v) * f64::from(self.psu_plot_i),
                        color_v: self.graph_line_color,
                        color_i: self.graph_line_color_secondary,
                        color_p: self.graph_line_color_tertiary,
                    }),
                    hist_values: &mut self.hist_values,
                    reverse_graph: &mut self.reverse_graph,
                    graph_line_color: self.graph_line_color,
                    hist_bar_color: self.hist_bar_color,
                    mem_depth: &mut self.mem_depth,
                    curr_meas: self.curr_meas,
                    metermode: self.metermode,
                    graph_config: &mut self.graph_config,
                    hist_collect_active: &mut self.hist_collect_active,
                    hist_collect_interval_ms: &mut self.hist_collect_interval_ms,
                    hist_mem_depth: &mut self.hist_mem_depth,
                    mem_depth_max: self.mem_depth_max,
                    graph_update_interval_ms: &mut self.graph_update_interval_ms,
                    graph_update_interval_max: self.graph_update_interval_max,
                    hist_mem_depth_max: self.hist_mem_depth_max,
                    curr_unit: &self.curr_unit,
                };
                DockArea::new(dock_state)
                    .style(Style::from_egui(ui.style()))
                    .show_close_buttons(false)
                    .show_inside(ui, &mut viewer);
            }

            // Show settings and recording windows
            self.show_settings(ui.ctx());
            #[cfg(not(target_arch = "wasm32"))]
            self.show_profile_save_as(ui.ctx());
            #[cfg(not(target_arch = "wasm32"))]
            self.show_profile_manage(ui.ctx());
            #[cfg(not(target_arch = "wasm32"))]
            self.show_agent_window(ui.ctx());
            self.show_macros(ui.ctx());
            self.show_recording_window(ui);

            // ensure repaint based on update intervals
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(
                    std::cmp::min(self.graph_update_interval_ms, self.poll_interval_ms).max(30),
                ));
        });
    }
}

impl eframe::App for super::MyApp {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.save(storage);
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        #[cfg(not(target_arch = "wasm32"))]
        self.logic_hidden(ctx);
        #[cfg(target_arch = "wasm32")]
        let _ = ctx;
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.update(ui, frame);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        #[cfg(not(target_arch = "wasm32"))]
        self.relaunch_profile_on_exit();
    }
}
