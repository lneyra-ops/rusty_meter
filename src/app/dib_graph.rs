//! POWER-Z style graph: fixed scale per mode, thin line, zoom 5 s – 10 min,
//! go back in time (Shift+scroll or drag the time labels), drag to measure,
//! reference line, hover readout, min/avg/max of what is visible, save as PNG.

use std::collections::{HashMap, VecDeque};

use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, Vec2};

pub const SPANS: [f64; 8] = [5.0, 10.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1800.0];
const LINE_W: [f32; 3] = [1.0, 1.6, 2.6];
const CYAN: Color32 = crate::brand::READOUT;

/// A fixed scale: (low, high) in base units (V, Ω, °C).
pub type Scale = (f64, f64);

/// Fixed scales for a mode. The last choice is always "Auto (fit)".
pub fn scales(mode: &str) -> &'static [Scale] {
    match mode {
        "VDC" => &[
            (-0.1, 0.1),
            (-1.0, 1.0),
            (0.0, 5.0),
            (0.0, 12.0),
            (0.0, 20.0),
            (-50.0, 50.0),
        ],
        "Ohm" => &[
            (0.0, 10.0),
            (0.0, 100.0),
            (0.0, 1000.0),
            (0.0, 10_000.0),
            (0.0, 100_000.0),
        ],
        "Cont" => &[(0.0, 10.0), (0.0, 50.0), (0.0, 100.0)],
        "Diode" => &[(0.0, 0.6), (0.0, 1.0), (0.0, 2.0), (0.0, 3.0)],
        "Temp" => &[(20.0, 50.0), (0.0, 250.0), (0.0, 500.0)],
        _ => &[],
    }
}

pub fn default_scale(mode: &str) -> usize {
    match mode {
        "VDC" => 2,
        "Ohm" => 1,
        "Cont" => 1,
        "Diode" => 1,
        "Temp" => 2,
        _ => 0,
    }
}

/// Axis unit and multiplier for a mode at a given span of values.
pub fn axis_unit(mode: &str, lo: f64, hi: f64) -> (&'static str, f64) {
    let m = lo.abs().max(hi.abs());
    match mode {
        "Diode" => ("V", 1.0), // like the meter screen
        "VDC" if m < 1.0 => ("mV", 1000.0),
        "VDC" => ("V", 1.0),
        "Ohm" | "Cont" if m >= 1000.0 => ("kΩ", 0.001),
        "Ohm" | "Cont" => ("Ω", 1.0),
        "Temp" => ("°C", 1.0),
        _ => ("", 1.0),
    }
}

pub fn scale_label(mode: &str, s: Scale) -> String {
    let (u, k) = axis_unit(mode, s.0, s.1);
    let f = |v: f64| {
        let x = v * k;
        if (x - x.round()).abs() < 1e-9 {
            format!("{}", x.round() as i64)
        } else {
            format!("{x}")
        }
    };
    if (s.0 + s.1).abs() < 1e-12 && s.0 != 0.0 {
        format!("±{} {u}", f(s.1))
    } else {
        format!("{} – {} {u}", f(s.0), f(s.1))
    }
}

pub fn span_label(s: f64) -> String {
    if s < 60.0 {
        format!("{} s", s as i64)
    } else {
        format!("{} min", (s / 60.0) as i64)
    }
}

/// Nice tick values between lo and hi.
pub fn ticks(lo: f64, hi: f64, n: usize) -> Vec<f64> {
    if hi.partial_cmp(&lo) != Some(std::cmp::Ordering::Greater) {
        return vec![lo];
    }
    let raw = (hi - lo) / n as f64;
    let p = 10f64.powf(raw.log10().floor());
    let f = raw / p;
    let st = (if f < 1.5 {
        1.0
    } else if f < 3.0 {
        2.0
    } else if f < 7.0 {
        5.0
    } else {
        10.0
    }) * p;
    let mut out = Vec::new();
    let mut v = (lo / st).ceil() * st;
    while v <= hi + st * 1e-6 {
        out.push((v / st).round() * st);
        v += st;
    }
    out
}

