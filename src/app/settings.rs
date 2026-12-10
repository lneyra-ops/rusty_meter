use egui::{Context, TextEdit, Window, color_picker::color_picker_color32};

impl super::MyApp {
    pub fn show_settings(&mut self, ctx: &Context) {
        if self.settings_open {
            // Size to the content, but stay inside the main window and scroll.
            // `auto_sized` turns scrolling off, so the scroll flag comes after it.
            let max_h = (ctx.content_rect().height() - 8.0).max(160.0);
            Window::new(crate::brand::tr("Settings", "Ajustes"))
                .auto_sized()
                .max_height(max_h)
                .vscroll(true)
                .interactable(true)
                .show(ctx, |ui| {
                    ui.vertical(|ui| {
                        ui.heading(crate::brand::tr("Settings", "Ajustes"));
                        ui.checkbox(&mut self.auto_connect, crate::brand::tr("Connect automatically", "Conectar automáticamente"));
                        ui.checkbox(&mut self.lock_remote, crate::brand::tr("Lock meter in remote mode", "Bloquear el medidor en modo remoto"));
                        ui.checkbox(
                            &mut self.rst_on_disconnect,
                            crate::brand::tr("Send RST via SCPI on disconnect", "Enviar RST por SCPI al desconectar"),
                        );
                        ui.checkbox(
                            &mut self.parity,
                            "Use parity bit (ignored right now, always None)",
                        );
                        let mut value_debug = *self.value_debug_shared.lock().unwrap();
                        if ui
                            .checkbox(&mut value_debug, "Value debug (print to CLI)")
                            .changed()
                        {
                            self.value_debug = value_debug;
                            *self.value_debug_shared.lock().unwrap() = value_debug;
                        }

                        ui.label(crate::brand::tr("Baud rate:", "Velocidad (baudios):"));
                        ui.add(
                            TextEdit::singleline(&mut self.baud_rate.to_string())
                                .desired_width(800.0),
                        );
                        ui.label("Data Bits (ignored right now, always 8):");
                        ui.add(
                            TextEdit::singleline(&mut self.bits.to_string()).desired_width(800.0),
                        );
                        ui.label("Stop bits (ignored right now, always 1):");
                        ui.add(
                            TextEdit::singleline(&mut self.stop_bits.to_string())
                                .desired_width(800.0),
                        );
                        // Numbers apply on Enter / when leaving the box (not on every
                        // keystroke), and stay inside safe limits.
                        ui.label(crate::brand::tr("Serial poll interval (ms):", "Intervalo de lectura (ms):"));
                        if ui
                            .add(
                                egui::DragValue::new(&mut self.poll_interval_ms)
                                    .range(10..=10_000)
                                    .update_while_editing(false),
                            )
                            .changed()
                        {
                            *self.poll_interval_shared.lock().unwrap() = self.poll_interval_ms;
                        }
                        ui.label(crate::brand::tr("Maximum graph memory depth:", "Memoria máxima de la gráfica:"));
                        if ui
                            .add(
                                egui::DragValue::new(&mut self.mem_depth_max)
                                    .range(10..=5_000_000)
                                    .update_while_editing(false),
                            )
                            .changed()
                            && self.mem_depth > self.mem_depth_max
                        {
                            self.mem_depth = self.mem_depth_max;
                            while self.values.len() > self.mem_depth {
                                self.values.pop_front();
                            }
                        }
                        ui.label(crate::brand::tr("Maximum histogram memory depth:", "Memoria máxima del histograma:"));
                        if ui
                            .add(
                                egui::DragValue::new(&mut self.hist_mem_depth_max)
                                    .range(100..=5_000_000)
                                    .update_while_editing(false),
                            )
                            .changed()
                            && self.hist_mem_depth > self.hist_mem_depth_max
                        {
                            self.hist_mem_depth = self.hist_mem_depth_max;
                            while self.hist_values.len() > self.hist_mem_depth {
                                self.hist_values.pop_front();
                            }
                        }
                        ui.label(crate::brand::tr("Maximum histogram bins:", "Barras máximas del histograma:"));
                        if ui
                            .add(
                                egui::DragValue::new(&mut self.graph_config.max_bins)
                                    .range(10..=10_000)
                                    .update_while_editing(false),
                            )
                            .changed()
                            && self.graph_config.num_bins > self.graph_config.max_bins
                        {
                            self.graph_config.num_bins = self.graph_config.max_bins;
                        }
                        ui.label(crate::brand::tr("Maximum graph update interval (ms):", "Intervalo máximo de la gráfica (ms):"));
                        if ui
                            .add(
                                egui::DragValue::new(&mut self.graph_update_interval_max)
                                    .range(10..=60_000)
                                    .update_while_editing(false),
                            )
                            .changed()
                            && self.graph_update_interval_ms > self.graph_update_interval_max
                        {
                            self.graph_update_interval_ms = self.graph_update_interval_max;
                        }
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(crate::brand::tr("Graph line color (primary):", "Color de línea (principal):"));
                                color_picker_color32(
                                    ui,
                                    &mut self.graph_line_color,
                                    egui::color_picker::Alpha::Opaque,
                                );
                            });
                            ui.vertical(|ui| {
                                ui.label(crate::brand::tr("Graph line color (secondary):", "Color de línea (secundario):"));
                                color_picker_color32(
                                    ui,
                                    &mut self.graph_line_color_secondary,
                                    egui::color_picker::Alpha::Opaque,
                                );
                            });
                            ui.vertical(|ui| {
                                ui.label(crate::brand::tr("Graph line color (tertiary):", "Color de línea (terciario):"));
                                color_picker_color32(
                                    ui,
                                    &mut self.graph_line_color_tertiary,
                                    egui::color_picker::Alpha::Opaque,
                                );
                            });
                        });
                        ui.label("In PSU mode: primary = voltage, secondary = current, tertiary = power.");
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(crate::brand::tr("Histogram bar color:", "Color de barras del histograma:"));
                                color_picker_color32(
                                    ui,
                                    &mut self.hist_bar_color,
                                    egui::color_picker::Alpha::Opaque,
                                );
                            });
                            ui.vertical(|ui| {
                                ui.label(crate::brand::tr("Measurement font color:", "Color de la lectura:"));
                                color_picker_color32(
                                    ui,
                                    &mut self.measurement_font_color,
                                    egui::color_picker::Alpha::Opaque,
                                );
                            });
                            ui.vertical(|ui| {
                                ui.label(crate::brand::tr("Box background color:", "Color de fondo del cuadro:"));
                                color_picker_color32(
                                    ui,
                                    &mut self.box_background_color,
                                    egui::color_picker::Alpha::Opaque,
                                );
                            });
                        });
                        if ui.button(crate::brand::tr("Close", "Cerrar")).clicked() {
                            self.settings_open = false;
                        }
                    });
                });
        }
    }
}
