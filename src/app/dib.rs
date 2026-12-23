//! Dibary layout: full window (3 columns) and mini window, Mark + History,
//! Open history window, Settings panel, recent jobs and the crash prompt.

use std::collections::VecDeque;

use egui::{
    Align, Color32, CornerRadius, FontFamily, FontId, Key, Layout, RichText, Sense, Stroke, Vec2,
};

use super::dib_graph::GraphState;
use super::history::{self, Mark};
use super::job::{self, JobInfo};
use crate::multimeter::{GenScpi, MeterMode};

pub const YELLOW: Color32 = Color32::from_rgb(0xff, 0xd1, 0x66);
/// Smallest DC voltage Auto-Mark saves by itself (see dib_auto_mark_tick).
const VDC_AUTO_MIN: f64 = 0.5;

pub const BLUE_BTN: Color32 = crate::brand::ACCENT;
pub const DIM: Color32 = Color32::from_rgb(0x8a, 0x8a, 0x8a);
pub const RED: Color32 = Color32::from_rgb(0xff, 0x6b, 0x6b);
pub const GREEN: Color32 = Color32::from_rgb(0x7e, 0xe2, 0xa8);
pub const CYAN: Color32 = crate::brand::READOUT;

/// The modes on the buttons. Temp only in the full window.
pub const MODES: [MeterMode; 5] = [
    MeterMode::Vdc,
    MeterMode::Res,
    MeterMode::Cont,
    MeterMode::Diod,
    MeterMode::Temp,
];

pub fn mode_colors(label: &str) -> (Color32, Color32) {
    match label {
        "VDC" => (
            Color32::from_rgb(0xff, 0xd1, 0x66),
            Color32::from_rgb(0x3a, 0x30, 0x12),
        ),
        "Ohm" => (
            Color32::from_rgb(0x7e, 0xe2, 0xa8),
            Color32::from_rgb(0x17, 0x33, 0x26),
        ),
        "Cont" => (
            Color32::from_rgb(0xc9, 0xa7, 0xff),
            Color32::from_rgb(0x2a, 0x21, 0x40),
        ),
        "Diode" => (
            Color32::from_rgb(0x00, 0xe5, 0xff),
            Color32::from_rgb(0x0b, 0x34, 0x40),
        ),
        "Temp" => (
            Color32::from_rgb(0xff, 0xcf, 0x9a),
            Color32::from_rgb(0x3a, 0x2a, 0x16),
        ),
        _ => (Color32::from_gray(170), Color32::from_gray(50)),
    }
}

fn pill(ui: &mut egui::Ui, label: &str) {
    let (fg, bg) = mode_colors(label);
    egui::Frame::new()
        .fill(bg)
        .corner_radius(CornerRadius::same(3))
        .inner_margin(egui::Margin::symmetric(5, 1))
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(label.to_uppercase())
                        .size(10.0)
                        .strong()
                        .color(fg),
                )
                .selectable(false),
            );
        });
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum HwDate {
    Today,
    Week,
    Month,
    #[default]
    All,
}

/// History window filters.
#[derive(Default)]
pub struct HistWin {
    pub open: bool,
    pub mode: String,
    pub date: HwDate,
    pub job: String,
    pub job_query: String,
    pub job_list_open: bool,
    pub search: String,
    pub oldest_first: bool,
    pub page: usize,
}

/// (time, work order): identifies a marked reading.
pub type MarkKey = (String, String);

/// Edit box for a marked reading (a diode pair offers both readings).
pub struct EditBox {
    /// (time, work order) of each reading: indexes can change while it is open.
    pub keys: Vec<(String, String)>,
    pub pick: usize,
    pub value: String,
    /// The value text as first shown: unchanged text keeps the exact reading.
    pub orig_value: String,
    pub unit: String,
    pub factor: f64,
    pub line: String,
    pub note: String,
    pub confirm_delete: bool,
    pub error: String,
}

/// Screen state for the Dibary layout (not saved).
pub struct DibUi {
    pub graph: GraphState,
    pub trace: VecDeque<(f64, f64)>,
    pub trace_mode: String,
    pub last_trace: f64,
    pub tab_hist: bool,
    pub probe_line: String,
    pub note: String,
    /// Auto-Mark: recent (time, value) samples while waiting for a steady reading.
    pub am_window: VecDeque<(f64, f64)>,
    /// Auto-Mark: ready for the next point (probes were lifted since the last one).
    pub am_armed: bool,
    /// Auto-Mark: value of the last auto-saved point.
    pub am_last: f64,
    pub marks: Vec<Mark>,
    pub marks_loaded: bool,
    pub hist_all: bool,
    pub hist_search: String,
    pub hist_page: usize,
    /// (mark indexes, text) while renaming a line.
    /// Line rename in progress: (time, work order) of the readings (not list
    /// positions: a new Mark shifts those), the text, first frame.
    pub rename: Option<(Vec<MarkKey>, String, bool)>,
    pub conn_pop: bool,
    pub settings_open: bool,
    pub hw: HistWin,
    pub recent: Vec<JobInfo>,
    pub recent_at: f64,
    /// Recent jobs shown under History (folded to one line by default).
    pub recent_open: bool,
    /// `logic` ran without a `ui` pass after it: the window is hidden.
    pub logic_only: bool,
    /// egui time and wall clock at the last shown frame.
    pub clock_anchor: Option<(f64, std::time::Instant)>,
    pub init_done: bool,
    pub resume_prompt: bool,
    /// A job was opened while unsaved marks exist: ask to move them into it.
    pub move_ask: bool,
    /// Edit / delete box for one marked reading.
    pub edit: Option<EditBox>,
    pub resume_info: Option<(usize, String)>,
    pub mode_changed_at: f64,
    /// When the window was last re-sized by the app (zoom waits for it to settle).
    pub sized_at: f64,
    /// width of the mini window's Full/Pinned/Compact buttons last frame
    pub mini_btns_w: f32,
    pub hk_problems: Vec<(String, String)>,
    pub applied_view: Option<(bool, bool, bool, i32)>,
    /// Last place of each window kind (full / mini / compact), in screen pixels.
    pub win: crate::winpos::Saved,
    /// The saved places changed at this time and are not in the file yet.
    pub win_dirty: Option<f64>,
    /// A window move in progress: (target, step, frames waited).
    pub placing: Option<(crate::winpos::Geom, u8, u8)>,
    /// Frames waited for the window to report its title bar and borders.
    pub win_wait: u8,
    /// Times the current move was done again because it didn't take.
    pub place_tries: u8,
    /// Zoom seen last frame, and when it last changed: the window rects of
    /// that frame are still in the old zoom's units, so they are not recorded.
    pub win_zoom: (f32, f64),
    pub png_rect: Option<egui::Rect>,
    pub toast: Option<(String, f64)>,
    /// A message from code that has no clock; shown on the next frame.
    pub toast_pending: Option<String>,
    /// Error from the background network copy, shown as a message.
    pub net_err: std::sync::Arc<std::sync::Mutex<Option<String>>>,
    /// A background rename/edit of an older day file that failed.
    pub rewrite_err: std::sync::Arc<std::sync::Mutex<Option<String>>>,
    /// Background network copies still running (waited for on close).
    pub net_threads: Vec<std::thread::JoinHandle<()>>,
    /// Excel reports being built in the background.
    pub reports: Vec<ReportTask>,
    /// Counts changes to `marks`: the History lists are worked out again
    /// only when it or a filter changes, not on every frame.
    pub marks_gen: u64,
    pub hist_cache: Option<(HistKey, HistRows)>,
    pub hw_cache: Option<(HwKey, HistRows)>,
    /// The window was asked to close at this moment; it waits for saves.
    pub closing: Option<std::time::Instant>,
    pub cal: super::cal::CalUi,
}

/// Marks shown by a History list (indexes) and its rows (diode pairs joined).
pub type HistRows = std::sync::Arc<(Vec<usize>, Vec<history::Disp>)>;
/// (marks version, work order, mode, all modes, search, diode table)
pub type HistKey = (u64, String, String, bool, String, bool);
/// (marks version, mode, job, date, search, oldest first, today)
pub type HwKey = (u64, String, String, HwDate, String, bool, chrono::NaiveDate);

/// A finished report: its file and the network copy still running.
pub type ReportDone = Result<(std::path::PathBuf, Option<std::thread::JoinHandle<()>>), String>;

/// An Excel report built in the background: its file and network copy.
pub struct ReportTask {
    pub handle: std::thread::JoinHandle<ReportDone>,
    pub manual: bool,
}

/// A number the way the XDM screen writes it: `int` digits before the point
/// (leading zeros), `dec` after, "-" only when the shown digits are not all
/// zero ("0000.2", "0.9711", "-0001.2", never "-000.0").
pub(super) fn meter_style(v: f64, int: usize, dec: usize) -> String {
    let width = int + if dec > 0 { dec + 1 } else { 0 };
    let body = format!("{:0width$.dec$}", v.abs());
    let sign = if v < 0.0 && !body.trim_matches(['0', '.']).is_empty() {
        "-"
    } else {
        ""
    };
    format!("{sign}{body}")
}

impl Default for DibUi {
    fn default() -> Self {
        Self {
            graph: GraphState::default(),
            trace: VecDeque::new(),
            trace_mode: String::new(),
            last_trace: 0.0,
            tab_hist: false,
            probe_line: String::new(),
            am_window: VecDeque::new(),
            am_armed: true,
            am_last: f64::NAN,
            note: String::new(),
            marks: Vec::new(),
            marks_loaded: false,
            hist_all: false,
            hist_search: String::new(),
            hist_page: 0,
            rename: None,
            conn_pop: false,
            settings_open: false,
            hw: HistWin {
                mode: String::new(),
                ..Default::default()
            },
            recent: Vec::new(),
            recent_at: -100.0,
            recent_open: false,
            logic_only: false,
            clock_anchor: None,
            init_done: false,
            resume_prompt: false,
            move_ask: false,
            edit: None,
            resume_info: None,
            mode_changed_at: -100.0,
            sized_at: -100.0,
            mini_btns_w: 210.0,
            hk_problems: Vec::new(),
            applied_view: None,
            win: crate::winpos::load(),
            win_dirty: None,
            placing: None,
            win_wait: 0,
            place_tries: 0,
            win_zoom: (1.0, -100.0),
            png_rect: None,
            toast: None,
            toast_pending: None,
            net_err: Default::default(),
            rewrite_err: Default::default(),
            net_threads: Vec::new(),
            reports: Vec::new(),
            marks_gen: 0,
            hist_cache: None,
            hw_cache: None,
            closing: None,
            cal: super::cal::CalUi::default(),
        }
    }
}

impl super::MyApp {
    pub(super) fn dib_mode_label(&self) -> String {
        self.metermode.button_label().to_owned()
    }

    pub(super) fn dib_toast(&mut self, msg: impl Into<String>, now: f64) {
        self.dib.toast = Some((msg.into(), now + 3.0));
    }

    /// Once per start: dark theme, crash prompt, old-recording clean-up, window view.
    pub(super) fn dib_init(&mut self, ctx: &egui::Context) {
        if self.dib.init_done {
            return;
        }
        self.dib.init_done = true;
        ctx.set_theme(egui::Theme::Dark);
        // Ctrl +/- would fight the mini window's own zoom
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        ctx.style_mut_of(egui::Theme::Dark, |st| {
            use egui::TextStyle::*;
            for (ts, size) in [
                (Body, 14.0),
                (Button, 14.0),
                (Small, 11.5),
                (Monospace, 13.0),
                (Heading, 19.0),
            ] {
                if let Some(f) = st.text_styles.get_mut(&ts) {
                    f.size = size;
                }
            }
            st.spacing.button_padding = Vec2::new(10.0, 5.0);
            st.spacing.interact_size.y = 26.0;
        });
        crate::brand::apply_visuals(ctx);
        // A marker file exists while the app runs; if it is still there at
        // start, the last run did not close normally.
        let marker = self.dib_marker();
        let crashed = marker.exists() || !self.job.clean_exit;
        // The marker also holds the job that was open, which may be newer
        // than the last settings save.
        if let Ok(t) = std::fs::read_to_string(&marker) {
            let mut l = t.lines().skip(1);
            if let (Some(wo), Some(dev)) = (l.next(), l.next()) {
                self.job.wo = wo.to_owned();
                self.job.device = dev.to_owned();
            }
        }
        self.dib.resume_prompt = crashed && self.job.crash_prompt && !self.job.wo.is_empty();
        self.job.clean_exit = false;
        let _ = std::fs::create_dir_all(self.job.folder_path());
        self.dib_write_marker();
        if self.job.rec_on_start {
            self.job.rec_on = true;
        }
        if self.job.start_pinned {
            self.job.pinned = true;
        }
        self.dib_cleanup_old_csv();
        self.dib_reload_marks();
    }

    /// File that marks "the app is running" for this window profile.
    pub(super) fn dib_marker(&self) -> std::path::PathBuf {
        self.job
            .folder_path()
            .join(format!(".running-{}", job::file_part(&self.profile_name)))
    }

    /// Write the running marker with the open job (crash-safe job memory).
    pub(super) fn dib_write_marker(&self) {
        let _ = std::fs::write(
            self.dib_marker(),
            format!(
                "{}\n{}\n{}\n",
                std::process::id(),
                self.job.wo,
                self.job.device
            ),
        );
    }