/// Min / max per pixel column so short spikes stay visible when zoomed out.
pub fn decimate(points: &[(f64, f64)], t0: f64, t1: f64, cols: usize) -> Vec<(f64, f64, f64)> {
    let cols = cols.max(1);
    let mut out: Vec<(f64, f64, f64)> = Vec::new();
    let w = (t1 - t0) / cols as f64;
    let mut cur: Option<(usize, f64, f64, f64)> = None;
    for &(t, v) in points {
        if t < t0 - w || t > t1 + w || !v.is_finite() {
            continue;
        }
        let c = (((t - t0) / w).floor().max(-1.0)) as i64;
        let c = c.max(0) as usize;
        match &mut cur {
            Some((cc, lo, hi, last)) if *cc == c => {
                *lo = lo.min(v);
                *hi = hi.max(v);
                *last = v;
            }
            _ => {
                if let Some((cc, lo, hi, _)) = cur {
                    out.push((t0 + (cc as f64 + 0.5) * w, lo, hi));
                }
                cur = Some((c, v, v, v));
            }
        }
    }
    if let Some((cc, lo, hi, _)) = cur {
        out.push((t0 + (cc as f64 + 0.5) * w, lo, hi));
    }
    out
}

#[derive(Clone, Debug)]
pub struct GraphState {
    pub span_idx: usize,
    pub live: bool,
    pub view_end: f64,
    /// Chosen scale per mode; scales(mode).len() = Auto.
    pub scale: HashMap<String, usize>,
    pub line_w: usize,
    pub reference: Option<f64>,
    pub measure: Option<(f64, f64)>,
    drag_from: Option<f64>,
    pan_from: Option<(f32, f64)>,
    pub want_png: Option<Rect>,
    /// Mouse-wheel travel not yet turned into a zoom step (one notch = one step).
    wheel: f32,
    /// A longer jump between points is a gap (no line drawn across it).
    pub gap_secs: f64,
}

impl Default for GraphState {
    fn default() -> Self {
        Self {
            span_idx: 3,
            live: true,
            view_end: 0.0,
            scale: HashMap::new(),
            line_w: 0,
            reference: None,
            measure: None,
            drag_from: None,
            pan_from: None,
            wheel: 0.0,
            want_png: None,
            gap_secs: 1.0,
        }
    }
}

impl GraphState {
    pub fn span(&self) -> f64 {
        SPANS[self.span_idx.min(SPANS.len() - 1)]
    }
    pub fn scale_idx(&self, mode: &str) -> usize {
        *self.scale.get(mode).unwrap_or(&default_scale(mode))
    }

    /// Toolbar: span, +/-, Live, scale, line width, Ref, PNG.
    pub fn toolbar(&mut self, ui: &mut egui::Ui, mode: &str, current: f64, now: f64) {
        let narrow = ui.available_width() < 560.0;
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(span_label(self.span())).monospace());
            if ui
                .button("+")
                .on_hover_text(crate::brand::tr("Zoom in", "Acercar"))
                .clicked()
                && self.span_idx > 0
            {
                self.span_idx -= 1;
            }
            if ui
                .button("-")
                .on_hover_text(crate::brand::tr("Zoom out", "Alejar"))
                .clicked()
                && self.span_idx + 1 < SPANS.len()
            {
                self.span_idx += 1;
            }
            let live = ui
                .add(egui::Button::new(crate::brand::tr("Live", "En vivo")).selected(self.live))
                .on_hover_text(crate::brand::tr(
                    "Follow the newest reading",
                    "Seguir la lectura más reciente",
                ));
            if live.clicked() {
                self.live = true;
                self.measure = None;
            }
            if narrow {
                return;
            }
            self.toolbar_right(ui, mode, current);
        });
        if narrow {
            ui.horizontal(|ui| self.toolbar_right(ui, mode, current));
        }
        let _ = now;
    }

    fn toolbar_right(&mut self, ui: &mut egui::Ui, mode: &str, current: f64) {
        {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button("PNG")
                    .on_hover_text(crate::brand::tr(
                        "Save the graph as an image",
                        "Guardar la gráfica como imagen",
                    ))
                    .clicked()
                {
                    self.want_png = Some(Rect::NOTHING);
                }
                let r = ui
                    .add(egui::Button::new("Ref").selected(self.reference.is_some()))
                    .on_hover_text(crate::brand::tr(
                        "Reference line at the current value (click again to remove)",
                        "Línea de referencia en el valor actual (clic otra vez para quitarla)",
                    ));
                if r.clicked() {
                    self.reference = if self.reference.is_some()
                        || !current.is_finite()
                        || current.abs() >= crate::helpers::METER_OVERLOAD_VALUE
                    {
                        None
                    } else {
                        Some(current)
                    };
                }
                if ui
                    .button(
                        [
                            crate::brand::tr("Thin", "Fina"),
                            crate::brand::tr("Mid", "Media"),
                            crate::brand::tr("Thick", "Gruesa"),
                        ][self.line_w % 3],
                    )
                    .on_hover_text(crate::brand::tr("Line thickness", "Grosor de línea"))
                    .clicked()
                {
                    self.line_w = (self.line_w + 1) % LINE_W.len();
                }
                let sc = scales(mode);
                if !sc.is_empty() {
                    let mut idx = self.scale_idx(mode);
                    let label = |i: usize| {
                        if i < sc.len() {
                            scale_label(mode, sc[i])
                        } else {
                            crate::brand::tr("Auto (fit)", "Auto (ajustar)").to_owned()
                        }
                    };
                    egui::ComboBox::from_id_salt("dib_scale")
                        .selected_text(label(idx))
                        .width(120.0)
                        .show_ui(ui, |ui| {
                            for i in 0..=sc.len() {
                                ui.selectable_value(&mut idx, i, label(i));
                            }
                        });
                    self.scale.insert(mode.to_owned(), idx);
                }
            });
        }
    }

    /// Draw the graph. Returns (min, avg, max) of the visible readings.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        trace: &VecDeque<(f64, f64)>,
        mode: &str,
        now: f64,
        target: Option<f64>,
    ) -> Option<(f64, f64, f64)> {
        let size = ui.available_size_before_wrap();
        let (rect, resp) = ui.allocate_exact_size(
            Vec2::new(size.x, size.y.max(120.0)),
            Sense::click_and_drag(),
        );
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 4.0, Color32::from_rgb(0x0d, 0x0d, 0x0d));
        let plot = Rect::from_min_max(
            rect.min + Vec2::new(66.0, 10.0),
            rect.max - Vec2::new(12.0, 26.0),
        );
        let axis_strip = Rect::from_min_max(
            Pos2::new(plot.left(), plot.bottom()),
            Pos2::new(plot.right(), rect.bottom()),
        );

        let span = self.span();
        if self.live {
            self.view_end = now;
        }
        let t1 = self.view_end;
        let t0 = t1 - span;
        let first = trace.partition_point(|p| p.0 < t0);
        let visible: Vec<(f64, f64)> = trace
            .range(first..)
            .copied()
            .take_while(|&(t, _)| t <= t1)
            .filter(|&(_, v)| v.is_finite() && v.abs() < 1e9)
            .collect();
        let stats = if visible.is_empty() {
            None
        } else {
            let lo = visible.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
            let hi = visible
                .iter()
                .map(|p| p.1)
                .fold(f64::NEG_INFINITY, f64::max);
            let avg = visible.iter().map(|p| p.1).sum::<f64>() / visible.len() as f64;
            Some((lo, avg, hi))
        };

        // y range
        let sc = scales(mode);
        let idx = self.scale_idx(mode);
        let (mut lo, mut hi) = if idx < sc.len() {
            sc[idx]
        } else if let Some((a, _, b)) = stats {
            let pad = ((b - a) * 0.15).max(a.abs().max(b.abs()) * 0.02).max(1e-6);
            (a - pad, b + pad)
        } else {
            (0.0, 1.0)
        };
        if idx >= sc.len() {
            if let Some(r) = self.reference.or(target) {
                lo = lo.min(r);
                hi = hi.max(r);
            }
        }
        if hi <= lo {
            hi = lo + 1.0;
        }
        let (unit, k) = axis_unit(mode, lo, hi);
        let x_of = |t: f64| plot.left() + ((t - t0) / span) as f32 * plot.width();
        let y_of = |v: f64| plot.bottom() - ((v - lo) / (hi - lo)) as f32 * plot.height();
        let t_of = |x: f32| t0 + ((x - plot.left()) / plot.width()) as f64 * span;

        // grid + labels
        let grid = Stroke::new(1.0, Color32::from_gray(38));
        let txt = Color32::from_gray(140);
        let font = FontId::monospace(13.0);
        for v in ticks(lo, hi, 5) {
            let y = y_of(v);
            painter.line_segment(
                [Pos2::new(plot.left(), y), Pos2::new(plot.right(), y)],
                grid,
            );
            let s = fmt_axis(v * k);
            painter.text(
                Pos2::new(plot.left() - 6.0, y),
                Align2::RIGHT_CENTER,
                s,
                font.clone(),
                txt,
            );
        }
        painter.text(
            Pos2::new(rect.left() + 4.0, rect.top() + 4.0),
            Align2::LEFT_TOP,
            unit,
            font.clone(),
            txt,
        );
        let step = nice_time_step(span);
        let mut tt = (t1 / step).floor() * step;
        while tt >= t0 {
            let x = x_of(tt);
            painter.line_segment(
                [Pos2::new(x, plot.top()), Pos2::new(x, plot.bottom())],
                grid,
            );
            let ago = t1 - tt;
            let lbl = if ago < 0.5 && self.live {
                "now".to_owned()
            } else {
                format!("-{}", fmt_ago(ago))
            };
            painter.text(
                Pos2::new(x, plot.bottom() + 4.0),
                Align2::CENTER_TOP,
                lbl,
                font.clone(),
                txt,
            );
            tt -= step;
        }
        painter.rect_stroke(
            plot,
            0.0,
            Stroke::new(1.0, Color32::from_gray(50)),
            egui::StrokeKind::Inside,
        );

        // target / reference lines
        for (val, col) in [
            (target, Color32::from_rgb(0xff, 0xb3, 0x6b)),
            (self.reference, Color32::from_rgb(0xff, 0xd1, 0x66)),
        ] {
            if let Some(r) = val {
                if r >= lo && r <= hi {
                    let y = y_of(r);
                    painter.extend(Shape::dashed_line(
                        &[Pos2::new(plot.left(), y), Pos2::new(plot.right(), y)],
                        Stroke::new(1.0, col),
                        6.0,
                        4.0,
                    ));
                }
            }
        }

        // the line (min/max per pixel keeps spikes)
        let cols = plot.width().max(1.0) as usize;
        let w = LINE_W[self.line_w % LINE_W.len()];
        let clip = |v: f64| v.clamp(lo, hi);
        // a gap (probes lifted = OL, no reading) is left open, not bridged
        // with a straight line that shows values that were never measured
        let mut start = 0;
        for i in 1..=visible.len() {
            let gap = i == visible.len() || visible[i].0 - visible[i - 1].0 > self.gap_secs;
            if !gap {
                continue;
            }
            let seg = &visible[start..i];
            start = i;
            let dec = decimate(seg, t0, t1, cols);
            let mut pts: Vec<Pos2> = Vec::with_capacity(dec.len() * 2);
            for &(t, a, b) in &dec {
                let x = x_of(t);
                pts.push(Pos2::new(x, y_of(clip(a))));
                if (b - a).abs() > 0.0 {
                    pts.push(Pos2::new(x, y_of(clip(b))));
                }
            }
            if pts.len() >= 2 {
                painter.add(Shape::line(pts, Stroke::new(w, CYAN)));
            } else if let Some(p) = pts.first() {
                painter.circle_filled(*p, w.max(1.5), CYAN);
            }
        }
        if let Some(&(t, v)) = visible.last() {
            painter.circle_filled(Pos2::new(x_of(t), y_of(clip(v))), 2.5, CYAN);
        }

        // interaction: zoom, pan, measure, hover
        let (scroll, shift, mods_ptr) = ui.input(|i| {
            (
                i.smooth_scroll_delta,
                i.modifiers.shift,
                i.pointer.hover_pos(),
            )
        });
        if resp.hovered() {
            let dy = if scroll.y.abs() > scroll.x.abs() {
                scroll.y
            } else {
                0.0
            };
            if shift || scroll.x.abs() > scroll.y.abs() {
                let d = if shift { scroll.y + scroll.x } else { scroll.x };
                if d.abs() > 0.5 {
                    self.live = false;
                    self.view_end =
                        (self.view_end - d as f64 / plot.width() as f64 * span).min(now);
                }
            } else if dy.abs() > 0.0 {
                // egui spreads one wheel notch over several frames: add it up
                // and zoom one step per notch
                self.wheel += dy;
                if self.wheel >= 40.0 {
                    self.wheel = 0.0;
                    self.span_idx = self.span_idx.saturating_sub(1);
                } else if self.wheel <= -40.0 {
                    self.wheel = 0.0;
                    if self.span_idx + 1 < SPANS.len() {
                        self.span_idx += 1;
                    }
                }
            }
        }
        if resp.drag_started() {
            if let Some(p) = resp.interact_pointer_pos() {
                if axis_strip.contains(p) {
                    self.pan_from = Some((p.x, self.view_end));
                } else {
                    self.drag_from = Some(t_of(p.x));
                    self.measure = None;
                }
            }
        }
        if resp.dragged() {
            if let Some(p) = resp.interact_pointer_pos() {
                if let Some((x0, end0)) = self.pan_from {
                    self.live = false;
                    self.view_end =
                        (end0 - (p.x - x0) as f64 / plot.width() as f64 * span).min(now);
                } else if let Some(a) = self.drag_from {
                    self.measure = Some((a, t_of(p.x.clamp(plot.left(), plot.right()))));
                }
            }
        }
        if resp.drag_stopped() {
            self.pan_from = None;
            self.drag_from = None;
            if let Some((a, b)) = self.measure {
                if (b - a).abs() < span * 0.005 {
                    self.measure = None;
                }
            }
        }
        if resp.double_clicked() {
            self.live = true;
            self.measure = None;
        }
        if self.view_end >= now - 0.01 && !self.live && self.pan_from.is_none() {
            self.live = true;
        }
        if !self.live {
            painter.text(
                Pos2::new(plot.left() + 8.0, plot.top() + 6.0),
                Align2::LEFT_TOP,
                crate::brand::tr(
                    "PAUSED VIEW · double-click or Live to follow",
                    "VISTA EN PAUSA · doble clic o En vivo para seguir",
                ),
                FontId::proportional(14.0),
                Color32::from_rgb(0xff, 0xa9, 0x4d),
            );
        }

        // measurement overlay
        if let Some((a, b)) = self.measure {
            let (a, b) = (a.min(b), a.max(b));
            let r = Rect::from_min_max(
                Pos2::new(x_of(a), plot.top()),
                Pos2::new(x_of(b), plot.bottom()),
            );
            painter.rect_filled(r, 0.0, Color32::from_rgba_unmultiplied(80, 160, 255, 28));
            // (OL readings are not values; the trace is in time order)
            let from = trace.partition_point(|p| p.0 < a);
            let pts: Vec<f64> = trace
                .range(from..)
                .take_while(|p| p.0 <= b)
                .filter(|p| p.1.is_finite() && p.1.abs() < 1e9)
                .map(|p| p.1)
                .collect();
            if let (Some(first), Some(last)) = (pts.first(), pts.last()) {
                let mn = pts.iter().cloned().fold(f64::INFINITY, f64::min);
                let mx = pts.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
                let s = crate::trf!(
                    "Δ {}  ·  {}  ·  low {}  ·  high {}",
                    "Δ {}  ·  {}  ·  mín {}  ·  máx {}",
                    fmt_val((last - first) * k, unit, mode),
                    fmt_ago(b - a),
                    fmt_val(mn * k, unit, mode),
                    fmt_val(mx * k, unit, mode)
                );
                let pos = Pos2::new(
                    r.center()
                        .x
                        .clamp(plot.left() + 150.0, plot.right() - 150.0),
                    plot.top() + 22.0,
                );
                let gal = painter.layout_no_wrap(s, FontId::proportional(14.0), Color32::WHITE);
                let bg = Rect::from_center_size(pos, gal.size() + Vec2::new(12.0, 6.0));
                painter.rect_filled(bg, 4.0, Color32::from_black_alpha(220));
                painter.galley(bg.min + Vec2::new(6.0, 3.0), gal, Color32::WHITE);
            }
        }

        // hover readout
        if let Some(p) = mods_ptr {
            if plot.contains(p) && self.drag_from.is_none() && self.pan_from.is_none() {
                let t = t_of(p.x);
                if let Some(&(tt, v)) = visible
                    .iter()
                    .min_by(|a, b| (a.0 - t).abs().total_cmp(&(b.0 - t).abs()))
                {
                    let x = x_of(tt);
                    painter.line_segment(
                        [Pos2::new(x, plot.top()), Pos2::new(x, plot.bottom())],
                        Stroke::new(1.0, Color32::from_gray(90)),
                    );
                    painter.circle_stroke(
                        Pos2::new(x, y_of(clip(v))),
                        4.0,
                        Stroke::new(1.5, Color32::WHITE),
                    );
                    let s = format!("{} · -{}", fmt_val(v * k, unit, mode), fmt_ago(now - tt));
                    let gal = painter.layout_no_wrap(s, FontId::monospace(14.0), Color32::WHITE);
                    let mut at = Pos2::new(x + 8.0, plot.top() + 40.0);
                    if at.x + gal.size().x > plot.right() {
                        at.x = x - 8.0 - gal.size().x;
                    }
                    let bg = Rect::from_min_size(at, gal.size() + Vec2::new(10.0, 6.0));
                    painter.rect_filled(bg, 4.0, Color32::from_black_alpha(220));
                    painter.galley(at + Vec2::new(5.0, 3.0), gal, Color32::WHITE);
                }
            }
        }
        if matches!(self.want_png, Some(r) if r == Rect::NOTHING) {
            self.want_png = Some(rect);
        }
        stats
    }
}