    fn dib_cleanup_old_csv(&self) {
        // half-written temporary copies left by a crash during a save
        if let Ok(dir) = std::fs::read_dir(self.job.folder_path()) {
            for e in dir.flatten() {
                let n = e.file_name().to_string_lossy().into_owned();
                if n.starts_with(".~") && n.ends_with(".tmp") {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
        let days = self.job.keep_csv_days;
        if days == 0 {
            return;
        }
        let limit =
            std::time::SystemTime::now() - std::time::Duration::from_secs(days as u64 * 86_400);
        let Ok(dir) = std::fs::read_dir(self.job.folder_path()) else {
            return;
        };
        for e in dir.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if job::wo_from_name(&name).is_none() {
                continue;
            }
            if let Ok(m) = e.metadata().and_then(|m| m.modified()) {
                if m < limit {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
    }

    pub(super) fn dib_reload_marks(&mut self) {
        let mut fresh = history::load_marks(&self.job.folder_path());
        // keep marks the files don't hold yet: still being saved in the
        // background, or never saved because no job is open
        let on_disk: std::collections::HashSet<(&str, &str)> = fresh
            .iter()
            .map(|f| (f.ts_raw.as_str(), f.wo.as_str()))
            .collect();
        let unsaved: Vec<_> = std::mem::take(&mut self.dib.marks)
            .into_iter()
            .filter(|m| !on_disk.contains(&(m.ts_raw.as_str(), m.wo.as_str())))
            .collect();
        drop(on_disk);
        if !unsaved.is_empty() {
            fresh.extend(unsaved);
            fresh.sort_by(|a, b| b.ts_raw.cmp(&a.ts_raw));
        }
        self.dib.marks = fresh;
        self.dib.marks_gen += 1;
        self.dib.marks_loaded = true;
    }

    /// Window size / always-on-top for full vs mini.
    pub(super) fn dib_apply_view(&mut self, ctx: &egui::Context) {
        // the mini window is as tall as the screen it is on (minus the taskbar)
        let zoom = ctx.zoom_factor();
        let monitor = ctx.input(|i| i.viewport().monitor_size);
        // Usable area (no taskbar / PowerToys Dock). Window sizes below are the
        // inside of the window, so leave ~40 pt for the title bar and a gap.
        let work = work_area(ctx);
        let room = work.map(|w| Vec2::new(w.width() - 16.0, w.height() - 40.0));
        // Re-size only when the window kind changes (not on every screen-size report:
        // those move with the mini window's zoom and would fight it).
        let want = (self.job.mini, self.job.pinned, self.job.compact, 0);
        if self.dib.applied_view == Some(want) {
            return;
        }
        if (zoom - 1.0).abs() > 0.001 {
            // size the windows at normal zoom; the mini zoom is worked out again after
            ctx.set_zoom_factor(1.0);
            return;
        }
        if self.job.mini
            && !self.job.compact
            && monitor.is_none()
            && self.dib.applied_view.is_none()
        {
            return; // screen size not known yet: try again next frame
        }
        let first = self.dib.applied_view.is_none();
        let before = self.dib.applied_view;
        self.dib.applied_view = Some(want);
        let (mini, pinned, compact, _) = want;
        let level = if mini && pinned {
            egui::WindowLevel::AlwaysOnTop
        } else {
            egui::WindowLevel::Normal
        };
        ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(level));
        // the 3-column layout needs room; the mini window can be small
        let min = if mini {
            Vec2::new(180.0, 160.0)
        } else {
            Vec2::new(1100.0, 560.0)
        };
        let min = match room {
            Some(m) => Vec2::new(min.x.min(m.x), min.y.min(m.y)),
            None => min,
        };
        ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(min));
        // same window kind (only Pinned changed): nothing to move
        let kind = win_kind(mini, compact);
        if before.is_some_and(|b| win_kind(b.0, b.2) == kind) {
            return;
        }
        // a new window reports its title bar and borders a few frames late on
        // some systems: wait for them (they decide what fits on the screen)
        let cur = win_now(ctx);
        let unframed = cur.is_some_and(|c| c.fw == 0 && c.fh == 0);
        if cur.is_none() || (first && unframed && self.dib.win_wait < 20) {
            if cur.is_some() {
                self.dib.win_wait += 1;
                ctx.request_repaint();
            }
            // (no size at all = minimized: wait for it without spinning)
            self.dib.applied_view = before; // try again next frame
            return;
        }
        let Some(cur) = cur else { return };
        let mons = self.win_monitors(ctx, &cur);
        // the place this kind of window had last time, else a default one
        let target = match self.dib.win.get(kind).filter(crate::winpos::sane) {
            Some(g) => g,
            None => {
                let m = crate::winpos::monitor_for(&cur, &mons).copied();
                let sc = cur.scale;
                let px = |pt: f32| (pt * sc).round() as i32;
                let (mw, mh) = m
                    .map(|m| (m.right - m.left, m.bottom - m.top))
                    .unwrap_or((px(1440.0), px(940.0)));
                let (w, h) = if !mini {
                    let (w, h) = self.job.full_size.unwrap_or((1440.0, 940.0));
                    (px(w), px(h))
                } else if compact {
                    (px(480.0), px(260.0))
                } else {
                    (px(480.0), mh) // as tall as the usable screen
                };
                let (x, y) = match (m, mini) {
                    // full window: middle of the screen
                    (Some(m), false) => (
                        m.left + (mw - w - cur.fw) / 2,
                        m.top + (mh - h - cur.fh) / 2,
                    ),
                    // mini: where the window is, from the top of the screen
                    (Some(m), true) if !compact => (cur.x, m.top),
                    _ => (cur.x, cur.y),
                };
                crate::winpos::Geom {
                    x,
                    y,
                    w,
                    h,
                    fw: cur.fw,
                    fh: cur.fh,
                    scale: sc,
                    maximized: false,
                }
            }
        };
        let target = crate::winpos::fit(&target, &mons);
        self.dib.sized_at = ctx.input(|i| i.time);
        // already there (the usual start): leave the window alone
        let near = |a: i32, b: i32| (a - b).abs() <= 2;
        if first
            && cur.maximized == target.maximized
            && (cur.maximized
                || (near(cur.x, target.x)
                    && near(cur.y, target.y)
                    && near(cur.w, target.w)
                    && near(cur.h, target.h)))
        {
            return;
        }
        self.dib.place_tries = 0;
        self.dib.placing = Some((target, 0, 0));
    }

    /// The monitors to place a window on. Where the system can't list them,
    /// the usable area of the screen the window is on stands in.
    fn win_monitors(
        &self,
        ctx: &egui::Context,
        cur: &crate::winpos::Geom,
    ) -> Vec<crate::winpos::Mon> {
        let mons = crate::winpos::monitors();
        if !mons.is_empty() {
            return mons;
        }
        let ppp = ctx.pixels_per_point();
        work_area(ctx)
            .map(|w| crate::winpos::Mon {
                left: (w.left() * ppp).round() as i32,
                top: (w.top() * ppp).round() as i32,
                right: (w.right() * ppp).round() as i32,
                bottom: (w.bottom() * ppp).round() as i32,
                scale: cur.scale,
                primary: true,
            })
            .into_iter()
            .collect()
    }

    /// Move the window to its place in steps (position, then size, then
    /// maximize): a move to a monitor with another scale changes the size, so
    /// the size is set after the move has settled.
    fn dib_place_step(&mut self, ctx: &egui::Context) {
        let Some((g, step, waited)) = self.dib.placing else {
            return;
        };
        ctx.request_repaint();
        if waited > 0 {
            self.dib.placing = Some((g, step, waited - 1));
            return;
        }
        let ppp = ctx.pixels_per_point().max(0.1);
        let pos = egui::pos2(g.x as f32 / ppp, g.y as f32 / ppp);
        if std::env::var("RAILMETER_WINDEBUG").is_ok() {
            eprintln!(
                "place step {step} target {g:?} ppp {ppp} zoom {} now {:?}",
                ctx.zoom_factor(),
                win_now(ctx)
            );
        }
        match step {
            0 => {
                if ctx.input(|i| i.viewport().maximized) == Some(true) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(false));
                    self.dib.placing = Some((g, 0, 3)); // then move it
                    return;
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(pos));
                self.dib.placing = Some((g, 1, 3));
            }
            1 => {
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(Vec2::new(
                    g.w as f32 / ppp,
                    g.h as f32 / ppp,
                )));
                self.dib.placing = Some((g, 2, 3));
            }
            2 => {
                ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(pos));
                self.dib.placing = Some((g, 3, 4));
            }
            _ => {
                // did it take? (a move across monitors with different scales
                // can change the size once more) – if not, do it again
                let near = |a: i32, b: i32| (a - b).abs() <= 3;
                let ok = win_now(ctx).is_none_or(|c| {
                    near(c.w, g.w) && near(c.h, g.h) && near(c.x, g.x) && near(c.y, g.y)
                });
                if !ok && self.dib.place_tries < 2 {
                    self.dib.place_tries += 1;
                    self.dib.placing = Some((g, 0, 0));
                    return;
                }
                if g.maximized {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
                }
                self.dib.placing = None;
            }
        }
        self.dib.sized_at = ctx.input(|i| i.time);
    }

    /// Remember where the window is (per window kind), and write it to the
    /// file a moment after it stops changing.
    pub(super) fn dib_win_track(&mut self, ctx: &egui::Context, now: f64) {
        self.dib_place_step(ctx);
        let zoom = ctx.zoom_factor();
        if (zoom - self.dib.win_zoom.0).abs() > 0.0005 {
            self.dib.win_zoom = (zoom, now);
        }
        let want = (self.job.mini, self.job.pinned, self.job.compact, 0);
        if self.dib.placing.is_none()
            && now - self.dib.win_zoom.1 > 0.25
            && self.dib.applied_view == Some(want)
            && now - self.dib.sized_at > 0.6
            && ctx.input(|i| i.viewport().minimized) != Some(true)
        {
            if let Some(cur) = win_now(ctx).filter(crate::winpos::sane) {
                let kind = win_kind(self.job.mini, self.job.compact);
                let old = self.dib.win.get(kind);
                // maximized: keep the normal place underneath, flag it only
                let new = match (cur.maximized, old) {
                    (true, Some(o)) => crate::winpos::Geom {
                        maximized: true,
                        ..o
                    },
                    _ => cur,
                };
                if old != Some(new)
                    || self.dib.win.last != kind
                    || (self.dib.win.zoom - zoom).abs() > 0.0005
                {
                    self.dib.win.set(kind, new);
                    self.dib.win.last = kind.to_owned();
                    self.dib.win.zoom = zoom;
                    self.dib.win_dirty = Some(now);
                }
            }
        }
        if self.dib.win_dirty.is_some_and(|t| now - t > 1.0) {
            self.dib.win_dirty = None;
            crate::winpos::save(&self.dib.win);
        }
    }

    /// Mini window: everything zooms with the window width, so stretching or
    /// shrinking it keeps the same layout, just bigger or smaller.
    pub(super) fn dib_mini_zoom(&mut self, ctx: &egui::Context) {
        let zoom = ctx.zoom_factor();
        if !self.job.mini {
            if (zoom - 1.0).abs() > 0.001 {
                ctx.set_zoom_factor(1.0);
            }
            return;
        }
        // wait until the mini window has its size, then follow the user's resizing
        let want = (self.job.mini, self.job.pinned, self.job.compact, 0);
        if self.dib.applied_view != Some(want)
            || self.dib.placing.is_some()
            || ctx.input(|i| i.time) - self.dib.sized_at < 0.8
        {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
            return;
        }
        // width in real pixels (this frame's points × this frame's scale: always consistent)
        let rect = ctx.content_rect();
        let px = rect.size() * ctx.pixels_per_point();
        let native = ctx.native_pixels_per_point().unwrap_or(1.0);
        // follow the width, but never so big that the window can't hold the
        // short layout (about 664 points tall) - whichever runs out first
        let min_h = if self.job.compact { 180.0 } else { 664.0 };
        let z = (px.x / (480.0 * native))
            .min(px.y / (min_h * native))
            .clamp(0.75, 3.0);
        if (z - zoom).abs() > 0.03 {
            ctx.set_zoom_factor(z);
        }
    }

    /// Called once per graph tick from update: time-stamped trace for the graph.
    pub(super) fn dib_push_trace(&mut self, now: f64) {
        let label = self.dib_mode_label();
        if label != self.dib.trace_mode {
            self.dib.mode_changed_at = now;
            self.dib.trace.clear();
            self.dib.trace_mode = label;
            self.dib.graph.reference = None;
            self.dib.graph.measure = None;
        }
        if !self.curr_meas.is_finite() || self.connection_state != super::ConnectionState::Connected
        {
            return;
        }
        // Right after a mode change the last value is still from the old mode
        // (e.g. 350 °C showing up on the VDC graph): wait for fresh readings.
        if now - self.dib.mode_changed_at < 1.0 {
            return;
        }
        let every = (self.graph_update_interval_ms.max(20) as f64) / 1000.0;
        // slow update intervals: points further apart are not a gap
        self.dib.graph.gap_secs = (every * 2.5).max(1.0);
        if now - self.dib.last_trace < every * 0.95 {
            return;
        }
        self.dib.last_trace = now;
        self.dib.trace.push_back((now, self.curr_meas));
        let keep = self.job.keep_secs.max(60) as f64;
        while self.dib.trace.front().is_some_and(|p| p.0 < now - keep) {
            self.dib.trace.pop_front();
        }
    }

    fn dib_diode_type(&self) -> &'static str {
        if self.job.diode_direct {
            crate::brand::tr("Direct", "Directo")
        } else {
            crate::brand::tr("Indirect", "Indirecto")
        }
    }

    /// Save the reading under the line being probed.
    /// Auto-Mark: once the reading holds steady for about a second, save it as a
    /// Mark (with the "saved" sound). The next point is only taken after the probes
    /// are lifted (OL / ~0 V) or the reading changes by more than ~5 %.
    ///
    /// DC volts: probes in the air are not 0 V. In auto range the meter drops
    /// to its mV range, whose very high input resistance picks up stray
    /// voltage (tens to a few hundred mV, slowly drifting). Auto ignores
    /// anything under VDC_AUTO_MIN; the Mark button still saves it.
    pub(super) fn dib_auto_mark_tick(&mut self, now: f64) {
        // smallest steadiness band per mode, so a flickering last digit still counts
        let floor = match self.metermode {
            MeterMode::Vdc => 0.001,
            MeterMode::Res | MeterMode::Cont => 0.05,
            MeterMode::Diod => 0.002,
            _ => 0.0,
        };
        if !self.job.auto_mark
            || floor == 0.0
            || self.scpi_is_psu
            || self.connection_state != super::ConnectionState::Connected
        {
            self.dib.am_window.clear();
            return;
        }
        if now - self.dib.mode_changed_at < 2.5 {
            self.dib.am_window.clear();
            self.dib.am_armed = true;
            return;
        }
        let v = self.curr_meas;
        let open = !v.is_finite()
            || v.abs() >= crate::helpers::METER_OVERLOAD_VALUE
            || (self.metermode == MeterMode::Vdc && v.abs() < VDC_AUTO_MIN);
        if open {
            // nothing on the probes: ready for the next point
            self.dib.am_window.clear();
            self.dib.am_armed = true;
            return;
        }
        if !self.dib.am_armed {
            // still on the point just saved: only a big change starts a new one
            let last = self.dib.am_last;
            if (v - last).abs() > (last.abs() * 0.05).max(floor * 5.0) {
                self.dib.am_armed = true;
                self.dib.am_window.clear();
            } else {
                return;
            }
        }
        self.dib.am_window.push_back((now, v));
        while self.dib.am_window.front().is_some_and(|p| p.0 < now - 1.0) {
            self.dib.am_window.pop_front();
        }
        let Some(first) = self.dib.am_window.front() else {
            return;
        };
        if now - first.0 < 0.95 {
            return; // not a full second of readings yet
        }
        let (lo, hi) = self
            .dib
            .am_window
            .iter()
            .fold((f64::MAX, f64::MIN), |(lo, hi), p| {
                (lo.min(p.1), hi.max(p.1))
            });
        let band = (v.abs() * 0.005).max(floor);
        if hi - lo <= 2.0 * band {
            self.dib_mark(now);
            self.dib.am_armed = false;
            self.dib.am_last = v;
            self.dib.am_window.clear();
        }
    }

    pub(super) fn dib_mark(&mut self, now: f64) {
        if now - self.dib.mode_changed_at < 2.5 {
            self.dib_toast(
                crate::brand::tr(
                    "Wait a moment – the meter is still switching modes",
                    "Espera un momento – el medidor aún está cambiando de modo",
                ),
                now,
            );
            return;
        }
        if !self.curr_meas.is_finite() {
            self.dib_toast(
                crate::brand::tr("No reading to mark yet", "Aún no hay lectura para marcar"),
                now,
            );
            return;
        }
        let line = self.dib.probe_line.trim().to_owned();
        let note = self.dib.note.trim().to_owned();
        let saved = self.job_write("mark", &line, &note);
        let row = self.job_row_pub("mark", &line, &note);
        // the exact time saved in the file, so renaming finds this row later
        let written = if saved {
            self.job_ui.recorder.last_written.clone()
        } else {
            None // not saved: use the time now, not an older saved row
        };
        let (ts, ts_raw) = written.unwrap_or_else(|| {
            // later than the newest mark: two marks never share a time
            let newest = self.dib.marks.iter().filter_map(|m| m.ts).max();
            let t = job::unique_after(chrono::Local::now().naive_local(), newest);
            (t, t.format(history::TS_FMT).to_string())
        });
        self.dib.marks_gen += 1;
        self.dib.marks.insert(
            0,
            Mark {
                ts_raw,
                ts: Some(ts),
                mode: row.mode,
                value: row.value,
                unit: row.unit,
                shown: row.shown,
                line: row.line,
                note: row.note,
                diode_type: row.diode_type,
                wo: row.wo,
                device: row.device,
                file: self.job_csv_path(),
                edited: String::new(),
                unsaved: !saved,
            },
        );
        self.dib.note.clear();
        self.dib.hist_page = 0;
        let saves = saved;
        let failed = !saved && self.job_saves();
        play_saved_sound();
        let v = self.dib.marks[0].display();
        self.dib_toast(
            crate::trf!(
                "Marked {v}{}{}",
                "Marcado {v}{}{}",
                if line.is_empty() {
                    String::new()
                } else {
                    format!(" · {line}")
                },
                if saves {
                    ""
                } else if failed {
                    crate::brand::tr(
                        " · ⚠ could not save to the file (on screen only)",
                        " · ⚠ no se pudo guardar en el archivo (solo en pantalla)",
                    )
                } else {
                    crate::brand::tr(" · unsaved (no job)", " · sin guardar (sin trabajo)")
                }
            ),
            now,
        );
    }

    // ---------------------------------------------------------------- layout

    /// Header buttons on the right: New / Misc / Open / Save, connection chip, Mini.
    pub(super) fn dib_header_right(&mut self, ui: &mut egui::Ui, now: f64) {
        let mini = self.job.mini;
        if ui
            .button(if mini {
                crate::brand::tr("Full", "Completa")
            } else {
                crate::brand::tr("Mini", "Mini")
            })
            .on_hover_text(if mini {
                crate::brand::tr("Open the full window", "Abrir la ventana completa")
            } else {
                crate::brand::tr("Switch to the mini window", "Cambiar a la ventana mini")
            })
            .clicked()
        {
            if !mini {
                if let Some(r) = ui.ctx().input(|i| i.viewport().inner_rect) {
                    self.job.full_size = Some((r.width(), r.height()));
                }
            }
            self.job.mini = !mini;
        }
        if mini {
            let pin = ui
                .add(
                    egui::Button::new(crate::brand::tr("Pinned", "Fijada"))
                        .selected(self.job.pinned),
                )
                .on_hover_text(crate::brand::tr(
                    "Keep the mini window on top of other windows",
                    "Mantener la ventana mini encima de las demás",
                ));
            if pin.clicked() {
                self.job.pinned = !self.job.pinned;
            }
            if ui
                .button(if self.job.compact {
                    crate::brand::tr("Expand", "Expandir")
                } else {
                    crate::brand::tr("Compact", "Compacta")
                })
                .clicked()
            {
                self.job.compact = !self.job.compact;
            }
            return;
        }
        // connection chip
        let connected = self.connection_state == super::ConnectionState::Connected;
        let dev = self.device.lock().unwrap().clone();
        let model = dev
            .split(',')
            .nth(1)
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Meter".to_owned());
        let port = self
            .serial_port
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or("")
            .to_owned();
        let (txt, fg, bg) = if connected {
            (
                format!("{model} · {port}  v"),
                GREEN,
                Color32::from_rgb(0x13, 0x26, 0x1a),
            )
        } else {
            (
                crate::brand::tr("Disconnected  v", "Desconectado  v").to_owned(),
                Color32::from_rgb(0xff, 0xb3, 0xb3),
                Color32::from_rgb(0x2a, 0x12, 0x12),
            )
        };
        let chip = ui.add(
            egui::Button::new(RichText::new(format!("    {txt}")).color(fg))
                .fill(bg)
                .corner_radius(CornerRadius::same(12)),
        );
        ui.painter()
            .circle_filled(chip.rect.left_center() + Vec2::new(12.0, 0.0), 4.0, fg);
        if chip.clicked() {
            self.dib.conn_pop = !self.dib.conn_pop;
        }
        ui.separator();
        let _ = now;
    }

    /// Connection settings pop-over (from the chip).
    pub(super) fn dib_connection_popup(&mut self, ctx: &egui::Context, connect_now: &mut bool) {
        if !self.dib.conn_pop {
            return;
        }
        let mut open = true;
        egui::Window::new(crate::brand::tr("Meter connection", "Conexión del medidor"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::RIGHT_TOP, [-90.0, 60.0])
            .show(ctx, |ui| {
                ui.set_min_width(420.0);
                let mut cn = *connect_now;
                ui.horizontal_wrapped(|ui| {
                    self.show_connection_block(ui, &mut cn, true);
                });
                *connect_now = cn;
            });
        if !open {
            self.dib.conn_pop = false;
        }
    }

    /// The big reading display.
    /// The reading and unit exactly as the big display shows them (also
    /// what the stream panel shows).
    pub(super) fn dib_lcd_text(&self) -> (String, String) {
        let (val, unit) = self.lcd_text();
        let diode = self.dib_mode_label() == "Diode";
        // the OWON screen format; other meters keep their own digits
        let owon = self.connection_type == super::ConnectionType::ScpiSerial;
        if owon
            && diode
            && self.curr_meas.is_finite()
            && !crate::helpers::is_meter_overload(self.curr_meas, self.metermode)
        {
            (meter_style(self.curr_meas, 1, 4), "V".to_owned()) // like the XDM 3 V diode range: 0.9711 V
        } else if owon
            && self.metermode == MeterMode::Cont
            && self.curr_meas.is_finite()
            && !crate::helpers::is_meter_overload(self.curr_meas, self.metermode)
        {
            // like the XDM in continuity (1000 Ω range): "0000.2 Ω"
            (meter_style(self.curr_meas, 4, 1), unit)
        } else if !self.curr_meas.is_finite() {
            ("- - - -".to_owned(), String::new())
        } else {
            (val.replace(' ', ""), unit)
        }
    }

    fn dib_lcd(&mut self, ui: &mut egui::Ui, height: f32) {
        let (val, unit) = self.dib_lcd_text();
        let label = self.dib_mode_label();
        let diode = label == "Diode";
        let badge = match label.as_str() {
            "Cont" if self.curr_meas.is_finite() => {
                if self.curr_meas <= self.cont_threshold as f64 {
                    // "BEEP" only when the meter's beeper is really on
                    Some((
                        if self.beeper_enabled {
                            crate::brand::tr("BEEP", "PITA")
                        } else {
                            crate::brand::tr("CLOSED", "CERRADO")
                        },
                        GREEN,
                        Color32::from_rgb(0x17, 0x5c, 0x32),
                    ))
                } else {
                    Some((
                        crate::brand::tr("OPEN", "ABIERTO"),
                        DIM,
                        Color32::from_gray(40),
                    ))
                }
            }
            "Diode" if self.curr_meas.is_finite() => {
                if crate::helpers::is_meter_overload(self.curr_meas, self.metermode) {
                    Some(("OL", DIM, Color32::from_gray(40)))
                } else if self.curr_meas < 0.05 {
                    Some((
                        crate::brand::tr("SHORT", "CORTO"),
                        Color32::WHITE,
                        Color32::from_rgb(0x8b, 0, 0),
                    ))
                } else {
                    Some(("OK", GREEN, Color32::from_rgb(0x17, 0x5c, 0x32)))
                }
            }
            _ => None,
        };
        egui::Frame::new()
            .fill(Color32::BLACK)
            .stroke(Stroke::new(1.0, Color32::from_gray(70)))
            .corner_radius(CornerRadius::same(4))
            .inner_margin(egui::Margin::symmetric(14, 8))
            .show(ui, |ui| {
                ui.set_min_height(height);
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    if let Some((t, fg, bg)) = badge {
                        egui::Frame::new()
                            .fill(bg)
                            .corner_radius(CornerRadius::same(3))
                            .inner_margin(egui::Margin::symmetric(6, 2))
                            .show(ui, |ui| {
                                ui.label(RichText::new(t).strong().size(12.0).color(fg));
                            });
                    }
                    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                        ui.vertical(|ui| {
                            ui.with_layout(Layout::top_down(Align::Max), |ui| {
                                // one line always: shrink the digits to the width
                                // (a narrow column would wrap them otherwise)
                                let fam = FontFamily::Name("B612Mono-Bold".into());
                                let base: f32 = if height > 90.0 {
                                    58.0
                                } else if height < 70.0 {
                                    36.0
                                } else {
                                    44.0
                                };
                                let room = ui.available_width().max(40.0);
                                let wide = ui
                                    .painter()
                                    .layout_no_wrap(
                                        val.clone(),
                                        FontId::new(base, fam.clone()),
                                        CYAN,
                                    )
                                    .size()
                                    .x;
                                let size = if wide > room {
                                    (base * room / wide).floor().max(12.0)
                                } else {
                                    base
                                };
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(val).color(CYAN).font(FontId::new(size, fam)),
                                    )
                                    .extend(),
                                );
                                // unit and diode type share a row, so the display
                                // keeps one height in every mode
                                ui.horizontal(|ui| {
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.label(RichText::new(unit).color(CYAN).font(
                                            FontId::new(
                                                18.0,
                                                FontFamily::Name("B612Mono-Bold".into()),
                                            ),
                                        ));
                                        if diode {
                                            ui.label(
                                                RichText::new(self.dib_diode_type().to_uppercase())
                                                    .size(11.0)
                                                    .strong()
                                                    .color(CYAN),
                                            );
                                        }
                                    });
                                });
                            });
                        });
                    });
                });
            });
    }

    fn dib_mode_buttons(&mut self, ui: &mut egui::Ui, with_temp: bool) {
        let modes: Vec<MeterMode> = MODES
            .iter()
            .copied()
            .filter(|m| with_temp || *m != MeterMode::Temp)
            .collect();
        let n = modes.len() as f32;
        let w = ((ui.available_width() - 6.0 * (n - 1.0)) / n).max(40.0);
        let read_only = self.is_read_only();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            // narrow column: tighter buttons so all of them fit
            let tight = w < 62.0;
            if tight {
                ui.spacing_mut().button_padding.x = 3.0;
            }
            for m in modes {
                let sel = self.metermode == m;
                let mut b = egui::Button::new(crate::brand::ink(
                    RichText::new(crate::brand::word(m.button_label())).size(if tight {
                        13.0
                    } else {
                        15.0
                    }),
                    sel,
                ))
                .min_size(Vec2::new(w, 42.0))
                .selected(sel);
                if sel {
                    b = b.fill(BLUE_BTN);
                }
                if ui.add_enabled(!read_only, b).clicked() && !sel {
                    self.set_mode(m);
                }
            }
        });
    }

    fn dib_meter_section(&mut self, ui: &mut egui::Ui) {
        if self.is_read_only() {
            ui.label(
                RichText::new(crate::brand::tr(
                    "Read only — change the mode and range on the meter",
                    "Solo lectura — cambia el modo y el rango en el medidor",
                ))
                .italics()
                .color(DIM),
            );
            return;
        }
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(crate::brand::tr("Sampling rate", "Muestreo"))
                    .color(Color32::from_gray(200)),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                for i in (0..self.ratecmd.len()).rev() {
                    let name = self.ratecmd.get_opt(i).0;
                    let b = egui::Button::new(crate::brand::ink(
                        RichText::new(crate::brand::word(name)),
                        self.curr_rate == i,
                    ))
                    .selected(self.curr_rate == i);
                    let b = if self.curr_rate == i {
                        b.fill(BLUE_BTN)
                    } else {
                        b
                    };
                    if ui.add(b).clicked() && self.curr_rate != i {
                        self.curr_rate = i;
                        self.confstring = self.ratecmd.gen_scpi(name);
                        self.queue_scpi(self.confstring.clone(), true);
                    }
                }
            });
        });
        let temp = self.metermode == MeterMode::Temp;
        let mut scale_set: Option<bool> = None;
        // Range and Auto-scale share a row only when they fit (the Temp
        // column is narrower)
        let share = ui.available_width() >= 330.0;
        if let Some(rangecmd) = &self.rangecmd {
            let mut idx = self.curr_range;
            let n = rangecmd.len();
            let names: Vec<&str> = (0..n).map(|i| rangecmd.get_opt(i).0).collect();
            let mut changed = false;
            let mut auto_scale = self.auto_scale_units(&self.metermode);
            let mut scale_changed = false;
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(if temp {
                        crate::brand::tr("Sensor", "Sensor")
                    } else {
                        crate::brand::tr("Range", "Rango")
                    })
                    .color(Color32::from_gray(200)),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    // Auto-scale shares the Range row (more room for History)
                    if share {
                        scale_changed = ui
                            .checkbox(
                                &mut auto_scale,
                                crate::brand::tr(
                                    "Units like the meter",
                                    "Unidades como el medidor",
                                ),
                            )
                            .on_hover_text(crate::brand::tr(
                                "Same units and digits as the meter's screen. Off = always V and Ω",
                                "Mismas unidades y dígitos que la pantalla del medidor. Apagado = siempre V y Ω",
                            ))
                            .changed();
                    }
                    egui::ComboBox::from_id_salt("dib_range")
                        .selected_text(names.get(idx).copied().unwrap_or("auto"))
                        .width(110.0)
                        .show_ui(ui, |ui| {
                            for (i, nm) in names.iter().enumerate() {
                                if ui.selectable_value(&mut idx, i, *nm).clicked() {
                                    changed = true;
                                }
                            }
                        });
                });
            });
            if scale_changed {
                scale_set = Some(auto_scale);
            }
            if changed {
                self.curr_range = idx;
                self.meter_auto_range = idx == 0 && !temp;
                let cmd = rangecmd.gen_scpi(rangecmd.get_opt(idx).0);
                self.confstring = cmd.clone();
                self.queue_scpi(cmd, true);
            }
        }
        // diode never beeps, so the Beeper box is for continuity only
        let beep_mode = self.metermode == MeterMode::Cont;
        if self.metermode == MeterMode::Diod && self.rangecmd.is_none() {
            let mut auto_scale = self.auto_scale_units(&self.metermode);
            let mut s_changed = false;
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                s_changed = ui
                    .checkbox(
                        &mut auto_scale,
                        crate::brand::tr("Units like the meter", "Unidades como el medidor"),
                    )
                    .changed();
            });
            if s_changed {
                self.set_auto_scale_units(self.metermode, auto_scale);
            }
            return;
        }
        if beep_mode && self.rangecmd.is_none() {
            // one row: Beeper left, Auto-scale right
            let mut beeper = self.beeper_enabled;
            // continuity always beeps: locked while the meter's beeper is on
            let cont = self.metermode == MeterMode::Cont && self.beeper_enabled;
            if cont {
                beeper = true;
            }
            let mut auto_scale = self.auto_scale_units(&self.metermode);
            let (mut b_changed, mut s_changed) = (false, false);
            ui.horizontal(|ui| {
                b_changed = ui.add_enabled(!cont, egui::Checkbox::new(&mut beeper, crate::brand::tr("Beeper", "Pitido")))
                    .on_disabled_hover_text(crate::brand::tr("Always on in continuity", "Siempre activo en continuidad"))
                    .changed();
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    s_changed = ui
                        .checkbox(
                            &mut auto_scale,
                            crate::brand::tr("Units like the meter", "Unidades como el medidor"),
                        )
                        .on_hover_text(crate::brand::tr(
                            "Same units and digits as the meter's screen. Off = always V and Ω",
                            "Mismas unidades y dígitos que la pantalla del medidor. Apagado = siempre V y Ω",
                        ))
                        .changed();
                });
            });
            if b_changed {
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
            if s_changed {
                self.set_auto_scale_units(self.metermode, auto_scale);
            }
            return;
        }
        if beep_mode {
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
        }
        if let Some(on) = scale_set {
            self.set_auto_scale_units(self.metermode, on);
        }
        if self.rangecmd.is_none() || !share {
            let mut auto_scale = self.auto_scale_units(&self.metermode);
            if ui
                .checkbox(
                    &mut auto_scale,
                    crate::brand::tr("Units like the meter", "Unidades como el medidor"),
                )
                .on_hover_text(crate::brand::tr(
                    "Same units and digits as the meter's screen. Off = always V and Ω",
                    "Mismas unidades y dígitos que la pantalla del medidor. Apagado = siempre V y Ω",
                ))
                .changed()
            {
                self.set_auto_scale_units(self.metermode, auto_scale);
            }
        }
    }

    fn dib_section(ui: &mut egui::Ui, title: &str) {
        ui.add_space(8.0);
        ui.label(
            RichText::new(title.to_uppercase())
                .size(10.5)
                .color(Color32::from_gray(120)),
        );
        ui.add_space(2.0);
    }

    fn dib_refresh_recent(&mut self, now: f64) {
        if now - self.dib.recent_at > 5.0 {
            let live = self.job_ui.recorder.live_stats();
            self.dib.recent = job::scan_jobs_live(&self.job.folder_path(), live);
            self.dib.recent_at = now;
        }
    }

    fn dib_recent_jobs(&mut self, ui: &mut egui::Ui, now: f64) {
        self.dib_recent_jobs_list(ui, now, true);
    }

    /// One line under History: tap to show the recent jobs.
    fn dib_recent_line(&mut self, ui: &mut egui::Ui, now: f64) {
        let open = self.dib.recent_open;
        let cur = if self.job.wo.is_empty() {
            String::new()
        } else {
            crate::trf!("{} · open now", "{} · abierto", self.job.wo)
        };
        let r = egui::Frame::new()
            .stroke(Stroke::new(1.0, Color32::from_gray(48)))
            .corner_radius(CornerRadius::same(4))
            .inner_margin(egui::Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(crate::trf!(
                                "RECENT JOBS · {}",
                                "TRABAJOS RECIENTES · {}",
                                if open {
                                    crate::brand::tr("hide", "ocultar")
                                } else {
                                    crate::brand::tr("show", "mostrar")
                                }
                            ))
                            .size(10.5)
                            .color(Color32::from_gray(150)),
                        )
                        .selectable(false),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(RichText::new(cur).size(12.0).color(YELLOW))
                                .selectable(false)
                                .truncate(),
                        );
                    });
                });
            });
        if ui
            .interact(r.response.rect, ui.id().with("recent_line"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(if open {
                crate::brand::tr("Hide recent jobs", "Ocultar trabajos recientes")
            } else {
                crate::brand::tr("Show recent jobs", "Mostrar trabajos recientes")
            })
            .clicked()
        {
            self.dib.recent_open = !open;
        }
        if self.dib.recent_open {
            ui.add_space(4.0);
            ui.allocate_ui(Vec2::new(ui.available_width(), 190.0), |ui| {
                self.dib_recent_jobs_list(ui, now, false);
            });
        }
    }

    fn dib_recent_jobs_list(&mut self, ui: &mut egui::Ui, now: f64, header: bool) {
        self.dib_refresh_recent(now);
        let mut list: Vec<JobInfo> = self.dib.recent.iter().take(10).cloned().collect();
        if !self.job.wo.is_empty() && !list.iter().any(|j| j.wo == self.job.wo) {
            list.insert(
                0,
                JobInfo {
                    wo: self.job.wo.clone(),
                    device: self.job.device.clone(),
                    last: chrono::Local::now(),
                    readings: 0,
                    marked: 0,
                },
            );
            list.truncate(10);
        }
        if header {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(crate::brand::tr("RECENT JOBS", "TRABAJOS RECIENTES"))
                        .size(10.5)
                        .color(Color32::from_gray(120)),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(crate::trf!("last {}", "último {}", list.len()))
                            .size(10.5)
                            .color(Color32::from_gray(110)),
                    );
                });
            });
        }
        let mut pick = None;
        egui::ScrollArea::vertical()
            .id_salt("recent_jobs")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for j in &list {
                    let cur = j.wo == self.job.wo;
                    let fill = if cur {
                        Color32::from_rgb(0x0f, 0x2a, 0x3a)
                    } else {
                        Color32::from_rgb(0x1a, 0x1a, 0x1a)
                    };
                    let stroke = if cur {
                        Color32::from_rgb(0x0b, 0x6f, 0xa8)
                    } else {
                        Color32::from_gray(48)
                    };
                    let r = egui::Frame::new()
                        .fill(fill)
                        .stroke(Stroke::new(1.0, stroke))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(egui::Margin::symmetric(10, 6))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                let misc = job::is_misc_id(&j.wo);
                                ui.add(
                                    egui::Label::new(RichText::new(&j.wo).strong().color(
                                        if misc {
                                            super::job_ui::MISC_BLUE
                                        } else {
                                            YELLOW
                                        },
                                    ))
                                    .selectable(false),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if cur {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(crate::brand::tr(
                                                    "open now", "abierto",
                                                ))
                                                .size(11.0)
                                                .color(Color32::from_rgb(0x7f, 0xc7, 0xff)),
                                            )
                                            .selectable(false),
                                        );
                                    } else {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(
                                                    j.last.format("%a, %b %-d").to_string(),
                                                )
                                                .size(11.0)
                                                .color(DIM),
                                            )
                                            .selectable(false),
                                        );
                                    }
                                });
                            });
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(if j.device.is_empty() {
                                            crate::brand::tr("no device", "sin equipo")
                                        } else {
                                            &j.device
                                        })
                                        .color(Color32::from_gray(225)),
                                    )
                                    .selectable(false)
                                    .truncate(),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if j.readings > 0 {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(crate::trf!(
                                                    "{} marked",
                                                    "{} marcadas",
                                                    j.marked
                                                ))
                                                .size(10.5)
                                                .color(DIM),
                                            )
                                            .selectable(false),
                                        );
                                    }
                                });
                            });
                        });
                    let resp = ui
                        .interact(r.response.rect, ui.id().with(("rj", &j.wo)), Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    if resp.clicked() && !cur {
                        pick = Some((j.wo.clone(), j.device.clone()));
                    }
                    ui.add_space(4.0);
                }
                if list.is_empty() {
                    ui.label(
                        RichText::new(crate::brand::tr("No jobs yet", "Aún no hay trabajos"))
                            .color(DIM),
                    );
                }
            });
        if let Some((wo, dev)) = pick {
            self.job_open(wo, dev, now);
        }
    }

    /// Left column (all modes but Temp): display, switches, Mark and History,
    /// with Recent jobs folded into one line at the bottom.
    fn dib_left_history(&mut self, ui: &mut egui::Ui, now: f64) {
        // Short window (laptop at 150 %): smaller display and a History of a
        // few rows, and the column scrolls, so nothing ends up out of reach.
        if ui.available_height() < 560.0 {
            egui::ScrollArea::vertical()
                .id_salt("left_hist_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| self.dib_left_history_in(ui, now, true));
        } else {
            self.dib_left_history_in(ui, now, false);
        }
    }

    fn dib_left_history_in(&mut self, ui: &mut egui::Ui, now: f64, short: bool) {
        ui.add_space(8.0);
        self.dib_lcd(ui, if short { 60.0 } else { 72.0 });
        ui.add_space(8.0);
        self.dib_mode_buttons(ui, true);
        ui.add_space(6.0);
        self.dib_meter_section(ui);
        ui.add_space(4.0);
        ui.separator();
        self.dib_mark_row(ui, now, true);
        ui.add_space(6.0);
        let recent_h = if self.dib.recent_open {
            34.0 + 194.0
        } else {
            34.0
        };
        let hist_h = if short {
            // header + 3 readable rows + pager
            232.0
        } else {
            (ui.available_height() - recent_h - 8.0).max(232.0)
        };
        let rpp = self.job.rows_per_page.clamp(5, 20);
        ui.allocate_ui(Vec2::new(ui.available_width(), hist_h), |ui| {
            self.dib_history_panel(ui, now, rpp);
        });
        ui.add_space(6.0);
        self.dib_recent_line(ui, now);
    }

    fn dib_left(&mut self, ui: &mut egui::Ui, now: f64) {
        ui.add_space(8.0);
        self.dib_lcd(ui, 92.0);
        Self::dib_section(ui, crate::brand::tr("Mode", "Modo"));
        self.dib_mode_buttons(ui, true);
        Self::dib_section(ui, crate::brand::tr("Meter", "Medidor"));
        self.dib_meter_section(ui);
        ui.add_space(8.0);
        ui.separator();
        if self.metermode == MeterMode::Temp {
            self.cal_tools_list(ui, now);
        } else {
            self.dib_recent_jobs(ui, now);
        }
    }

    /// `auto_beside`: the Auto box sits right of Mark (left column) instead
    /// of under it.
    fn dib_mark_row(&mut self, ui: &mut egui::Ui, now: f64, auto_beside: bool) {
        let mut do_mark = false;
        ui.horizontal(|ui| {
            let w = (ui.available_width() - if auto_beside { 132.0 } else { 70.0 }) / 2.0;
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(crate::brand::tr(
                        "Line you are probing",
                        "Línea que estás midiendo",
                    ))
                    .size(10.5)
                    .color(DIM),
                );
                let r = ui.add(
                    egui::TextEdit::singleline(&mut self.dib.probe_line)
                        .hint_text("PP_VDD_MAIN")
                        .desired_width(w),
                );
                if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    do_mark = true;
                }
            });
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(crate::brand::tr("Note (optional)", "Nota (opcional)"))
                        .size(10.5)
                        .color(DIM),
                );
                let r = ui.add(
                    egui::TextEdit::singleline(&mut self.dib.note)
                        .hint_text(crate::brand::tr("short found", "corto encontrado"))
                        .desired_width(w),
                );
                if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    do_mark = true;
                }
            });
            ui.vertical(|ui| {
                ui.add_space(14.0);
                if ui
                    .add(
                        egui::Button::new(crate::brand::ink(
                            RichText::new(crate::brand::tr("Mark", "Marcar")).strong(),
                            true,
                        ))
                        .fill(BLUE_BTN)
                        .min_size(Vec2::new(56.0, 26.0)),
                    )
                    .on_hover_text(crate::brand::tr(
                        "Save this reading under the line (Enter in the boxes does the same)",
                        "Guardar esta lectura en la línea (Enter en las casillas hace lo mismo)",
                    ))
                    .clicked()
                {
                    do_mark = true;
                }
                if !auto_beside {
                    self.dib_auto_box(ui);
                }
            });
            if auto_beside {
                ui.vertical(|ui| {
                    ui.add_space(18.0);
                    self.dib_auto_box(ui);
                });
            }
        });
        if do_mark {
            self.dib_mark(now);
        }
    }

    fn dib_auto_box(&mut self, ui: &mut egui::Ui) {
        ui.checkbox(&mut self.job.auto_mark, RichText::new("Auto").size(11.0))
            .on_hover_text(crate::brand::tr(
                "Save a reading by itself once it holds steady (~1 s), with a sound. \
                 Lift the probes before the next point.",
                "Guarda la lectura sola cuando se queda estable (~1 s), con un sonido. \
                 Levanta las puntas antes del siguiente punto.",
            ));
    }

    /// Indexes of marks for the History list beside the graph.
    fn dib_hist_rows(&self) -> Vec<usize> {
        let label = self.dib_mode_label();
        let q = self.dib.hist_search.trim().to_lowercase();
        self.dib
            .marks
            .iter()
            .enumerate()
            .filter(|(_, m)| m.wo == self.job.wo)
            .filter(|(_, m)| self.dib.hist_all || m.mode == label)
            .filter(|(_, m)| {
                q.is_empty()
                    || [
                        &m.line,
                        &m.note,
                        &m.mode,
                        &m.display(),
                        &m.ts_raw,
                        &m.diode_type,
                    ]
                    .iter()
                    .any(|t| t.to_lowercase().contains(&q))
            })
            .map(|(i, _)| i)
            .collect()
    }

    /// The History list's rows, from the cache while nothing changed.
    fn dib_hist_cached(&mut self, label: &str, diode_table: bool) -> HistRows {
        let key: HistKey = (
            self.dib.marks_gen,
            self.job.wo.clone(),
            label.to_owned(),
            self.dib.hist_all,
            self.dib.hist_search.clone(),
            diode_table,
        );
        if let Some((k, rows)) = &self.dib.hist_cache
            && *k == key
        {
            return rows.clone();
        }
        let rows = self.dib_hist_rows();
        let drows: Vec<history::Disp> = if diode_table {
            history::pair_diode(&self.dib.marks, &rows)
                .into_iter()
                .map(history::Disp::Pair)
                .collect()
        } else if self.dib.hist_all {
            history::mixed_rows(&self.dib.marks, &rows)
        } else {
            rows.iter().map(|&i| history::Disp::One(i)).collect()
        };
        let out: HistRows = std::sync::Arc::new((rows, drows));
        self.dib.hist_cache = Some((key, out.clone()));
        out
    }

    fn dib_history_panel(&mut self, ui: &mut egui::Ui, now: f64, rows_per_page: usize) {
        let label = self.dib_mode_label();
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(crate::brand::tr("History", "Historial"))
                    .strong()
                    .size(14.0),
            );
            let w = ui.available_width() - 118.0;
            let r = ui.add(
                egui::TextEdit::singleline(&mut self.dib.hist_search)
                    .hint_text(crate::brand::tr("Search…", "Buscar…"))
                    .desired_width(w),
            );
            if r.changed() {
                self.dib.hist_page = 0;
            }
            // fixed [mode | All] switch
            let (fg, bg) = mode_colors(&label);
            let one = ui.add(
                egui::Button::new(
                    RichText::new(label.to_uppercase())
                        .size(10.5)
                        .strong()
                        .color(if self.dib.hist_all {
                            fg.gamma_multiply(0.5)
                        } else {
                            fg
                        }),
                )
                .fill(if self.dib.hist_all {
                    Color32::from_gray(30)
                } else {
                    bg
                })
                .min_size(Vec2::new(64.0, 24.0)),
            );
            if one
                .on_hover_text(crate::brand::tr(
                    "Show only the mode you're on",
                    "Mostrar solo el modo actual",
                ))
                .clicked()
            {
                self.dib.hist_all = false;
                self.dib.hist_page = 0;
            }
            let all = ui.add(
                egui::Button::new(crate::brand::tr("All", "Todo"))
                    .selected(self.dib.hist_all)
                    .min_size(Vec2::new(40.0, 24.0)),
            );
            if all
                .on_hover_text(crate::brand::tr(
                    "Show every mode",
                    "Mostrar todos los modos",
                ))
                .clicked()
            {
                self.dib.hist_all = true;
                self.dib.hist_page = 0;
            }
        });
        ui.add_space(4.0);
        let diode_table = label == "Diode" && !self.dib.hist_all;
        let cached = self.dib_hist_cached(&label, diode_table);
        let avail_h = (ui.available_height() - 52.0).max(30.0 + 2.0 * 34.0);
        let header_h = 30.0;
        // fewer rows when there isn't room for readable ones (small screens, mini window)
        let rows_per_page =
            rows_per_page.min(((avail_h - header_h) / 36.0).floor().max(2.0) as usize);
        let row_h = (avail_h - header_h) / rows_per_page as f32;

        type DRow = history::Disp;
        let drows = &cached.1;
        let pages = drows.len().div_ceil(rows_per_page).max(1);
        self.dib.hist_page = self.dib.hist_page.min(pages - 1);
        let start = self.dib.hist_page * rows_per_page;
        let page_rows: Vec<&DRow> = drows.iter().skip(start).take(rows_per_page).collect();

        let mut rename_req: Option<(Vec<(String, String)>, String)> = None;
        let mut copy_req: Option<String> = None;
        let mut set_dtype: Option<bool> = None;
        let mut edit_req: Option<Vec<usize>> = None;
        egui::Frame::new()
            .stroke(Stroke::new(1.0, Color32::from_gray(45)))
            .corner_radius(CornerRadius::same(4))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.set_width(ui.available_width());
                let w = ui.available_width();
                // header
                let (hr, _) = ui.allocate_exact_size(Vec2::new(w, header_h), Sense::hover());
                ui.painter()
                    .rect_filled(hr, 0.0, Color32::from_rgb(0x14, 0x14, 0x14));
                let hfont = FontId::proportional(11.5);
                if diode_table {
                    let c1 = egui::Rect::from_min_max(
                        egui::pos2(hr.right() - 220.0, hr.top()),
                        egui::pos2(hr.right() - 110.0, hr.bottom()),
                    );
                    let c2 =
                        egui::Rect::from_min_max(egui::pos2(hr.right() - 110.0, hr.top()), hr.max);
                    ui.painter().text(
                        egui::pos2(hr.left() + 12.0, hr.center().y),
                        egui::Align2::LEFT_CENTER,
                        crate::brand::tr("Line", "Línea"),
                        hfont.clone(),
                        DIM,
                    );
                    for (rect, name, direct) in [
                        (c1, crate::brand::tr("Indirect", "Indirecto"), false),
                        (c2, crate::brand::tr("Direct", "Directo"), true),
                    ] {
                        let on = self.job.diode_direct == direct;
                        let resp = ui
                            .interact(rect, ui.id().with(("dh", name)), Sense::click())
                            .on_hover_text(if direct {
                                crate::brand::tr(
                                    "Measure direct: black probe on ground, red on the point",
                                    "Medición directa: punta negra a tierra, roja en el punto",
                                )
                            } else {
                                crate::brand::tr(
                                    "Measure indirect: red probe on ground, black on the point",
                                    "Medición indirecta: punta roja a tierra, negra en el punto",
                                )
                            });
                        ui.painter().rect_filled(
                            rect,
                            0.0,
                            if on {
                                Color32::from_rgb(0x0b, 0x34, 0x48)
                            } else {
                                Color32::from_gray(27)
                            },
                        );
                        if on {
                            ui.painter().line_segment(
                                [rect.left_bottom(), rect.right_bottom()],
                                Stroke::new(2.0, CYAN),
                            );
                        }
                        ui.painter().text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            name,
                            FontId::proportional(12.5),
                            if on { Color32::WHITE } else { DIM },
                        );
                        if resp.clicked() {
                            set_dtype = Some(direct);
                        }
                    }
                } else {
                    let mut x = hr.left() + 12.0;
                    if self.dib.hist_all {
                        ui.painter().text(
                            egui::pos2(x, hr.center().y),
                            egui::Align2::LEFT_CENTER,
                            crate::brand::tr("Mode", "Modo"),
                            hfont.clone(),
                            DIM,
                        );
                        x += 64.0;
                    }
                    ui.painter().text(
                        egui::pos2(x, hr.center().y),
                        egui::Align2::LEFT_CENTER,
                        crate::brand::tr("Line", "Línea"),
                        hfont.clone(),
                        DIM,
                    );
                    ui.painter().text(
                        egui::pos2(hr.right() - 12.0, hr.center().y),
                        egui::Align2::RIGHT_CENTER,
                        crate::brand::tr("Value", "Valor"),
                        hfont.clone(),
                        DIM,
                    );
                }
                // rows
                for k in 0..rows_per_page {
                    let (rr, rresp) = ui.allocate_exact_size(Vec2::new(w, row_h), Sense::click());
                    ui.painter().line_segment(
                        [rr.left_top(), rr.right_top()],
                        Stroke::new(1.0, Color32::from_gray(36)),
                    );
                    let Some(dr) = page_rows.get(k) else {
                        if k == 0 && page_rows.is_empty() {
                            let msg = if self.dib.hist_search.trim().is_empty() {
                                crate::brand::tr(
                                    "No readings yet · press Mark to save one",
                                    "Aún no hay lecturas · pulsa Marcar para guardar una",
                                )
                                .to_owned()
                            } else {
                                crate::trf!(
                                    "No readings match “{}”",
                                    "Ninguna lectura coincide con “{}”",
                                    self.dib.hist_search.trim()
                                )
                            };
                            ui.painter().text(
                                rr.center(),
                                egui::Align2::CENTER_CENTER,
                                msg,
                                FontId::monospace(12.0),
                                Color32::from_gray(90),
                            );
                        }
                        continue;
                    };
                    let (first, idxs, label_m): (usize, Vec<usize>, String) = match dr {
                        DRow::One(i) => (*i, vec![*i], self.dib.marks[*i].mode.clone()),
                        DRow::Pair(p) => {
                            let ids: Vec<usize> =
                                [p.ind, p.dir].iter().flatten().copied().collect();
                            (ids[0], ids, "Diode".to_owned())
                        }
                    };
                    let m = self.dib.marks[first].clone();
                    let (fg, _) = mode_colors(&label_m);
                    ui.painter().rect_filled(
                        egui::Rect::from_min_size(rr.min, Vec2::new(3.0, rr.height())),
                        0.0,
                        fg,
                    );
                    let mut x = rr.left() + 12.0;
                    if self.dib.hist_all {
                        let pr = egui::Rect::from_min_size(
                            egui::pos2(x, rr.center().y - 8.0),
                            Vec2::new(52.0, 16.0),
                        );
                        let (pfg, pbg) = mode_colors(&label_m);
                        ui.painter().rect_filled(pr, 3.0, pbg);
                        let tag = match dr {
                            DRow::Pair(p) if p.ind.is_some() && p.dir.is_some() => {
                                crate::brand::tr("DIODE", "DIODO").to_owned()
                            }
                            DRow::Pair(p) if p.dir.is_some() => "D·DIR".to_owned(),
                            DRow::Pair(_) => "D·IND".to_owned(),
                            _ => label_m.to_uppercase(),
                        };
                        ui.painter().text(
                            pr.center(),
                            egui::Align2::CENTER_CENTER,
                            tag,
                            FontId::proportional(9.5),
                            pfg,
                        );
                        x += 64.0;
                    }
                    // line name + time
                    let name_rect = egui::Rect::from_min_max(
                        egui::pos2(x, rr.top()),
                        egui::pos2(
                            rr.right() - if diode_table { 226.0 } else { 150.0 },
                            rr.bottom(),
                        ),
                    );
                    let renaming = self
                        .dib
                        .rename
                        .as_ref()
                        .is_some_and(|r| r.0 == mark_keys(&self.dib.marks, &idxs));
                    if renaming {
                        let mut child = ui.new_child(
                            egui::UiBuilder::new().max_rect(name_rect.shrink2(Vec2::new(0.0, 4.0))),
                        );
                        let (_, text, first_frame) = self.dib.rename.as_mut().unwrap();
                        let r = child.add(
                            egui::TextEdit::singleline(text)
                                .hint_text(crate::brand::tr("line name…", "nombre de línea…"))
                                .desired_width(name_rect.width() - 8.0),
                        );
                        if *first_frame {
                            r.request_focus();
                            *first_frame = false;
                        }
                        let (enter, esc) = child
                            .input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
                        if esc {
                            self.dib.rename = None;
                        } else if r.lost_focus() || enter {
                            rename_req = self.dib.rename.take().map(|r| (r.0, r.1));
                        }
                    } else {
                        let line_txt = if m.line.is_empty() {
                            crate::brand::tr("+ add line", "+ agregar línea").to_owned()
                        } else {
                            m.line.replace('\n', " · ")
                        };
                        let col = if m.line.is_empty() {
                            Color32::from_gray(100)
                        } else {
                            Color32::from_gray(235)
                        };
                        let size_name = (row_h * 0.30).clamp(12.0, 15.0);
                        // one line, cut with … when it doesn't fit (a wrapped
                        // name ran into the next row in the narrow column)
                        let mut job = egui::text::LayoutJob::simple(
                            line_txt,
                            FontId::proportional(size_name),
                            col,
                            name_rect.width(),
                        );
                        job.wrap = egui::text::TextWrapping {
                            max_width: name_rect.width(),
                            max_rows: 1,
                            break_anywhere: true,
                            overflow_character: Some('…'),
                        };
                        let g = ui.painter().layout_job(job);
                        let ty = rr.center().y - (g.size().y + 12.0) / 2.0;
                        ui.painter().galley(egui::pos2(x, ty), g.clone(), col);
                        let when =
                            m.ts.map(|t| {
                                if self.dib.hist_all {
                                    t.format("%a, %b %-d · %-I:%M %p").to_string()
                                } else {
                                    t.format("%-I:%M %p").to_string()
                                }
                            })
                            .unwrap_or_default();
                        let tags: String = [
                            (
                                idxs.iter().any(|&j| self.dib.marks[j].unsaved),
                                crate::brand::tr(" · unsaved", " · sin guardar"),
                            ),
                            (
                                idxs.iter().any(|&j| !self.dib.marks[j].edited.is_empty()),
                                crate::brand::tr(" · edited", " · editada"),
                            ),
                        ]
                        .iter()
                        .filter(|(on, _)| *on)
                        .map(|(_, t)| *t)
                        .collect();
                        let when = format!("{when}{tags}");
                        // kept inside the name area (it ran over the values)
                        ui.painter().with_clip_rect(name_rect).text(
                            egui::pos2(x, ty + g.size().y + 1.0),
                            egui::Align2::LEFT_TOP,
                            when,
                            FontId::monospace(10.5),
                            Color32::from_gray(110),
                        );
                        let hit =
                            egui::Rect::from_min_size(egui::pos2(x, ty), g.size()).expand(3.0);
                        let on_name = rresp.hover_pos().is_some_and(|p| hit.contains(p));
                        if on_name {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            ui.painter().line_segment(
                                [
                                    hit.left_bottom() - Vec2::new(-3.0, 3.0),
                                    egui::pos2(hit.right() - 3.0, hit.bottom() - 3.0),
                                ],
                                Stroke::new(1.0, Color32::from_gray(120)),
                            );
                        }
                        if on_name
                            && (rresp.double_clicked()
                                || (rresp.clicked()
                                    && (m.line.is_empty() || ui.input(|i| i.modifiers.shift))))
                        {
                            self.dib.rename =
                                Some((mark_keys(&self.dib.marks, &idxs), m.line.clone(), true));
                            copy_req = None;
                        } else if on_name && rresp.clicked() && !m.line.is_empty() {
                            copy_req = Some(m.line.clone());
                        }
                    }
                    // values
                    let vfont = FontId::monospace((row_h * 0.36).clamp(13.0, 17.0));
                    match dr {
                        DRow::Pair(p) => {
                            let cell =
                                |ui: &mut egui::Ui, i: Option<usize>, right: f32, active: bool| {
                                    let r = egui::Rect::from_min_max(
                                        egui::pos2(right - 110.0, rr.top() + 1.0),
                                        egui::pos2(right, rr.bottom()),
                                    );
                                    if active && diode_table {
                                        ui.painter().rect_filled(
                                            r,
                                            0.0,
                                            Color32::from_rgba_unmultiplied(11, 52, 72, 90),
                                        );
                                    }
                                    let (t, c) = match i {
                                        Some(i) => {
                                            let mk = &self.dib.marks[i];
                                            let c = if mk.is_short() {
                                                RED
                                            } else if mk.is_ol() {
                                                DIM
                                            } else {
                                                Color32::WHITE
                                            };
                                            (
                                                format!(
                                                    "{}{}",
                                                    mk.display(),
                                                    if mk.is_short() { " ⚠" } else { "" }
                                                ),
                                                c,
                                            )
                                        }
                                        None => ("—".to_owned(), Color32::from_gray(80)),
                                    };
                                    ui.painter().text(
                                        egui::pos2(right - 10.0, rr.center().y),
                                        egui::Align2::RIGHT_CENTER,
                                        t,
                                        vfont.clone(),
                                        c,
                                    );
                                };
                            if diode_table {
                                cell(ui, p.ind, rr.right() - 110.0, !self.job.diode_direct);
                                cell(ui, p.dir, rr.right(), self.job.diode_direct);
                            } else {
                                let f = |i: Option<usize>| {
                                    i.map(|i| {
                                        let m = &self.dib.marks[i];
                                        if m.is_ol() {
                                            "OL".to_owned()
                                        } else {
                                            format!("{:.0}", m.value * 1000.0)
                                        }
                                    })
                                    .unwrap_or("—".into())
                                };
                                // Two short lines (IND over DIR) so the text never runs
                                // into the line name and time on the left.
                                for (k, (tag, v)) in [("IND", f(p.ind)), ("DIR", f(p.dir))]
                                    .into_iter()
                                    .enumerate()
                                {
                                    ui.painter().text(
                                        egui::pos2(
                                            rr.right() - 10.0,
                                            rr.center().y + if k == 0 { -8.0 } else { 8.0 },
                                        ),
                                        egui::Align2::RIGHT_CENTER,
                                        format!("{tag} {v} mV"),
                                        FontId::monospace(12.0),
                                        Color32::WHITE,
                                    );
                                }
                            }
                        }
                        DRow::One(i) => {
                            let mk = &self.dib.marks[*i];
                            let c = if mk.is_short() {
                                RED
                            } else if mk.is_ol() || mk.display() == "OPEN" {
                                DIM
                            } else {
                                Color32::WHITE
                            };
                            ui.painter().text(
                                egui::pos2(rr.right() - 10.0, rr.center().y),
                                egui::Align2::RIGHT_CENTER,
                                mk.display(),
                                vfont.clone(),
                                c,
                            );
                        }
                    }
                    // ✎ = edit or delete this reading
                    let pen = egui::Rect::from_center_size(
                        egui::pos2(
                            rr.right() - if diode_table { 216.0 } else { 142.0 },
                            rr.center().y,
                        ),
                        Vec2::new(18.0, 22.0),
                    );
                    let pr = ui
                        .interact(pen, ui.id().with(("pen", k)), Sense::click())
                        .on_hover_text(crate::brand::tr(
                            "Edit or delete this reading",
                            "Editar o borrar esta lectura",
                        ));
                    // shown while the pointer is on the row (it would cover long times)
                    if rresp.hovered() || pr.hovered() {
                        ui.painter()
                            .rect_filled(pen.expand(2.0), 4.0, Color32::from_gray(40));
                        ui.painter().text(
                            pen.center(),
                            egui::Align2::CENTER_CENTER,
                            "✏",
                            FontId::proportional(14.0),
                            if pr.hovered() {
                                Color32::WHITE
                            } else {
                                Color32::from_gray(150)
                            },
                        );
                    }
                    if pr.clicked() {
                        edit_req = Some(idxs.clone());
                    }
                    // hover card
                    let over_name = rresp.hover_pos().is_some_and(|p| {
                        p.x < rr.right() - if diode_table { 226.0 } else { 150.0 }
                    });
                    if rresp.hovered() && !over_name && !pr.hovered() && self.dib.rename.is_none() {
                        rresp.on_hover_ui_at_pointer(|ui| {
                            for &i in &idxs {
                                let mk = &self.dib.marks[i];
                                ui.horizontal(|ui| {
                                    pill(ui, &mk.mode);
                                    if mk.is_diode() {
                                        ui.label(RichText::new(&mk.diode_type).small());
                                    }
                                });
                                ui.label(
                                    RichText::new(if mk.line.is_empty() {
                                        crate::brand::tr("(no line name)", "(sin nombre de línea)")
                                    } else {
                                        &mk.line
                                    })
                                    .strong(),
                                );
                                ui.label(RichText::new(mk.display()).monospace().size(20.0));
                                if !mk.note.is_empty() {
                                    ui.label(
                                        RichText::new(crate::trf!("Note: {}", "Nota: {}", mk.note))
                                            .color(YELLOW),
                                    );
                                }
                                ui.label(
                                    RichText::new(format!("{} · {}", mk.wo, mk.device))
                                        .small()
                                        .color(DIM),
                                );
                                ui.label(
                                    RichText::new(
                                        mk.ts
                                            .map(|t| {
                                                t.format("%a, %b %-d, %-I:%M:%S %p").to_string()
                                            })
                                            .unwrap_or_default(),
                                    )
                                    .small()
                                    .color(DIM),
                                );
                                ui.separator();
                            }
                        });
                    }
                }
            });
        // pager
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui
                .button(crate::brand::tr("Open history", "Abrir historial"))
                .on_hover_text(crate::brand::tr(
                    "All jobs, filters, export to Excel",
                    "Todos los trabajos, filtros, exportar a Excel",
                ))
                .clicked()
            {
                self.dib.hw.open = true;
                self.dib.hw.job = self.job.wo.clone();
                self.dib.hw.mode = if self.dib.hist_all {
                    String::new()
                } else {
                    label.clone()
                };
                self.dib.hw.page = 0;
                self.dib_reload_marks();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add_enabled(self.dib.hist_page + 1 < pages, egui::Button::new("›"))
                    .clicked()
                {
                    self.dib.hist_page += 1;
                }
                // narrow column: "page / pages" instead of page buttons, so
                // they never run over "Open history"
                let narrow = ui.available_width() < 300.0;
                if narrow {
                    ui.label(
                        RichText::new(format!("{} / {}", self.dib.hist_page + 1, pages)).color(DIM),
                    );
                }
                for p in (0..pages).rev() {
                    if narrow {
                        break;
                    }
                    if pages > 7
                        && p != 0
                        && p != pages - 1
                        && (p as i64 - self.dib.hist_page as i64).abs() > 1
                    {
                        continue;
                    }
                    if ui
                        .add(
                            egui::Button::new(format!("{}", p + 1))
                                .selected(p == self.dib.hist_page),
                        )
                        .clicked()
                    {
                        self.dib.hist_page = p;
                    }
                }
                if ui
                    .add_enabled(self.dib.hist_page > 0, egui::Button::new("‹"))
                    .clicked()
                {
                    self.dib.hist_page -= 1;
                }
                ui.label(RichText::new(format!("{}", drows.len())).small().color(DIM));
            });
        });
        if let Some(d) = set_dtype {
            self.job.diode_direct = d;
            self.dib_toast(
                if d {
                    crate::brand::tr(
                        "Diode direct · black probe on ground",
                        "Diodo directo · punta negra a tierra",
                    )
                } else {
                    crate::brand::tr(
                        "Diode indirect · red probe on ground",
                        "Diodo indirecto · punta roja a tierra",
                    )
                },
                now,
            );
        }
        if let Some(t) = copy_req {
            ui.ctx().copy_text(t.clone());
            self.dib_toast(crate::trf!("Copied “{t}”", "Copiado “{t}”"), now);
        }
        if let Some(ids) = edit_req {
            self.dib_open_edit(&ids);
        }
        if let Some((ids, text)) = rename_req {
            self.dib_rename(&ids, text.trim(), now);
        }
    }

    /// Rename the line of these marks (in memory and in their files).
    pub(super) fn dib_rename(&mut self, keys: &[(String, String)], text: &str, now: f64) {
        self.dib.marks_gen += 1;
        let mut by_file: Vec<(std::path::PathBuf, Vec<String>)> = Vec::new();
        for (ts, wo) in keys {
            let Some(m) = self
                .dib
                .marks
                .iter_mut()
                .find(|m| &m.ts_raw == ts && &m.wo == wo)
            else {
                continue; // gone meanwhile (reloaded)
            };
            m.line = text.to_owned();
            if m.unsaved {
                continue; // on screen only
            }
            match by_file.iter_mut().find(|(f, _)| *f == m.file) {
                Some((_, v)) => v.push(m.ts_raw.clone()),
                None => by_file.push((m.file.clone(), vec![m.ts_raw.clone()])),
            }
        }
        // The file being recorded is changed in memory (saved in the
        // background); other files are rewritten on a background thread, so
        // a big day file never pauses the screen.
        let mut ok = true;
        let mut later: Vec<(std::path::PathBuf, Vec<String>)> = Vec::new();
        for (f, ts) in by_file {
            let twin = file_twin(&f);
            let mut in_memory = None;
            for p in [Some(f.clone()), twin.clone()].into_iter().flatten() {
                let ts2 = ts.clone();
                let name = text.to_owned();
                if let Some(n) = self.job_ui.recorder.edit_open(&p, move |rows| {
                    let mut n = 0;
                    for r in rows.iter_mut() {
                        if r.kind == "mark" && ts2.iter().any(|t| t == &r.ts_raw) {
                            r.line = name.clone();
                            n += 1;
                        }
                    }
                    n
                }) {
                    in_memory = Some(n);
                    break;
                }
            }
            match in_memory {
                Some(0) => ok = false,
                Some(_) => {}
                None if !f.exists() && !twin.as_ref().is_some_and(|t| t.exists()) => {
                    // mark not saved to a file (no job): renamed in memory only
                }
                None => later.push((f, ts)),
            }
        }
        if !later.is_empty() {
            let paths: Vec<std::path::PathBuf> = later
                .iter()
                .flat_map(|(f, _)| [Some(f.clone()), file_twin(f)])
                .flatten()
                .collect();
            let name = text.to_owned();
            let err = self.dib.rewrite_err.clone();
            self.job_ui.recorder.rewrite_background(&paths, move || {
                for (f, ts) in later {
                    let n: usize = [Some(f.clone()), file_twin(&f)]
                        .into_iter()
                        .flatten()
                        .filter(|p| p.is_file())
                        .map(|p| history::rename_line(&p, &ts, &name).unwrap_or(0))
                        .sum();
                    if n == 0 {
                        *err.lock().unwrap_or_else(|e| e.into_inner()) = Some(
                            crate::brand::tr(
                                "⚠ Could not rename in the file",
                                "⚠ No se pudo renombrar en el archivo",
                            )
                            .to_owned(),
                        );
                    }
                }
            });
        }
        if !ok {
            // Show what the files really hold, not the unsaved new name.
            self.dib_reload_marks();
        }
        self.dib_toast(
            if !ok {
                crate::brand::tr(
                    "⚠ Could not rename in the file",
                    "⚠ No se pudo renombrar en el archivo",
                )
                .to_owned()
            } else if text.is_empty() {
                crate::brand::tr("Line name removed", "Nombre de línea borrado").to_owned()
            } else {
                crate::trf!("Renamed to {text}", "Renombrado a {text}")
            },
            now,
        );
    }

    fn dib_right(&mut self, ui: &mut egui::Ui, now: f64) {
        ui.add_space(8.0);
        if self.metermode == MeterMode::Temp {
            // scrolls on short screens so Save calibration stays reachable
            egui::ScrollArea::vertical()
                .id_salt("cal_panel_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| self.cal_panel(ui, now));
            return;
        }
        self.dib_mark_row(ui, now, false);
        ui.add_space(6.0);
        let rpp = self.job.rows_per_page.clamp(5, 20);
        self.dib_history_panel(ui, now, rpp);
    }

    /// `bare`: no Graph/Histogram tabs and no toolbar (mini window on a short screen).
    fn dib_center(&mut self, ui: &mut egui::Ui, now: f64, compact: bool, bare: bool) {
        let label = self.dib_mode_label();
        if !compact {
            ui.add_space(8.0);
        }
        if bare {
            self.dib.tab_hist = false;
        } else {
            ui.horizontal(|ui| {
                if ui
                    .add(
                        egui::Button::new(crate::brand::tr("Graph", "Gráfica"))
                            .selected(!self.dib.tab_hist),
                    )
                    .clicked()
                {
                    self.dib.tab_hist = false;
                }
                if ui
                    .add(
                        egui::Button::new(crate::brand::tr("Histogram", "Histograma"))
                            .selected(self.dib.tab_hist),
                    )
                    .clicked()
                {
                    self.dib.tab_hist = true;
                }
            });
        }
        if self.dib.tab_hist {
            super::graph::show_histogram(
                ui,
                &mut self.hist_values,
                self.curr_meas,
                self.metermode,
                &mut self.graph_config,
                self.hist_bar_color,
                &mut self.hist_collect_active,
                &mut self.hist_collect_interval_ms,
                &mut self.hist_mem_depth,
                self.hist_mem_depth_max,
            );
            return;
        }
        if !bare {
            self.dib.graph.toolbar(ui, &label, self.curr_meas, now);
        }
        let target = if self.metermode == MeterMode::Temp {
            self.cal_target()
        } else {
            None
        };
        let narrow = ui.available_width() < 620.0;
        let bottom = if compact {
            30.0
        } else if narrow {
            104.0
        } else {
            70.0
        };
        let h = (ui.available_height() - bottom).max(if compact { 60.0 } else { 120.0 });
        let hint = crate::brand::tr(
            "Drag = measure · scroll = zoom · Shift+scroll or drag the time labels = go back · double-click = Live",
            "Arrastrar = medir · rueda = zoom · Shift+rueda o arrastrar las horas = retroceder · doble clic = En vivo",
        );
        let mut stats = None;
        ui.allocate_ui(Vec2::new(ui.available_width(), h), |ui| {
            stats = self
                .dib
                .graph
                .show(ui, &self.dib.trace, &label, now, target);
        })
        .response
        .on_hover_text(hint);
        if let Some(r) = self.dib.graph.want_png.take() {
            if r != egui::Rect::NOTHING {
                self.dib.png_rect = Some(r);
                ui.ctx()
                    .send_viewport_cmd(
                        egui::ViewportCommand::Screenshot(egui::UserData::default()),
                    );
            } else {
                self.dib.graph.want_png = Some(r);
            }
        }
        ui.horizontal(|ui| {
            let (u, k) = super::dib_graph::axis_unit(
                &label,
                stats.map(|s| s.0).unwrap_or(0.0),
                stats.map(|s| s.2).unwrap_or(0.0),
            );
            let f = |v: f64| super::dib_graph::fmt_val(v * k, u);
            for (n, v) in [
                (crate::brand::tr("min", "mín"), stats.map(|s| s.0)),
                (crate::brand::tr("avg", "prom"), stats.map(|s| s.1)),
                (crate::brand::tr("max", "máx"), stats.map(|s| s.2)),
            ] {
                ui.label(
                    RichText::new(format!("{n} {}", v.map(f).unwrap_or("-".into())))
                        .monospace()
                        .size(13.0)
                        .color(Color32::from_gray(200)),
                );
                ui.add_space(8.0);
            }
        });
        if compact {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(crate::brand::tr("Update interval", "Intervalo"))
                    .small()
                    .color(DIM),
            );
            let mut ms = self.graph_update_interval_ms as f64;
            if ui
                .add(
                    egui::Slider::new(&mut ms, 20.0..=1000.0)
                        .suffix(" ms")
                        .step_by(10.0),
                )
                .changed()
            {
                self.graph_update_interval_ms = ms as u64;
            }
            // (in a wrapping row available_width() is the whole row)
            if ui.max_rect().right() - ui.cursor().left() < 210.0 {
                ui.end_row(); // narrow: the memory choice goes on its own line
            } else {
                ui.add_space(12.0);
            }
            ui.label(
                RichText::new(crate::brand::tr("Keep in memory", "Guardar en memoria"))
                    .small()
                    .color(DIM),
            );
            egui::ComboBox::from_id_salt("keep_mem")
                .selected_text(match self.job.keep_secs {
                    600 => "10 min",
                    3600 => crate::brand::tr("1 hour", "1 hora"),
                    _ => crate::brand::tr("8 hours", "8 horas"),
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.job.keep_secs, 600, "10 min");
                    ui.selectable_value(
                        &mut self.job.keep_secs,
                        3600,
                        crate::brand::tr("1 hour", "1 hora"),
                    );
                    ui.selectable_value(
                        &mut self.job.keep_secs,
                        28_800,
                        crate::brand::tr("8 hours", "8 horas"),
                    );
                });
        });
    }

    /// Save the graph image after a screenshot comes back.
    pub(super) fn dib_handle_screenshot(&mut self, ctx: &egui::Context, now: f64) {
        let Some(rect) = self.dib.png_rect else {
            return;
        };
        let shot = ctx.input(|i| {
            i.raw.events.iter().find_map(|e| {
                if let egui::Event::Screenshot { image, .. } = e {
                    Some(image.clone())
                } else {
                    None
                }
            })
        });
        let Some(img) = shot else { return };
        self.dib.png_rect = None;
        let ppp = ctx.pixels_per_point();
        // The window may have resized since the click: keep the crop inside the
        // screenshot, or the copy would read past the image and close the app.
        let full = egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(img.size[0] as f32 / ppp, img.size[1] as f32 / ppp),
        );
        let rect = rect.intersect(full);
        if !rect.is_positive() || rect.width() * ppp < 1.0 || rect.height() * ppp < 1.0 {
            self.dib_toast(
                crate::brand::tr(
                    "⚠ Graph not saved – try again",
                    "⚠ Gráfica no guardada – inténtalo de nuevo",
                ),
                now,
            );
            return;
        }
        let region = img.region(&rect, Some(ppp));
        let (w, h) = (region.size[0] as u32, region.size[1] as u32);
        let bytes: Vec<u8> = region.pixels.iter().flat_map(|c| c.to_array()).collect();
        let name = format!(
            "{}_graph_{}.png",
            if self.job.wo.is_empty() {
                "NO-WO".to_owned()
            } else {
                job::file_part(&self.job.wo)
            },
            chrono::Local::now().format("%Y-%m-%d_%H%M%S")
        );
        let path = self.job.folder_path().join(name);
        let _ = std::fs::create_dir_all(self.job.folder_path());
        let res = image::RgbaImage::from_raw(w, h, bytes).map(|im| im.save(&path));
        match res {
            Some(Ok(())) => self.dib_toast(
                crate::trf!("Graph saved · {}", "Gráfica guardada · {}", path.display()),
                now,
            ),
            _ => self.dib_toast(
                crate::brand::tr(
                    "⚠ Could not save the graph image",
                    "⚠ No se pudo guardar la imagen de la gráfica",
                ),
                now,
            ),
        }
    }

    /// Global hotkeys: keep them registered and run the ones pressed.
    fn dib_hotkeys(&mut self, ctx: &egui::Context, now: f64) {
        if let Some(p) = super::hotkeys::sync(ctx, self.job.hotkeys_on, &self.job.hotkeys) {
            self.dib.hk_problems = p;
        }
        for action in super::hotkeys::take_pressed() {
            if let Some(m) = super::hotkeys::mode_for(&action) {
                if !self.is_read_only() && self.metermode != m {
                    self.set_mode(m);
                }
            } else if action == "reset" {
                self.dib.trace.clear();
                self.dib.graph.live = true;
                self.dib.graph.measure = None;
                self.dib_toast(crate::brand::tr("Graph reset", "Gráfica reiniciada"), now);
            } else if action == "rec" {
                self.job.rec_on = !self.job.rec_on;
                self.job_ui.rec_since = None;
                self.dib_toast(
                    if self.job.rec_on {
                        crate::brand::tr("Recording", "Grabando")
                    } else {
                        crate::brand::tr("Recording stopped", "Grabación detenida")
                    },
                    now,
                );
            }
        }
    }

    /// Bottom bar: Settings, version, file.
    fn dib_footer(&mut self, ui: &mut egui::Ui, now: f64) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui
                .button(crate::brand::tr("⚙ Settings", "⚙ Ajustes"))
                .on_hover_text(crate::brand::tr("Settings (Ctrl+,)", "Ajustes (Ctrl+,)"))
                .clicked()
            {
                self.dib.settings_open = !self.dib.settings_open;
            }
            ui.add(
                egui::Image::new(crate::brand::SMALL_ICON)
                    .fit_to_exact_size(egui::vec2(16.0, 16.0)),
            );
            ui.label(
                RichText::new(format!(
                    "{} v{} · {}",
                    crate::profile::APP_NAME,
                    super::VERSION,
                    crate::profile::APP_BYLINE
                ))
                .small()
                .color(Color32::from_gray(110)),
            );
            if let Some(e) = self.dib.net_err.lock().unwrap().take() {
                self.dib.toast_pending = Some(e);
            }
            let rewrite_err = self.dib.rewrite_err.lock().unwrap().take();
            if let Some(e) = rewrite_err {
                // show what the files really hold
                self.dib_reload_marks();
                self.dib.toast_pending = Some(e);
            }
            if let Some(msg) = self.dib.toast_pending.take() {
                self.dib.toast = Some((msg, now + 8.0));
            }
            let mut toast_shown = false;
            if let Some((msg, until)) = &self.dib.toast {
                if now < *until {
                    ui.add_space(20.0);
                    ui.label(RichText::new(msg.clone()).color(Color32::WHITE));
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(300));
                    toast_shown = true;
                } else {
                    self.dib.toast = None;
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                // While a message shows, hide the file path so the two don't overlap.
                if toast_shown {
                    return;
                }
                let txt = if self.metermode == MeterMode::Temp && self.cal_tool().is_none() {
                    crate::brand::tr("Pick or add a tool to start recording", "Elige o agrega una herramienta para empezar a grabar").to_owned()
                } else if !self.job_saves() {
                    crate::brand::tr("Not saving – start a work order or Misc job to keep readings", "Sin guardar – inicia una orden de trabajo o un trabajo varios para conservar las lecturas").to_owned()
                } else {
                    crate::trf!(
"Saving to {}", "Guardando en {}", self.job_csv_path().display())
                };
                let r = ui
                    .add(
                        egui::Label::new(RichText::new(txt).small().color(Color32::from_gray(140)))
                            .truncate()
                            .sense(Sense::click()),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(crate::brand::tr("Open the folder", "Abrir la carpeta"));
                if r.hovered() {
                    ui.painter().line_segment(
                        [r.rect.left_bottom(), r.rect.right_bottom()],
                        Stroke::new(1.0, Color32::from_gray(140)),
                    );
                }
                if r.clicked() {
                    let file = self.job_csv_path();
                    show_in_folder(&file, &self.job.folder_path());
                }
            });
        });
        ui.add_space(4.0);
    }

    /// The whole Dibary screen (called instead of the classic one).
    /// Window closing (any view, including the power-supply view): finish the
    /// job, mark a clean exit, and let the meter go (SYST:LOC / *RST) so its
    /// front panel isn't left locked.
    pub(super) fn app_close_requested(&mut self, ctx: &egui::Context) {
        if self.dib.closing.is_none() {
            // Release the meter first, so COM port is free right away for
            // the next start (it auto-connects).
            if self.connection_state == super::ConnectionState::Connected {
                self.disconnect();
                // Give the meter task a moment to send the release commands.
                std::thread::sleep(std::time::Duration::from_millis(300));
            }
            if self.dib.win_dirty.take().is_some() {
                crate::winpos::save(&self.dib.win);
            }
            self.job.clean_exit = true;
            self.job_on_close();
            let _ = std::fs::remove_file(self.dib_marker());
            self.dib.closing = Some(std::time::Instant::now());
        }
        // Saves, the report and a network copy still running: keep the window
        // open (and responsive) until they finish; app_close_tick closes it.
        if self.app_close_busy() && (!self.app_close_overdue() || self.job_ui.recorder.busy()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.dib.toast_pending = Some(
                crate::brand::tr("Saving before closing…", "Guardando antes de cerrar…").into(),
            );
        }
    }

    fn app_close_busy(&self) -> bool {
        !self.dib.reports.is_empty()
            || self.job_ui.recorder.busy()
            || self.dib.net_threads.iter().any(|h| !h.is_finished())
    }

    /// Never hold the window longer than this (a network copy to a missing
    /// server can hang).
    fn app_close_overdue(&self) -> bool {
        self.dib
            .closing
            .is_some_and(|t| t.elapsed() > std::time::Duration::from_secs(20))
    }

    /// Every frame: once the saves started by closing are done, close.
    pub(super) fn app_close_tick(&mut self, ctx: &egui::Context, now: f64) {
        self.job_poll_reports(now);
        if self.dib.closing.is_none() {
            return;
        }
        // something written while waiting (a Mark) is saved too
        if self.job_ui.recorder.is_open() {
            self.job_ui.recorder.close_background();
        }
        // the readings themselves are always waited for: only a report or a
        // network copy that hangs is given up after the time limit
        let saving = self.job_ui.recorder.busy();
        if !self.app_close_busy() || (self.app_close_overdue() && !saving) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    pub(super) fn show_dibary(&mut self, ui: &mut egui::Ui, connect_now: &mut bool) {
        let ctx = ui.ctx().clone();
        let now = ctx.input(|i| i.time);
        self.dib_init(&ctx);
        self.dib_apply_view(&ctx);
        self.dib_win_track(&ctx, now);
        self.dib_meter_log_done(now);
        self.dib_mini_zoom(&ctx);
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, Key::Comma)) {
            self.dib.settings_open = !self.dib.settings_open;
        }
        self.dib_handle_screenshot(&ctx, now);
        self.dib_hotkeys(&ctx, now);
        let mini = self.job.mini;

        egui::Panel::top("job_header").show(ui, |ui| {
            self.show_job_header(ui);
        });
        if !mini {
            egui::Panel::bottom("dib_footer").show(ui, |ui| {
                self.dib_footer(ui, now);
            });
        }
        egui::CentralPanel::default().show(ui, |ui| {
            if mini {
                self.dib_mini(ui, now);
            } else {
                // side columns shrink a little on narrow screens so the graph keeps room
                let w = ui.available_width();
                if self.metermode == MeterMode::Temp {
                    // Temperature calibration keeps its two side columns
                    let left_w = (w * 0.24).clamp(300.0, 372.0);
                    let right_w = (w * 0.30).clamp(370.0, 452.0);
                    egui::Panel::left("dib_left")
                        .exact_size(left_w)
                        .resizable(false)
                        .show(ui, |ui| {
                            self.dib_left(ui, now);
                        });
                    egui::Panel::right("dib_right")
                        .exact_size(right_w)
                        .resizable(false)
                        .show(ui, |ui| {
                            self.dib_right(ui, now);
                        });
                } else {
                    // History under the switches; the graph gets the rest
                    let left_w = (w * 0.28).clamp(360.0, 460.0);
                    egui::Panel::left("dib_left_hist")
                        .exact_size(left_w)
                        .resizable(false)
                        .show(ui, |ui| {
                            self.dib_left_history(ui, now);
                        });
                }
                egui::CentralPanel::default().show(ui, |ui| {
                    self.dib_center(ui, now, false, false);
                });
            }
        });
        // Connect automatically: the connect code lives in the connection window,
        // so open it for one frame to run it, then close it again.
        let auto_connect = *connect_now && !self.dib.conn_pop;
        if auto_connect {
            self.dib.conn_pop = true;
        }
        self.dib_connection_popup(&ctx, connect_now);
        if auto_connect {
            self.dib.conn_pop = false;
        }
        self.dib_settings(&ctx, now);
        self.dib_history_window(&ctx, now);
        self.dib_edit_box(&ctx, now);
        self.dib_move_prompt(&ctx, now);
        self.dib_resume_prompt(&ctx, now);
        self.cal_dialogs(&ctx, now);
        // old windows still reachable from Settings
        self.show_settings(&ctx);
        #[cfg(not(target_arch = "wasm32"))]
        self.show_agent_window(&ctx);
        ctx.request_repaint_after(std::time::Duration::from_millis(
            std::cmp::min(self.graph_update_interval_ms, self.poll_interval_ms).max(30),
        ));
    }

    fn dib_mini(&mut self, ui: &mut egui::Ui, now: f64) {
        let compact = self.job.compact;
        // short screens (e.g. 14" laptop at 150 %): smaller display, History keeps its room
        let short = ui.available_height() < 760.0;
        self.dib_lcd(ui, if compact || short { 64.0 } else { 86.0 });
        if compact {
            return;
        }
        ui.add_space(6.0);
        self.dib_mode_buttons(ui, false);
        ui.add_space(4.0);
        // Mark row + History (3 readable rows + pager) need about 300 points
        let h = (ui.available_height() - 350.0).clamp(90.0, 440.0);
        ui.allocate_ui(Vec2::new(ui.available_width(), h), |ui| {
            self.dib_center(ui, now, true, short);
        });
        ui.add_space(6.0);
        if self.metermode == MeterMode::Temp {
            ui.label(
                RichText::new(crate::brand::tr(
                    "Temperature calibration is in the full window.",
                    "La calibración de temperatura está en la ventana completa.",
                ))
                .color(DIM),
            );
            return;
        }
        self.dib_mark_row(ui, now, false);
        ui.add_space(4.0);
        let rpp = self.job.rows_per_page.clamp(5, 20);
        self.dib_history_panel(ui, now, rpp);
    }

    fn dib_resume_prompt(&mut self, ctx: &egui::Context, now: f64) {
        if !self.dib.resume_prompt {
            return;
        }
        let wo = self.job.wo.clone();
        let dev = self.job.device.clone();
        let path = self.job_csv_path();
        let (rows, last) = self
            .dib
            .resume_info
            .get_or_insert_with(|| {
                let rows = super::store::read_file(&path);
                let last = rows.last().map(|r| r.ts_raw.clone()).unwrap_or_default();
                (rows.len(), last)
            })
            .clone();
        egui::Modal::new(egui::Id::new("resume_prompt")).show(ctx, |ui| {
            ui.set_width(440.0);
            ui.label(RichText::new(crate::brand::tr("⚠ RailMeter didn't close normally last time", "⚠ El programa no se cerró bien la última vez")).color(Color32::from_rgb(0xff, 0xb3, 0x6b)));
            let title = if job::is_misc_id(&wo) { crate::trf!(
"Continue misc job {wo}?", "¿Continuar el trabajo varios {wo}?") } else { crate::trf!(
"Continue {wo}?", "¿Continuar {wo}?") };
            ui.label(RichText::new(title).size(18.0).strong().color(YELLOW));
            ui.label(crate::trf!(
"{}{} readings saved today{}", "{}{} lecturas guardadas hoy{}", if dev.is_empty() { String::new() } else { format!("{dev} · ") }, rows, if last.is_empty() { String::new() } else { crate::trf!(
" · last {}", " · última {}", last.get(11..16).unwrap_or("")) }));
            ui.label(RichText::new(crate::brand::tr("Nothing was lost: every reading was already in the file. Continue keeps writing to the same file.", "No se perdió nada: todas las lecturas ya estaban en el archivo. Continuar sigue escribiendo en el mismo archivo.")).small().color(DIM));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(egui::Button::new(crate::brand::ink(RichText::new(crate::brand::tr("Continue job", "Continuar trabajo")), true)).fill(BLUE_BTN)).clicked() {
                        self.dib.resume_prompt = false;
                        self.dib_toast(crate::trf!(
"Continuing {wo} · same file", "Continuando {wo} · mismo archivo"), now);
                    }
                    if ui.button(crate::brand::tr("Start a new job", "Empezar un trabajo nuevo")).clicked() {
                        self.dib.resume_prompt = false;
                        self.job_new_pub(now);
                    }
                    if ui.button(crate::brand::tr("Start a misc job", "Empezar un trabajo varios")).clicked() {
                        self.dib.resume_prompt = false;
                        self.job_misc_pub(now);
                    }
                });
            });
        });
    }

    // -------------------------------------------------------------- settings

    fn dib_settings(&mut self, ctx: &egui::Context, now: f64) {
        if !self.dib.settings_open {
            return;
        }
        // Its own window, centered on the screen RailMeter is on.
        // Centered in the usable area (below a top dock, above the taskbar).
        let work = work_area(ctx).unwrap_or(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            Vec2::new(1920.0, 1020.0),
        ));
        let size = Vec2::new(460.0, (work.height() - 80.0).clamp(360.0, 900.0));
        let pos = work.min + (work.size() - size) / 2.0;
        let mut builder = egui::ViewportBuilder::default()
            .with_title(format!(
                "{} · {}",
                crate::brand::APP_NAME,
                crate::brand::tr("Settings", "Ajustes")
            ))
            .with_icon(crate::app_icon())
            .with_inner_size(size)
            .with_min_inner_size([420.0, 300.0])
            .with_position(pos);
        if self.job.mini && self.job.pinned {
            builder = builder.with_window_level(egui::WindowLevel::AlwaysOnTop);
        }
        let mut open = true;
        ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("rm_settings"), builder, |ctx, _class| {
            if ctx.input(|i| i.viewport().close_requested() || i.key_pressed(Key::Escape)) {
                open = false;
            }
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, Key::Comma)) {
                open = false;
            }
            // Credit, small and always visible at the bottom.
            egui::Panel::bottom("rm_settings_credit").show(ctx, |ui| {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.add(
                        egui::Image::new(crate::brand::SMALL_ICON)
                            .fit_to_exact_size(egui::vec2(20.0, 20.0)),
                    );
                    ui.label(
                        RichText::new(format!(
                            "{} v{} · {}",
                            crate::profile::APP_NAME,
                            super::VERSION,
                            crate::profile::APP_BYLINE
                        ))
                        .size(12.0)
                        .color(Color32::from_gray(200)),
                    );
                });
                if crate::brand::SPANISH {
                    ui.label(RichText::new(crate::brand::CREDIT).size(11.0).color(Color32::from_gray(160)));
                }
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    let small = |t: &str| RichText::new(t).size(11.0).color(Color32::from_gray(140));
                    ui.label(small(crate::brand::tr("Based on ", "Basado en ")));
                    ui.hyperlink_to(RichText::new("RustyMeter").size(11.0), "https://github.com/markusdd/rusty_meter");
                    ui.label(small(crate::brand::tr(" by Markus Krause (MIT) · thanks to TheHWCave · ", " de Markus Krause (MIT) · gracias a TheHWCave · ")));
                    ui.hyperlink_to(RichText::new(crate::brand::tr("support Markus", "apoyar a Markus")).size(11.0), "https://ko-fi.com/R6R8DQO8C");
                });
                ui.add_space(6.0);
            });
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(crate::brand::tr("Settings", "Ajustes")).size(18.0).strong());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button(crate::brand::tr("Close", "Cerrar")).clicked() {
                            open = false;
                        }
                    });
                });
                ui.separator();
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    ui.set_width(ui.available_width() - 14.0);
                    let sec = |ui: &mut egui::Ui, t: &str| {
                        ui.add_space(10.0);
                        ui.label(RichText::new(t.to_uppercase()).size(10.5).color(Color32::from_gray(130)));
                        ui.add_space(2.0);
                    };
                    let row = |ui: &mut egui::Ui, label: &str, add: &mut dyn FnMut(&mut egui::Ui)| {
                        ui.horizontal(|ui| {
                            ui.label(label);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| add(ui));
                        });
                    };
                    sec(ui, crate::brand::tr("Files and logs", "Archivos y registros"));
                    ui.horizontal(|ui| {
                        ui.label(crate::brand::tr("Save folder", "Carpeta de guardado"));
                        ui.label(RichText::new(self.job.folder_path().display().to_string()).monospace().small().color(GREEN));
                    });
                    ui.horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.button(crate::brand::tr("Open folder", "Abrir carpeta")).clicked() {
                                let p = self.job.folder_path();
                                let _ = std::fs::create_dir_all(&p);
                                open_in_file_manager(&p);
                            }
                            if ui.button(crate::brand::tr("Browse…", "Buscar…")).clicked() {
                                if let Some(p) = rfd::FileDialog::new().set_directory(self.job.folder_path()).pick_folder() {
                                    self.job_ui.recorder.close();
                                    let _ = std::fs::remove_file(self.dib_marker());
                                    self.job.folder = p.to_string_lossy().into_owned();
                                    let _ = std::fs::create_dir_all(self.job.folder_path());
                                    self.dib_write_marker();
                                    self.dib.recent_at = -100.0;
                                    self.dib.cal.loaded = false;
                                    self.dib.cal.selected = None;
                                    self.dib_reload_marks();
                                }
                            }
                        });
                    });
                    ui.label(RichText::new(crate::brand::tr("File name: <work order>_<device>_<date>.xlsx", "Nombre del archivo: <orden>_<equipo>_<fecha>.xlsx")).small().color(DIM));
                    let keep = &mut self.job.keep_csv_days;
                    row(ui, crate::brand::tr("Keep recordings", "Conservar grabaciones"), &mut |ui| {
                        egui::ComboBox::from_id_salt("keep_csv").selected_text(match *keep { 0 => crate::brand::tr("Forever", "Siempre"), 365 => crate::brand::tr("1 year", "1 año"), _ => crate::brand::tr("90 days", "90 días") }).show_ui(ui, |ui| {
                            ui.selectable_value(keep, 0, crate::brand::tr("Forever", "Siempre"));
                            ui.selectable_value(keep, 365, crate::brand::tr("1 year", "1 año"));
                            ui.selectable_value(keep, 90, crate::brand::tr("90 days", "90 días"));
                        });
                    });
                    ui.checkbox(&mut self.job.net_copy, crate::brand::tr("Also copy reports to a network folder", "Copiar también los reportes a una carpeta de red"));
                    if self.job.net_copy {
                        ui.horizontal(|ui| {
                            ui.label(crate::brand::tr("Network folder", "Carpeta de red"));
                            ui.add(egui::TextEdit::singleline(&mut self.job.net_folder).hint_text(r"\\SERVER\RailMeter").desired_width(220.0));
                        });
                        ui.label(RichText::new(crate::brand::tr("Saves on this PC first (works offline), then copies when the folder is reachable.", "Guarda primero en esta PC (funciona sin red) y copia cuando la carpeta esté disponible.")).small().color(DIM));
                    }
                    sec(ui, crate::brand::tr("Recording", "Grabación"));
                    ui.checkbox(&mut self.job.rec_on, crate::brand::tr("Recording now", "Grabando ahora"));
                    ui.checkbox(&mut self.job.rec_on_start, crate::brand::tr("Turn recording on every time the app starts", "Activar la grabación cada vez que se abre el programa"));
                    let every = &mut self.job.rec_every_ms;
                    row(ui, crate::brand::tr("Save a row every", "Guardar una fila cada"), &mut |ui| {
                        egui::ComboBox::from_id_salt("rec_every").selected_text(format!("{} s", *every / 1000)).show_ui(ui, |ui| {
                            ui.selectable_value(every, 1000, "1 s");
                            ui.selectable_value(every, 2000, "2 s");
                            ui.selectable_value(every, 5000, "5 s");
                        });
                    });
                    let when = &mut self.job.report_when;
                    row(ui, crate::brand::tr("Make Excel report", "Hacer reporte de Excel"), &mut |ui| {
                        let names = [crate::brand::tr("Job change + app close", "Al cambiar de trabajo y al cerrar"), crate::brand::tr("Job change only", "Solo al cambiar de trabajo"), crate::brand::tr("Only when I press Save", "Solo cuando pulso Guardar")];
                        egui::ComboBox::from_id_salt("rep_when").selected_text(names[(*when as usize).min(2)]).width(190.0).show_ui(ui, |ui| {
                            for (i, n) in names.iter().enumerate() {
                                ui.selectable_value(when, i as u8, *n);
                            }
                        });
                    });
                    sec(ui, crate::brand::tr("Job", "Trabajo"));
                    ui.horizontal(|ui| {
                        ui.label(crate::brand::tr("Work order prefix", "Prefijo de la orden"));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let r = ui.add(egui::TextEdit::singleline(&mut self.job.wo_prefix).desired_width(110.0))
                                .on_hover_text(crate::brand::tr("Letters, numbers and - only (they become part of the file names)", "Solo letras, números y - (forman parte de los nombres de archivo)"));
                            if r.changed() {
                                // other characters break the file names (WO. / WO# / spaces)
                                self.job.wo_prefix.retain(|c| c.is_ascii_alphanumeric() || c == '-');
                            }
                        });
                    });
                    let digits = &mut self.job.wo_digits;
                    row(ui, crate::brand::tr("Digits", "Dígitos"), &mut |ui| {
                        egui::ComboBox::from_id_salt("wo_digits").selected_text(format!("{}", *digits)).show_ui(ui, |ui| {
                            for d in 4..=8 {
                                ui.selectable_value(digits, d, format!("{d}"));
                            }
                        });
                    });
                    let lang = &mut self.job.report_lang;
                    row(ui, crate::brand::tr("Report language", "Idioma del reporte"), &mut |ui| {
                        egui::ComboBox::from_id_salt("rep_lang").selected_text(match lang.as_str() { "es" => "Español", "en+es" => crate::brand::tr("English + Español", "Inglés + Español"), _ => crate::brand::tr("English", "Inglés") }).show_ui(ui, |ui| {
                            ui.selectable_value(lang, "en".to_owned(), crate::brand::tr("English", "Inglés"));
                            ui.selectable_value(lang, "en+es".to_owned(), crate::brand::tr("English + Español", "Inglés + Español"));
                            ui.selectable_value(lang, "es".to_owned(), "Español");
                        });
                    });
                    ui.horizontal(|ui| {
                        ui.label(crate::brand::tr("Report shop name", "Nombre del taller en el reporte"));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.add(egui::TextEdit::singleline(&mut self.job.report_shop).desired_width(210.0));
                        });
                    });
                    sec(ui, crate::brand::tr("Meter", "Medidor"));
                    if self.connection_type != super::ConnectionType::VictorHid {
                        let mut refresh = false;
                        let port = &mut self.serial_port;
                        let ports = &self.portlist;
                        row(ui, crate::brand::tr("Meter port", "Puerto del medidor"), &mut |ui| {
                            if ui.small_button("⟳").on_hover_text(crate::brand::tr("Look for ports again", "Buscar puertos otra vez")).clicked() {
                                refresh = true;
                            }
                            egui::ComboBox::from_id_salt("meter_port")
                                .selected_text(if port.is_empty() { crate::brand::tr("choose…", "elegir…").to_owned() } else { port.clone() })
                                .show_ui(ui, |ui| {
                                    for p in ports {
                                        ui.selectable_value(port, p.clone(), p);
                                    }
                                });
                        });
                        if refresh {
                            self.refresh_serial_ports();
                        }
                    }
                    self.dib_meter_log_row(ui, now);
                    ui.checkbox(&mut self.auto_connect, crate::brand::tr("Connect automatically", "Conectar automáticamente"))
                        .on_hover_text(crate::brand::tr("Connects to this meter when RailMeter opens, and again by itself when it is plugged back in or switched on. Disconnect turns it off until you press Connect.", "Se conecta a este medidor al abrir el programa, y otra vez solo cuando se vuelve a conectar o encender. Desconectar lo apaga hasta que pulses Conectar."));
                    let baud = &mut self.baud_rate;
                    row(ui, crate::brand::tr("Baud rate", "Velocidad (baudios)"), &mut |ui| {
                        egui::ComboBox::from_id_salt("baud").selected_text(format!("{}", *baud)).show_ui(ui, |ui| {
                            for b in [9600u32, 19200, 38400, 57600, 115200] {
                                ui.selectable_value(baud, b, format!("{b}"));
                            }
                        });
                    });
                    if ui.button(crate::brand::tr("More meter settings…", "Más ajustes del medidor…")).on_hover_text(crate::brand::tr("Serial details, thresholds, colors", "Detalles del puerto, umbrales, colores")).clicked() {
                        self.settings_open = true;
                    }
                    sec(ui, crate::brand::tr("Windows", "Ventanas"));
                    ui.label(RichText::new(crate::brand::tr("Window size and position are remembered.", "Se recuerdan el tamaño y la posición de la ventana.")).small().color(DIM));
                    ui.checkbox(&mut self.job.crash_prompt, crate::brand::tr("Offer to continue the last job after a crash", "Ofrecer continuar el último trabajo después de un cierre inesperado"));
                    ui.checkbox(&mut self.job.start_pinned, crate::brand::tr("Mini window starts pinned on top", "La ventana mini empieza fijada encima"));
                    let rpp = &mut self.job.rows_per_page;
                    row(ui, crate::brand::tr("History rows per page", "Filas del historial por página"), &mut |ui| {
                        egui::ComboBox::from_id_salt("rpp").selected_text(format!("{}", *rpp)).show_ui(ui, |ui| {
                            for n in [10usize, 15] {
                                ui.selectable_value(rpp, n, format!("{n}"));
                            }
                        });
                    });
                    sec(ui, crate::brand::tr("Hotkeys (work in any program)", "Atajos de teclado (funcionan en cualquier programa)"));
                    ui.checkbox(&mut self.job.hotkeys_on, crate::brand::tr("Global hotkeys on", "Atajos globales activados"));
                    let n = self.job.hotkeys.len();
                    for k in 0..n {
                        let action = self.job.hotkeys[k].0.clone();
                        let label = super::hotkeys::ACTIONS.iter().find(|a| a.0 == action).map(|a| a.1).unwrap_or("?");
                        let id = egui::Id::new(("hk_edit", k));
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(label).small());
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let mut text = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| self.job.hotkeys[k].1.clone());
                                let r = ui.add_enabled(self.job.hotkeys_on, egui::TextEdit::singleline(&mut text).desired_width(170.0).font(egui::TextStyle::Monospace));
                                if r.has_focus() {
                                    ui.data_mut(|d| d.insert_temp(id, text.clone()));
                                }
                                if r.lost_focus() {
                                    self.job.hotkeys[k].1 = text.trim().to_owned();
                                    ui.data_mut(|d| d.remove::<String>(id));
                                }
                            });
                        });
                        if let Some((_, p)) = self.dib.hk_problems.iter().find(|p| p.0 == action || p.0 == "all") {
                            ui.label(RichText::new(format!("⚠ {p}")).small().color(RED));
                        }
                    }
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(crate::brand::tr("Settings window: Ctrl+, (inside RailMeter)", "Ventana de ajustes: Ctrl+, (dentro del programa)")).small().color(DIM));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.small_button(crate::brand::tr("Reset keys", "Restablecer teclas")).clicked() {
                                self.job.hotkeys = super::hotkeys::default_keys();
                            }
                        });
                    });
                    // RailMeter only for now (not in RSR Medidor)
                    if !crate::brand::SPANISH {
                        sec(ui, "Stream panel (OBS)");
                        self.stream_settings_ui(ui);
                    }
                    sec(ui, crate::brand::tr("Advanced", "Avanzado"));
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        if ui.checkbox(&mut self.agent_control, crate::brand::tr("Allow agent control", "Permitir control por agente")).changed() && self.agent_control {
                            self.agent_listen = true;
                        }
                        if ui.button(crate::brand::tr("Agent…", "Agente…")).clicked() {
                            self.agent_open = true;
                        }
                    }
                });
            });
        });
        if !open {
            self.dib.settings_open = false;
        }
        let _ = now;
    }

    // ------------------------------------------------------- history window

    fn dib_history_window(&mut self, ctx: &egui::Context, now: f64) {
        if !self.dib.hw.open {
            return;
        }
        let mut open = true;
        let screen = ctx.content_rect();
        egui::Window::new(format!(
            "{} · {}",
            crate::brand::APP_NAME,
            crate::brand::tr("History", "Historial")
        ))
        .open(&mut open)
        .collapsible(false)
        .default_size([screen.width().min(1180.0) - 40.0, screen.height() - 120.0])
        .show(ctx, |ui| {
            self.dib_history_window_ui(ui, now);
        });
        if !open {
            self.dib.hw.open = false;
        }
    }

    /// The History window's rows (diode readings paired when they can
    /// appear), from the cache while nothing changed.
    fn hw_cached(&mut self, paired: bool) -> HistRows {
        let hw = &self.dib.hw;
        let key: HwKey = (
            self.dib.marks_gen,
            hw.mode.clone(),
            hw.job.clone(),
            hw.date,
            hw.search.clone(),
            hw.oldest_first,
            chrono::Local::now().date_naive(),
        );
        if let Some((k, rows)) = &self.dib.hw_cache
            && *k == key
        {
            return rows.clone();
        }
        let ids = self.hw_filtered();
        let rows = if paired {
            history::mixed_rows(&self.dib.marks, &ids)
        } else {
            ids.iter().map(|&i| history::Disp::One(i)).collect()
        };
        let out: HistRows = std::sync::Arc::new((ids, rows));
        self.dib.hw_cache = Some((key, out.clone()));
        out
    }

    pub(super) fn hw_filtered(&self) -> Vec<usize> {
        let hw = &self.dib.hw;
        let today = chrono::Local::now().date_naive();
        let from = match hw.date {
            HwDate::Today => Some(today),
            HwDate::Week => Some(
                today
                    - chrono::Duration::days(
                        chrono::Datelike::weekday(&today).num_days_from_sunday() as i64,
                    ),
            ),
            HwDate::Month => chrono::NaiveDate::from_ymd_opt(
                chrono::Datelike::year(&today),
                chrono::Datelike::month(&today),
                1,
            ),
            HwDate::All => None,
        };
        let q = hw.search.trim().to_lowercase();
        let mut v: Vec<usize> = self
            .dib
            .marks
            .iter()
            .enumerate()
            .filter(|(_, m)| hw.mode.is_empty() || m.mode == hw.mode)
            .filter(|(_, m)| hw.job.is_empty() || m.wo == hw.job)
            .filter(|(_, m)| from.is_none_or(|f| m.ts.is_some_and(|t| t.date() >= f)))
            .filter(|(_, m)| {
                q.is_empty()
                    || [
                        &m.line,
                        &m.note,
                        &m.device,
                        &m.wo,
                        &m.display(),
                        &m.mode,
                        &m.diode_type,
                    ]
                    .iter()
                    .any(|t| t.to_lowercase().contains(&q))
            })
            .map(|(i, _)| i)
            .collect();
        if hw.oldest_first {
            v.reverse();
        }
        v
    }

    fn dib_history_window_ui(&mut self, ui: &mut egui::Ui, now: f64) {
        // filters
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(crate::brand::tr("Mode", "Modo"))
                        .small()
                        .color(DIM),
                );
                let m = &mut self.dib.hw.mode;
                egui::ComboBox::from_id_salt("hw_mode")
                    .selected_text(if m.is_empty() {
                        crate::brand::tr("All", "Todo")
                    } else {
                        m.as_str()
                    })
                    .width(80.0)
                    .show_ui(ui, |ui| {
                        for (v, n) in [
                            ("", crate::brand::tr("All", "Todo")),
                            ("Diode", "Diode"),
                            ("VDC", "VDC"),
                            ("Ohm", "Ohm"),
                            ("Cont", "Cont"),
                            ("Temp", "Temp"),
                        ] {
                            changed |= ui.selectable_value(m, v.to_owned(), n).changed();
                        }
                    });
            });
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(crate::brand::tr("Date", "Fecha"))
                        .small()
                        .color(DIM),
                );
                let d = &mut self.dib.hw.date;
                egui::ComboBox::from_id_salt("hw_date")
                    .selected_text(match d {
                        HwDate::Today => crate::brand::tr("Today", "Hoy"),
                        HwDate::Week => crate::brand::tr("This week", "Esta semana"),
                        HwDate::Month => crate::brand::tr("This month", "Este mes"),
                        HwDate::All => crate::brand::tr("All", "Todo"),
                    })
                    .width(90.0)
                    .show_ui(ui, |ui| {
                        for (v, n) in [
                            (HwDate::Today, crate::brand::tr("Today", "Hoy")),
                            (HwDate::Week, crate::brand::tr("This week", "Esta semana")),
                            (HwDate::Month, crate::brand::tr("This month", "Este mes")),
                            (HwDate::All, crate::brand::tr("All", "Todo")),
                        ] {
                            changed |= ui.selectable_value(d, v, n).changed();
                        }
                    });
            });
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(crate::brand::tr("Job", "Trabajo"))
                        .small()
                        .color(DIM),
                );
                changed |= self.dib_job_search_box(ui, now);
            });
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(crate::brand::tr("Search", "Buscar"))
                        .small()
                        .color(DIM),
                );
                changed |= ui
                    .add(
                        egui::TextEdit::singleline(&mut self.dib.hw.search)
                            .hint_text(crate::brand::tr(
                                "Line, note, device, value…",
                                "Línea, nota, equipo, valor…",
                            ))
                            .desired_width(ui.available_width() - 260.0),
                    )
                    .changed();
            });
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(crate::brand::tr("Sort", "Orden"))
                        .small()
                        .color(DIM),
                );
                if ui
                    .button(if self.dib.hw.oldest_first {
                        crate::brand::tr("Oldest first", "Más antiguas primero")
                    } else {
                        crate::brand::tr("Newest first", "Más recientes primero")
                    })
                    .clicked()
                {
                    self.dib.hw.oldest_first = !self.dib.hw.oldest_first;
                    changed = true;
                }
            });
            ui.vertical(|ui| {
                ui.label(" ");
                if ui
                    .button(crate::brand::tr("Export to Excel", "Exportar a Excel"))
                    .clicked()
                {
                    let ids = self.hw_filtered();
                    match super::report::export_history(
                        &self.job.folder_path(),
                        &self.dib.marks,
                        &ids,
                    ) {
                        Ok(p) => self.dib_toast(
                            crate::trf!(
                                "Exported {} readings · {}",
                                "Exportadas {} lecturas · {}",
                                ids.len(),
                                p.display()
                            ),
                            now,
                        ),
                        Err(e) => self.dib_toast(
                            crate::trf!("⚠ Export failed: {e}", "⚠ Falló la exportación: {e}"),
                            now,
                        ),
                    }
                }
            });
        });
        if changed {
            self.dib.hw.page = 0;
        }
        ui.separator();
        let mode = self.dib.hw.mode.clone();
        let diode = mode == "Diode";
        let all = mode.is_empty();
        type R = history::Disp;
        let cached = self.hw_cached(diode || all);
        let (ids, rows) = (&cached.0, &cached.1);
        let per = 25;
        let pages = rows.len().div_ceil(per).max(1);
        self.dib.hw.page = self.dib.hw.page.min(pages - 1);
        let mut cols: Vec<&str> = vec!["", crate::brand::tr("Time", "Hora")];
        if !diode {
            cols.push(crate::brand::tr("Mode", "Modo"));
        }
        cols.push(crate::brand::tr("Line", "Línea"));
        if diode || all {
            cols.extend([
                crate::brand::tr("Indirect", "Indirecto"),
                crate::brand::tr("Direct", "Directo"),
                crate::brand::tr("Ratio", "Relación"),
            ]);
        }
        if !diode {
            cols.push(crate::brand::tr("Value", "Valor"));
        }
        cols.extend([
            crate::brand::tr("Note", "Nota"),
            crate::brand::tr("Work order", "Orden de trabajo"),
            crate::brand::tr("Device", "Equipo"),
        ]);
        let mut rename_req: Option<(Vec<(String, String)>, String)> = None;
        let mut edit_req: Option<Vec<usize>> = None;
        let avail = ui.available_height() - 34.0;
        egui::ScrollArea::vertical()
            .max_height(avail)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                egui::Grid::new("hw_grid")
                    .striped(true)
                    .spacing([18.0, 6.0])
                    .min_col_width(40.0)
                    .show(ui, |ui| {
                        for c in &cols {
                            ui.label(RichText::new(*c).strong());
                        }
                        ui.end_row();
                        let mut last_day = String::new();
                        for r in rows.iter().skip(self.dib.hw.page * per).take(per) {
                            let idxs: Vec<usize> = match r {
                                R::One(i) => vec![*i],
                                R::Pair(p) => [p.ind, p.dir].iter().flatten().copied().collect(),
                            };
                            let m = self.dib.marks[idxs[0]].clone();
                            let day =
                                m.ts.map(|t| t.format("%A, %b %-d").to_string())
                                    .unwrap_or_default();
                            if day != last_day {
                                ui.label("");
                                ui.label(
                                    RichText::new(&day)
                                        .strong()
                                        .color(Color32::from_rgb(0x7f, 0xc7, 0xff)),
                                );
                                ui.end_row();
                                last_day = day;
                            }
                            if ui
                                .small_button("✏")
                                .on_hover_text(crate::brand::tr(
                                    "Edit or delete this reading",
                                    "Editar o borrar esta lectura",
                                ))
                                .clicked()
                            {
                                edit_req = Some(idxs.clone());
                            }
                            ui.label(
                                RichText::new(
                                    m.ts.map(|t| t.format("%-I:%M %p").to_string())
                                        .unwrap_or_default(),
                                )
                                .color(DIM),
                            );
                            if !diode {
                                pill(ui, &m.mode);
                            }
                            // line (click = copy, double-click / Shift+click / ✎ = rename)
                            let renaming = self
                                .dib
                                .rename
                                .as_ref()
                                .is_some_and(|x| x.0 == mark_keys(&self.dib.marks, &idxs));
                            if renaming {
                                let (_, text, first) = self.dib.rename.as_mut().unwrap();
                                let te =
                                    ui.add(egui::TextEdit::singleline(text).desired_width(180.0));
                                if *first {
                                    te.request_focus();
                                    *first = false;
                                }
                                let (enter, esc) = ui.input(|i| {
                                    (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape))
                                });
                                if esc {
                                    self.dib.rename = None;
                                } else if te.lost_focus() || enter {
                                    rename_req = self.dib.rename.take().map(|x| (x.0, x.1));
                                }
                            } else {
                                let txt = if m.line.is_empty() {
                                    RichText::new(crate::brand::tr("+ add line", "+ agregar línea"))
                                        .color(Color32::from_gray(100))
                                } else {
                                    RichText::new(&m.line).strong()
                                };
                                let resp = ui
                                    .add(
                                        egui::Label::new(txt)
                                            .sense(Sense::click())
                                            .selectable(false),
                                    )
                                    .on_hover_text(crate::brand::tr(
                                        "Click = copy · double-click or Shift+click = rename",
                                        "Clic = copiar · doble clic o Shift+clic = renombrar",
                                    ));
                                if resp.double_clicked()
                                    || (resp.clicked()
                                        && (m.line.is_empty() || ui.input(|i| i.modifiers.shift)))
                                {
                                    self.dib.rename = Some((
                                        mark_keys(&self.dib.marks, &idxs),
                                        m.line.clone(),
                                        true,
                                    ));
                                } else if resp.clicked() {
                                    ui.ctx().copy_text(m.line.clone());
                                }
                            }
                            let valtxt = |i: Option<usize>| -> RichText {
                                match i {
                                    Some(i) => {
                                        let mk = &self.dib.marks[i];
                                        RichText::new(format!(
                                            "{}{}",
                                            mk.display_tagged(),
                                            if mk.is_short() { " ⚠" } else { "" }
                                        ))
                                        .monospace()
                                        .color(if mk.is_short() { RED } else { Color32::WHITE })
                                    }
                                    None => RichText::new("—").color(Color32::from_gray(80)),
                                }
                            };
                            match r {
                                R::Pair(p) => {
                                    ui.label(valtxt(p.ind));
                                    ui.label(valtxt(p.dir));
                                    ui.label(
                                        RichText::new(
                                            p.ratio(&self.dib.marks)
                                                .map(|x| format!("{x:.1}×"))
                                                .unwrap_or_default(),
                                        )
                                        .monospace()
                                        .color(DIM),
                                    );
                                    if !diode {
                                        ui.label("");
                                    }
                                }
                                R::One(i) => {
                                    if all {
                                        ui.label("");
                                        ui.label("");
                                        ui.label("");
                                    }
                                    ui.label(valtxt(Some(*i)));
                                }
                            }
                            let note = idxs
                                .iter()
                                .map(|&i| self.dib.marks[i].note.clone())
                                .find(|n| !n.is_empty())
                                .unwrap_or_default();
                            ui.label(RichText::new(note).color(YELLOW));
                            if m.unsaved {
                                ui.label(RichText::new("unsaved").italics().color(DIM));
                            } else {
                                ui.label(RichText::new(&m.wo).color(if job::is_misc_id(&m.wo) {
                                    super::job_ui::MISC_BLUE
                                } else {
                                    YELLOW
                                }));
                            }
                            ui.label(&m.device);
                            ui.end_row();
                        }
                    });
                if rows.is_empty() {
                    ui.label(
                        RichText::new(crate::brand::tr(
                            "No readings match these filters",
                            "Ninguna lectura coincide con estos filtros",
                        ))
                        .color(DIM),
                    );
                }
            });
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(crate::trf!(
                    "{} row{} ({} reading{})",
                    "{} fila{} ({} lectura{})",
                    rows.len(),
                    if rows.len() == 1 { "" } else { "s" },
                    ids.len(),
                    if ids.len() == 1 { "" } else { "s" }
                ))
                .small()
                .color(DIM),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                for p in (0..pages).rev() {
                    if pages > 9
                        && p != 0
                        && p != pages - 1
                        && (p as i64 - self.dib.hw.page as i64).abs() > 1
                    {
                        continue;
                    }
                    if ui
                        .add(
                            egui::Button::new(format!("{}", p + 1)).selected(p == self.dib.hw.page),
                        )
                        .clicked()
                    {
                        self.dib.hw.page = p;
                    }
                }
            });
        });
        if let Some(ids) = edit_req {
            self.dib_open_edit(&ids);
        }
        if let Some((ids, t)) = rename_req {
            self.dib_rename(&ids, t.trim(), now);
        }
    }

    /// Job filter as a search box with the list of jobs (newest first).
    fn dib_job_search_box(&mut self, ui: &mut egui::Ui, now: f64) -> bool {
        self.dib_refresh_recent(now);
        let mut changed = false;
        let label = if self.dib.hw.job.is_empty() {
            String::new()
        } else {
            let dev = self
                .dib
                .recent
                .iter()
                .find(|j| j.wo == self.dib.hw.job)
                .map(|j| j.device.clone())
                .unwrap_or_default();
            if dev.is_empty() {
                self.dib.hw.job.clone()
            } else {
                format!("{} · {}", self.dib.hw.job, dev)
            }
        };
        let id = ui.make_persistent_id("hw_job_box");
        let mut text = if self.dib.hw.job_list_open {
            self.dib.hw.job_query.clone()
        } else {
            label
        };
        let r = ui.add(
            egui::TextEdit::singleline(&mut text)
                .hint_text(crate::brand::tr(
                    "All jobs · type to search",
                    "Todos los trabajos · escribe para buscar",
                ))
                .desired_width(320.0)
                .id(id),
        );
        if r.gained_focus() || r.clicked() {
            if !self.dib.hw.job_list_open {
                self.dib.hw.job_list_open = true;
                self.dib.hw.job_query.clear();
            }
        }
        if self.dib.hw.job_list_open && r.changed() {
            self.dib.hw.job_query = text.clone();
        }
        if self.dib.hw.job_list_open {
            let q = self.dib.hw.job_query.clone();
            let list: Vec<JobInfo> = self
                .dib
                .recent
                .iter()
                .filter(|j| job::job_matches(j, &q, job::SearchScope::All))
                .cloned()
                .collect();
            let total = self.dib.recent.len();
            let mut pick: Option<String> = None;
            let area = egui::Area::new(id.with("list"))
                .order(egui::Order::Foreground)
                .fixed_pos(r.rect.left_bottom() + Vec2::new(0.0, 4.0))
                .show(ui.ctx(), |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        ui.set_width(400.0);
                        ui.label(
                            RichText::new(if q.trim().is_empty() {
                                crate::trf!(
"{total} jobs · newest first · type a number or device", "{total} trabajos · más recientes primero · escribe un número o equipo")
                            } else {
                                crate::trf!(
"{} of {total} jobs match", "{} de {total} trabajos coinciden", list.len())
                            })
                            .small()
                            .color(DIM),
                        );
                        egui::ScrollArea::vertical()
                            .max_height(340.0)
                            .show(ui, |ui| {
                                if q.trim().is_empty()
                                    && ui
                                        .selectable_label(
                                            self.dib.hw.job.is_empty(),
                                            RichText::new(crate::brand::tr("All jobs", "Todos los trabajos")).strong(),
                                        )
                                        .clicked()
                                {
                                    pick = Some(String::new());
                                }
                                for j in &list {
                                    let txt = if j.device.is_empty() {
                                        j.wo.clone()
                                    } else {
                                        format!("{} · {}", j.wo, j.device)
                                    };
                                    let r = ui.horizontal(|ui| {
                                        let r = ui.add(
                                            egui::Button::selectable(self.dib.hw.job == j.wo, txt)
                                                .truncate()
                                                .min_size(Vec2::new(320.0, 0.0)),
                                        );
                                        ui.label(
                                            RichText::new(j.last.format("%b %-d").to_string())
                                                .small()
                                                .color(DIM),
                                        );
                                        r
                                    });
                                    if r.inner.clicked() {
                                        pick = Some(j.wo.clone());
                                    }
                                }
                                if list.is_empty() {
                                    ui.label(RichText::new(crate::brand::tr("No jobs match", "Ningún trabajo coincide")).color(DIM));
                                }
                            });
                    });
                });
            let area_rect = area.response.rect;
            let (enter, esc) =
                ui.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
            if enter && pick.is_none() {
                // Enter with no match does nothing (doesn't silently switch to "All jobs").
                pick = if q.trim().is_empty() {
                    Some(String::new())
                } else {
                    list.first().map(|j| j.wo.clone())
                };
            }
            if let Some(p) = pick {
                self.dib.hw.job = p;
                self.dib.hw.job_list_open = false;
                changed = true;
                ui.memory_mut(|m| m.surrender_focus(id));
            } else if esc
                || (!r.has_focus()
                    && ui.input(|i| i.pointer.any_pressed())
                    && ui.input(|i| {
                        i.pointer
                            .interact_pos()
                            .is_some_and(|p| !area_rect.contains(p) && !r.rect.contains(p))
                    }))
            {
                self.dib.hw.job_list_open = false;
            }
        }
        changed
    }
}