fn nice_time_step(span: f64) -> f64 {
    for s in [1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0] {
        if span / s <= 6.0 {
            return s;
        }
    }
    600.0
}

pub fn fmt_ago(s: f64) -> String {
    let s = s.max(0.0);
    if s < 60.0 {
        if s < 10.0 && (s - s.round()).abs() > 0.05 {
            format!("{s:.1}s")
        } else {
            format!("{}s", s.round() as i64)
        }
    } else {
        let m = (s / 60.0).floor() as i64;
        let r = (s - m as f64 * 60.0).round() as i64;
        if r == 0 {
            format!("{m}m")
        } else {
            format!("{m}m{r:02}")
        }
    }
}

fn fmt_axis(v: f64) -> String {
    let a = v.abs();
    if a == 0.0 {
        "0".into()
    } else if a >= 100.0 {
        format!("{v:.0}")
    } else if a >= 10.0 {
        format!("{v:.1}")
    } else {
        format!("{v:.2}")
    }
}

pub fn fmt_val(v: f64, unit: &str, mode: &str) -> String {
    let a = v.abs();
    let n = if mode == "Diode" {
        format!("{v:.4}") // the meter's diode digits: 0.9711
    } else if a >= 1000.0 {
        format!("{v:.0}")
    } else if a >= 100.0 {
        format!("{v:.1}")
    } else if a >= 10.0 {
        format!("{v:.2}")
    } else {
        format!("{v:.3}")
    };
    format!("{n} {unit}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_are_round() {
        assert_eq!(ticks(0.0, 5.0, 5), vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0]);
        let t = ticks(0.0, 1.0, 5);
        assert_eq!(t.len(), 6);
        assert!((t[3] - 0.6).abs() < 1e-9);
    }

    #[test]
    fn keeps_spikes_when_zoomed_out() {
        let mut pts: Vec<(f64, f64)> = (0..10_000).map(|i| (i as f64 * 0.01, 1.0)).collect();
        pts[5000].1 = 9.0; // one short spike
        let d = decimate(&pts, 0.0, 100.0, 200);
        assert!(d.len() <= 201);
        assert!(d.iter().any(|&(_, _, hi)| hi == 9.0));
    }

    #[test]
    fn labels() {
        assert_eq!(scale_label("Diode", (0.0, 1.0)), "0 – 1 V");
        assert_eq!(fmt_val(0.9711, "V", "Diode"), "0.9711 V");
        assert_eq!(fmt_val(0.9711, "V", "VDC"), "0.971 V");
        assert_eq!(scale_label("VDC", (-1.0, 1.0)), "±1 V");
        assert_eq!(scale_label("Ohm", (0.0, 10_000.0)), "0 – 10 kΩ");
        assert_eq!(span_label(60.0), "1 min");
        assert_eq!(fmt_ago(75.0), "1m15");
    }
}