/// Open the folder in Explorer with the file selected (just the folder if
/// the file isn't there yet).
fn show_in_folder(file: &std::path::Path, folder: &std::path::Path) {
    let _ = std::fs::create_dir_all(folder);
    #[cfg(target_os = "windows")]
    if file.exists() {
        let _ = std::process::Command::new("explorer")
            .arg("/select,")
            .arg(file)
            .spawn();
        return;
    }
    let _ = file;
    open_in_file_manager(folder);
}

fn open_in_file_manager(p: &std::path::Path) {
    #[cfg(target_os = "windows")]
    let _ = std::process::Command::new("explorer").arg(p).spawn();
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(p).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = std::process::Command::new("xdg-open").arg(p).spawn();
}

/// The usable part of the screen the window is on (in points), without the
/// taskbar and docks that reserve space (e.g. the PowerToys Command Palette
/// Dock at the top). Falls back to the whole monitor minus room for a bottom
/// taskbar when Windows can't tell us.
pub(super) fn work_area(ctx: &egui::Context) -> Option<egui::Rect> {
    let zoom = ctx.zoom_factor(); // read outside ctx.input: no nested context lock
    let (outer, monitor, ppp) = ctx.input(|i| {
        (
            i.viewport().outer_rect,
            i.viewport().monitor_size,
            // egui's window rects are in points of zoom × screen scale
            i.viewport().native_pixels_per_point.unwrap_or(1.0) * zoom,
        )
    });
    #[cfg(windows)]
    {
        if let Some(r) = os_work_area(outer.map(|r| r.center()).unwrap_or_default(), ppp) {
            return Some(r);
        }
    }
    let _ = (outer, ppp);
    monitor.map(|m| egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(m.x, m.y - 60.0)))
}

#[cfg(windows)]
fn os_work_area(center: egui::Pos2, ppp: f32) -> Option<egui::Rect> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
    };
    let pt = POINT {
        x: (center.x * ppp) as i32,
        y: (center.y * ppp) as i32,
    };
    // SAFETY: plain Win32 calls with a correctly sized MONITORINFO.
    unsafe {
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        if mon.is_null() {
            return None;
        }
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(mon, &mut info) == 0 {
            return None;
        }
        let w = info.rcWork;
        Some(egui::Rect::from_min_max(
            egui::pos2(w.left as f32 / ppp, w.top as f32 / ppp),
            egui::pos2(w.right as f32 / ppp, w.bottom as f32 / ppp),
        ))
    }
}

impl super::MyApp {
    /// Settings → Meter: record the meter's answers for a minute.
    fn dib_meter_log_row(&mut self, ui: &mut egui::Ui, now: f64) {
        let connected = self.connection_state == super::ConnectionState::Connected;
        ui.horizontal(|ui| {
            if let Some(left) = super::rawlog::remaining() {
                ui.label(
                    RichText::new(crate::trf!(
"Recording the meter log… {left} s", "Grabando el registro del medidor… {left} s"))
                        .color(Color32::from_rgb(0xff, 0x6b, 0x6b)),
                );
                if ui.small_button(crate::brand::tr("Stop", "Detener")).clicked() {
                    super::rawlog::stop();
                }
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
            } else if ui
                .add_enabled(connected, egui::Button::new(crate::brand::tr("Save a 1-minute meter log", "Guardar un registro del medidor de 1 minuto")))
                .on_hover_text(crate::brand::tr(
                    "Writes what the meter answers, and what RailMeter shows, to a text file \
                     in the save folder. Change the speed or range during the minute and \
                     note what the meter's screen shows, to compare.",
                    "Escribe lo que responde el medidor y lo que muestra el programa en un \
                     archivo de texto en la carpeta de guardado. Cambia la velocidad o el rango \
                     durante el minuto y anota lo que muestra la pantalla del medidor.",
                ))
                .on_disabled_hover_text(crate::brand::tr("Connect to the meter first", "Conecta el medidor primero"))
                .clicked()
            {
                let header = format!(
                    "RailMeter meter log · {} · {}\nmeter: {} ({})\nport: {} · speed: {} · range: {}{}\nstarted: {}",
                    crate::profile::APP_NAME,
                    super::VERSION,
                    self.curr_meter,
                    self.device.lock().map(|d| d.clone()).unwrap_or_default(),
                    self.serial_port,
                    self.ratecmd.get_opt(self.curr_rate).0,
                    if self.meter_auto_range { "auto" } else { "manual" },
                    self.live_range
                        .as_ref()
                        .map(|(_, r)| format!(" (meter says {r})"))
                        .unwrap_or_default(),
                    chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
                );
                match super::rawlog::start(&self.job.folder_path(), &header) {
                    Ok(p) => self.dib_toast(
                        crate::trf!(
"Meter log started (1 min) · {}", "Registro del medidor iniciado (1 min) · {}",
                            p.file_name().and_then(|n| n.to_str()).unwrap_or("")
                        ),
                        now,
                    ),
                    Err(e) => self.dib_toast(crate::trf!(
"⚠ Could not start the meter log: {e}", "⚠ No se pudo iniciar el registro del medidor: {e}"), now),
                }
            }
        });
    }

    /// Tell the user once a meter log has finished.
    pub(super) fn dib_meter_log_done(&mut self, now: f64) {
        if super::rawlog::active() {
            let _ = super::rawlog::remaining(); // closes it once the minute is up
        }
        if let Some(p) = super::rawlog::take_done() {
            self.dib_toast(
                crate::trf!(
                    "Meter log saved · {}",
                    "Registro del medidor guardado · {}",
                    p.file_name().and_then(|n| n.to_str()).unwrap_or("")
                ),
                now,
            );
        }
    }
}

/// The day file's _part2 file, or the day file of a _part2 file.
fn file_twin(path: &std::path::Path) -> Option<std::path::PathBuf> {
    let stem = path.file_stem()?.to_str()?;
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("xlsx");
    Some(match stem.strip_suffix("_part2") {
        Some(main) => path.with_file_name(format!("{main}.{ext}")),
        None => job::part2_path(path),
    })
}

/// (time, work order) of these marks: what stays the same when the list moves.
fn mark_keys(marks: &[Mark], idxs: &[usize]) -> Vec<(String, String)> {
    idxs.iter()
        .filter_map(|&i| marks.get(i))
        .map(|m| (m.ts_raw.clone(), m.wo.clone()))
        .collect()
}

/// "full", "mini" (tall) or "compact": each remembers its own place.
fn win_kind(mini: bool, compact: bool) -> &'static str {
    match (mini, compact) {
        (false, _) => "full",
        (true, false) => "mini",
        (true, true) => "compact",
    }
}

/// Where the window is now, in screen pixels.
fn win_now(ctx: &egui::Context) -> Option<crate::winpos::Geom> {
    let ppp = ctx.pixels_per_point();
    ctx.input(|i| {
        let v = i.viewport();
        let (o, n) = (v.outer_rect?, v.inner_rect?);
        let px = |pt: f32| (pt * ppp).round() as i32;
        Some(crate::winpos::Geom {
            x: px(o.left()),
            y: px(o.top()),
            w: px(n.width()),
            h: px(n.height()),
            fw: px(o.width() - n.width()).max(0),
            fh: px(o.height() - n.height()).max(0),
            scale: v.native_pixels_per_point.unwrap_or(1.0),
            maximized: v.maximized == Some(true),
        })
    })
}

/// Short "saved" sound for every Mark (built into the app, plays on Windows).
/// Played on its own thread, one after another, so back-to-back Marks each get
/// their sound and nothing on screen waits for it.
fn play_saved_sound() {
    #[cfg(windows)]
    {
        use std::sync::OnceLock;
        use std::sync::mpsc::{Sender, channel};
        static PLAYER: OnceLock<std::sync::Mutex<Sender<()>>> = OnceLock::new();
        let tx = PLAYER.get_or_init(|| {
            let (tx, rx) = channel::<()>();
            std::thread::spawn(move || {
                use windows_sys::Win32::Media::Audio::{
                    PlaySoundW, SND_MEMORY, SND_NODEFAULT, SND_SYNC,
                };
                static WAV: &[u8] = include_bytes!("../../assets/saved.wav");
                while rx.recv().is_ok() {
                    // SAFETY: WAV is a static, complete .wav file.
                    unsafe {
                        PlaySoundW(
                            WAV.as_ptr().cast(),
                            std::ptr::null_mut(),
                            SND_MEMORY | SND_SYNC | SND_NODEFAULT,
                        );
                    }
                }
            });
            std::sync::Mutex::new(tx)
        });
        let _ = tx.lock().unwrap().send(());
    }
}

// ------------------------------------------- edit / delete / move unsaved marks

impl super::MyApp {
    fn mark_index(&self, key: &(String, String)) -> Option<usize> {
        self.dib
            .marks
            .iter()
            .position(|m| m.ts_raw == key.0 && m.wo == key.1)
    }

    /// Open the edit box for these readings (one, or a diode pair).
    pub(super) fn dib_open_edit(&mut self, ids: &[usize]) {
        let keys: Vec<(String, String)> = ids
            .iter()
            .filter_map(|&i| self.dib.marks.get(i))
            .map(|m| (m.ts_raw.clone(), m.wo.clone()))
            .collect();
        if keys.is_empty() {
            return;
        }
        self.dib.rename = None;
        let mut b = EditBox {
            keys,
            pick: 0,
            value: String::new(),
            orig_value: String::new(),
            unit: String::new(),
            factor: 1.0,
            line: String::new(),
            note: String::new(),
            confirm_delete: false,
            error: String::new(),
        };
        self.dib_edit_load(&mut b);
        self.dib.edit = Some(b);
    }

    fn dib_edit_load(&self, b: &mut EditBox) {
        let Some(m) = b
            .keys
            .get(b.pick)
            .and_then(|k| self.mark_index(k))
            .map(|i| &self.dib.marks[i])
        else {
            return;
        };
        let (num, unit, factor) = history::shown_parts(m);
        b.value = if m.is_ol() { "OL".into() } else { num };
        b.orig_value = b.value.clone();
        b.unit = unit;
        b.factor = factor;
        b.line = m.line.clone();
        b.note = m.note.clone();
        b.confirm_delete = false;
        b.error.clear();
    }

    /// The edit box (drawn over everything, also over the History window).
    pub(super) fn dib_edit_box(&mut self, ctx: &egui::Context, now: f64) {
        let Some(mut b) = self.dib.edit.take() else {
            return;
        };
        let Some(i) = b.keys.get(b.pick).and_then(|k| self.mark_index(k)) else {
            return; // the reading is gone (reloaded or deleted)
        };
        let m = self.dib.marks[i].clone();
        let mut close = false;
        let mut apply: Option<history::Change> = None;
        let mut repick: Option<usize> = None;
        let mut typed_enter = false;
        egui::Modal::new(egui::Id::new("mark_edit")).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.horizontal(|ui| {
                pill(ui, &m.mode);
                ui.label(
                    RichText::new(
                        m.ts.map(|t| t.format("%a, %b %-d · %-I:%M:%S %p").to_string())
                            .unwrap_or_default(),
                    )
                    .color(DIM),
                );
                if m.unsaved {
                    ui.label(RichText::new("unsaved").small().color(YELLOW));
                }
            });
            if b.keys.len() > 1 {
                ui.horizontal(|ui| {
                    for (k, key) in b.keys.iter().enumerate() {
                        let name = self
                            .mark_index(key)
                            .map(|j| self.dib.marks[j].diode_type.clone())
                            .unwrap_or_default();
                        if ui
                            .add(egui::Button::new(name).selected(k == b.pick))
                            .clicked()
                            && k != b.pick
                        {
                            repick = Some(k);
                        }
                    }
                });
            }
            ui.add_space(6.0);
            if b.confirm_delete {
                ui.label(
                    RichText::new(crate::brand::tr(
                        "Delete this reading?",
                        "¿Borrar esta lectura?",
                    ))
                    .size(17.0)
                    .strong(),
                );
                ui.label(
                    RichText::new(format!(
                        "{} · {}",
                        m.display_tagged(),
                        if m.line.is_empty() {
                            crate::brand::tr("no line name", "sin nombre de línea")
                        } else {
                            &m.line
                        }
                    ))
                    .monospace(),
                );
                ui.add_space(8.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add(
                            egui::Button::new(crate::brand::tr("Delete", "Borrar"))
                                .fill(Color32::from_rgb(0x8a, 0x1f, 0x1f)),
                        )
                        .clicked()
                    {
                        apply = Some(history::Change::Delete);
                    }
                    if ui.button(crate::brand::tr("Cancel", "Cancelar")).clicked() {
                        b.confirm_delete = false;
                    }
                });
                return;
            }
            egui::Grid::new("mark_edit_grid")
                .num_columns(2)
                .spacing([10.0, 8.0])
                .show(ui, |ui| {
                    ui.label(crate::brand::tr("Value", "Valor"));
                    ui.horizontal(|ui| {
                        let r = ui.add(
                            egui::TextEdit::singleline(&mut b.value)
                                .desired_width(140.0)
                                .font(egui::TextStyle::Monospace),
                        );
                        typed_enter |= r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                        ui.label(&b.unit);
                    });
                    ui.end_row();
                    ui.label(crate::brand::tr("Line", "Línea"));
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut b.line)
                            .hint_text(crate::brand::tr("line name…", "nombre de línea…"))
                            .desired_width(240.0),
                    );
                    typed_enter |= r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    ui.end_row();
                    ui.label(crate::brand::tr("Note", "Nota"));
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut b.note)
                            .hint_text("optional")
                            .desired_width(240.0),
                    );
                    typed_enter |= r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    ui.end_row();
                });
            if !m.edited.is_empty() {
                ui.label(
                    RichText::new(crate::trf!("Edited · {}", "Editada · {}", m.edited))
                        .small()
                        .color(DIM),
                );
            }
            if !b.error.is_empty() {
                ui.label(RichText::new(&b.error).color(RED));
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui
                    .button(crate::brand::tr("🗑 Delete", "🗑 Borrar"))
                    .clicked()
                {
                    b.confirm_delete = true;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add(
                            egui::Button::new(crate::brand::ink(
                                RichText::new(crate::brand::tr("Save", "Guardar")),
                                true,
                            ))
                            .fill(BLUE_BTN),
                        )
                        .clicked()
                        || typed_enter
                    {
                        match self.dib_edit_parse(&m, &b) {
                            Ok(c) => apply = Some(c),
                            Err(e) => b.error = e,
                        }
                    }
                    if ui.button(crate::brand::tr("Cancel", "Cancelar")).clicked() {
                        close = true;
                    }
                });
            });
        });
        if ui_escape(ctx) {
            if b.confirm_delete {
                b.confirm_delete = false;
            } else {
                close = true;
            }
        }
        if let Some(k) = repick {
            b.pick = k;
            self.dib_edit_load(&mut b);
        }
        if let Some(c) = apply {
            self.dib_apply_change(i, &c, now);
            close = true;
        }
        if !close {
            self.dib.edit = Some(b);
        }
    }

    /// The typed value and texts as a change (value in the unit shown).
    fn dib_edit_parse(&self, m: &Mark, b: &EditBox) -> Result<history::Change, String> {
        if b.value.trim() == b.orig_value.trim() {
            // value not touched: keep the exact reading (the box shows it rounded)
            return Ok(history::Change::Edit {
                value: m.value,
                shown: m.shown.clone(),
                line: b.line.trim().to_owned(),
                note: b.note.trim().to_owned(),
                edited: m.edited.clone(),
            });
        }
        let t = b.value.trim().replace(',', ".");
        let (value, num_txt) = if t.eq_ignore_ascii_case("ol") {
            (9.9e37, String::new())
        } else {
            match t.parse::<f64>() {
                // divide for small factors: 9 * 1e-3 = 0.009000000000000001,
                // 9 / 1000 = 0.009
                Ok(n) if n.is_finite() => (
                    if b.factor > 0.0 && b.factor < 1.0 {
                        n / (1.0 / b.factor).round()
                    } else {
                        n * b.factor
                    },
                    t.clone(),
                ),
                _ => {
                    return Err(crate::brand::tr(
                        "Type a number, or OL",
                        "Escribe un número, u OL",
                    )
                    .into());
                }
            }
        };
        let changed = !(value == m.value
            || (m.is_ol() && value >= 1e9)
            || ((value - m.value).abs() <= 1e-12 * m.value.abs().max(1e-12)));
        let shown = if !changed {
            m.shown.clone()
        } else if value >= 1e9 {
            "OL".into()
        } else if m.is_diode() {
            format!("{} V", meter_style(value, 1, 4))
        } else if m.mode == "Cont" {
            format!("{} {}", meter_style(value, 4, 1), b.unit)
                .trim()
                .to_owned()
        } else {
            format!("{num_txt} {}", b.unit).trim().to_owned()
        };
        let edited = if changed && m.edited.is_empty() {
            crate::trf!("was {}", "antes {}", m.display())
        } else {
            m.edited.clone()
        };
        Ok(history::Change::Edit {
            value: if changed { value } else { m.value },
            shown,
            line: b.line.trim().to_owned(),
            note: b.note.trim().to_owned(),
            edited,
        })
    }

    /// Edit or delete mark `i` on screen and in its file.
    fn dib_apply_change(&mut self, i: usize, c: &history::Change, now: f64) {
        let m = self.dib.marks[i].clone();
        if !m.unsaved {
            // a reading saved while the file was open in Excel can be in both
            // the day file and its _part2 file: change it in both. The file
            // being recorded is changed in memory; others in the background.
            let files: Vec<std::path::PathBuf> = [Some(m.file.clone()), file_twin(&m.file)]
                .into_iter()
                .flatten()
                .collect();
            let mut in_memory = None;
            for p in &files {
                let ts = m.ts_raw.clone();
                let ch = c.clone();
                if let Some(n) = self
                    .job_ui
                    .recorder
                    .edit_open(p, move |rows| history::change_rows(rows, &ts, &ch))
                {
                    in_memory = Some(n);
                    break;
                }
            }
            let fail = crate::brand::tr(
                "⚠ Could not change the reading in its file (open in Excel?)",
                "⚠ No se pudo cambiar la lectura en su archivo (¿abierto en Excel?)",
            );
            match in_memory {
                Some(0) => {
                    self.dib_reload_marks();
                    self.dib_toast(fail, now);
                    return;
                }
                Some(_) => {}
                None if !files.iter().any(|f| f.is_file()) => {
                    self.dib_reload_marks();
                    self.dib_toast(fail, now);
                    return;
                }
                None => {
                    let ts = m.ts_raw.clone();
                    let ch = c.clone();
                    let err = self.dib.rewrite_err.clone();
                    let paths = files.clone();
                    self.job_ui.recorder.rewrite_background(&paths, move || {
                        let n: usize = files
                            .iter()
                            .filter(|f| f.is_file())
                            .map(|f| history::change_mark(f, &ts, &ch).unwrap_or(0))
                            .sum();
                        if n == 0 {
                            *err.lock().unwrap_or_else(|e| e.into_inner()) = Some(fail.to_owned());
                        }
                    });
                }
            }
        }
        self.dib.marks_gen += 1;
        match c {
            history::Change::Delete => {
                self.dib.marks.remove(i);
                self.dib_toast(crate::brand::tr("Reading deleted", "Lectura borrada"), now);
            }
            history::Change::Edit {
                value,
                shown,
                line,
                note,
                edited,
            } => {
                let mk = &mut self.dib.marks[i];
                mk.value = *value;
                mk.shown = shown.clone();
                mk.line = line.clone();
                mk.note = note.clone();
                mk.edited = edited.clone();
                self.dib_toast(
                    crate::brand::tr("Reading updated", "Lectura actualizada"),
                    now,
                );
            }
        }
    }

    /// Unsaved marks (taken with no job) and the prompt to move them into
    /// the job that was just opened.
    pub(super) fn dib_move_prompt(&mut self, ctx: &egui::Context, now: f64) {
        // Temp mode records to the calibration file: ask once back on a meter mode
        if !self.dib.move_ask
            || self.job_ui.editing
            || self.dib.resume_prompt
            || self.metermode == MeterMode::Temp
        {
            return;
        }
        let n = self.dib.marks.iter().filter(|m| m.unsaved).count();
        if n == 0 || !self.job_saves() || self.job.wo.is_empty() {
            self.dib.move_ask = false;
            return;
        }
        let wo = self.job.wo.clone();
        let mut answer: Option<bool> = None;
        egui::Modal::new(egui::Id::new("move_unsaved")).show(ctx, |ui| {
            ui.set_width(400.0);
            ui.label(
                RichText::new(crate::trf!(
"Move {n} unsaved reading{} into {wo}?", "¿Mover {n} lectura{} sin guardar a {wo}?",
                    if n == 1 { "" } else { "s" }
                ))
                .size(17.0)
                .strong()
                .color(YELLOW),
            );
            ui.label(
                RichText::new(crate::brand::tr("They were marked with no job open. Move saves them in this job's file with their own times; Leave keeps them unsaved until you close RailMeter.", "Se marcaron sin un trabajo abierto. Mover las guarda en el archivo de este trabajo con sus propias horas; Dejar las mantiene sin guardar hasta que cierres el programa."))
                    .small()
                    .color(DIM),
            );
            ui.add_space(8.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                // no Enter here: the Enter that finished typing the job would answer it
                if ui.add(egui::Button::new(crate::brand::ink(RichText::new(crate::brand::tr("Move", "Mover")), true)).fill(BLUE_BTN)).clicked() {
                    answer = Some(true);
                }
                if ui.button(crate::brand::tr("Leave", "Dejar")).clicked() {
                    answer = Some(false);
                }
            });
        });
        if ui_escape(ctx) {
            answer = Some(false);
        }
        match answer {
            Some(true) => {
                self.dib.move_ask = false;
                self.dib_move_unsaved(now);
            }
            Some(false) => self.dib.move_ask = false,
            None => {}
        }
    }

    fn dib_move_unsaved(&mut self, now: f64) {
        if self.metermode == MeterMode::Temp {
            return; // job_csv_path is the calibration file in Temp
        }
        let path = self.job_csv_path();
        let (wo, dev) = (self.job.wo.clone(), self.job.device.clone());
        let recs: Vec<super::store::Rec> = self
            .dib
            .marks
            .iter()
            .filter(|m| m.unsaved)
            .map(|m| super::store::Rec {
                ts: m.ts,
                ts_raw: m.ts_raw.clone(),
                kind: "mark".into(),
                mode: m.mode.clone(),
                value: m.value,
                unit: m.unit.clone(),
                shown: m.shown.clone(),
                line: m.line.clone(),
                note: m.note.clone(),
                diode_type: m.diode_type.clone(),
                wo: wo.clone(),
                device: dev.clone(),
                edited: m.edited.clone(),
            })
            .collect();
        let n = recs.len();
        if let Err(e) = self.job_ui.recorder.add_rows(&path, recs) {
            self.dib_toast(
                crate::trf!(
                    "⚠ Could not move the readings: {e}",
                    "⚠ No se pudieron mover las lecturas: {e}"
                ),
                now,
            );
            return;
        }
        self.dib.marks_gen += 1;
        for m in self.dib.marks.iter_mut().filter(|m| m.unsaved) {
            m.unsaved = false;
            m.wo = wo.clone();
            m.device = dev.clone();
            m.file = path.clone();
        }
        self.job_ui.saved = false;
        self.dib_toast(
            crate::trf!(
                "Moved {n} reading{} into {wo}",
                "Movidas {n} lectura{} a {wo}",
                if n == 1 { "" } else { "s" }
            ),
            now,
        );
    }
}

fn ui_escape(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.key_pressed(Key::Escape))
}
