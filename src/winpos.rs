//! Where the window was last: position, size and maximized, kept per window
//! kind (full / mini / compact) in `window.ron` next to the settings.
//!
//! Everything is in real screen pixels, because that is the one unit all
//! monitors share. A saved place is fitted to the monitors that are connected
//! now: fully inside one monitor's usable area, on another monitor when the
//! old one is gone.

use std::path::PathBuf;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

/// One window placement, in screen pixels.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Geom {
    /// Top-left of the whole window (with title bar and borders).
    pub x: i32,
    pub y: i32,
    /// Size of the inside of the window.
    pub w: i32,
    pub h: i32,
    /// What the title bar and borders add to the size.
    #[serde(default)]
    pub fw: i32,
    #[serde(default)]
    pub fh: i32,
    /// Scale of the monitor it was on (1.0 = 100 %).
    #[serde(default = "one")]
    pub scale: f32,
    #[serde(default)]
    pub maximized: bool,
}

fn one() -> f32 {
    1.0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    /// Window kind at the last close: "full", "mini" or "compact".
    #[serde(default)]
    pub last: String,
    #[serde(default)]
    pub full: Option<Geom>,
    #[serde(default)]
    pub mini: Option<Geom>,
    #[serde(default)]
    pub compact: Option<Geom>,
    /// The interface zoom at the last save (the mini window zooms with its
    /// width). The next start begins with it, so the first size allows for it.
    #[serde(default = "one")]
    pub zoom: f32,
}

impl Default for Saved {
    fn default() -> Self {
        Self {
            last: String::new(),
            full: None,
            mini: None,
            compact: None,
            zoom: 1.0,
        }
    }
}

impl Saved {
    pub fn get(&self, kind: &str) -> Option<Geom> {
        match kind {
            "full" => self.full,
            "mini" => self.mini,
            "compact" => self.compact,
            _ => None,
        }
    }
    pub fn set(&mut self, kind: &str, g: Geom) {
        match kind {
            "full" => self.full = Some(g),
            "mini" => self.mini = Some(g),
            "compact" => self.compact = Some(g),
            _ => {}
        }
    }
}

/// A connected monitor: its usable area (no taskbar / docks) in screen pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mon {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub scale: f32,
    pub primary: bool,
}

static FILE: OnceLock<Option<PathBuf>> = OnceLock::new();

/// Call once at start with the settings folder id (the eframe app id).
pub fn init(app_id: &str) {
    let _ = FILE.set(eframe::storage_dir(app_id).map(|d| d.join("window.ron")));
}

fn file() -> Option<&'static PathBuf> {
    FILE.get().and_then(|f| f.as_ref())
}

pub fn load() -> Saved {
    file()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| ron::from_str::<Saved>(&t).ok())
        .unwrap_or_default()
}

pub fn save(s: &Saved) {
    let Some(p) = file() else { return };
    let Ok(text) = ron::to_string(s) else { return };
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    // write beside and swap: a crash mid-write never leaves half a file
    let tmp = p.with_extension("ron.tmp");
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(&tmp, p);
    }
}

/// Is this a real placement (not a minimized or broken one)?
pub fn sane(g: &Geom) -> bool {
    g.w >= 120
        && g.h >= 100
        && g.w <= 20_000
        && g.h <= 20_000
        && g.x > -30_000
        && g.y > -30_000
        && g.x < 60_000
        && g.y < 60_000
        && g.scale.is_finite()
        && g.scale >= 0.5
        && g.scale <= 8.0
        && (0..=400).contains(&g.fw)
        && (0..=400).contains(&g.fh)
}

fn overlap(g: &Geom, m: &Mon) -> i64 {
    let w = (g.x + g.w + g.fw).min(m.right) - g.x.max(m.left);
    let h = (g.y + g.h + g.fh).min(m.bottom) - g.y.max(m.top);
    if w <= 0 || h <= 0 {
        0
    } else {
        w as i64 * h as i64
    }
}

/// The monitor a placement belongs to: the one holding most of it, else the
/// main monitor (the old one was unplugged), else the first.
pub fn monitor_for<'a>(g: &Geom, mons: &'a [Mon]) -> Option<&'a Mon> {
    let best = mons
        .iter()
        .map(|m| (overlap(g, m), m))
        .max_by_key(|(a, _)| *a);
    match best {
        Some((a, m)) if a > 0 => Some(m),
        _ => mons.iter().find(|m| m.primary).or_else(|| mons.first()),
    }
}

/// Fit a placement to the connected monitors: whole window inside one
/// monitor's usable area (never spilling onto the next monitor), same size on
/// screen when the monitor's scale differs. No monitors known = unchanged.
pub fn fit(g: &Geom, mons: &[Mon]) -> Geom {
    let Some(m) = monitor_for(g, mons) else {
        return *g;
    };
    let mut g = *g;
    if (m.scale - g.scale).abs() > 0.01 && g.scale > 0.0 {
        let k = m.scale / g.scale;
        let s = |v: i32| (v as f32 * k).round() as i32;
        (g.w, g.h, g.fw, g.fh) = (s(g.w), s(g.h), s(g.fw), s(g.fh));
        g.scale = m.scale;
    }
    // Windows draws an invisible resize border left, right and below: a
    // window may hang over the edge by that much and still look inside.
    let b = g.fw / 2;
    let (mw, mh) = (m.right - m.left, m.bottom - m.top);
    g.w = g.w.min(mw + 2 * b - g.fw).max(120.min(mw));
    g.h = g.h.min(mh + b - g.fh).max(100.min(mh));
    let (ow, oh) = (g.w + g.fw, g.h + g.fh);
    g.x = g.x.clamp(m.left - b, (m.right + b - ow).max(m.left - b));
    g.y = g.y.clamp(m.top, (m.bottom + b - oh).max(m.top));
    g
}

/// Ask Windows for real pixels on every monitor. winit does the same when
/// the window system starts; the monitors are read before that, and without
/// this a scaled monitor (125 %, 150 %) reports a smaller, made-up size.
pub fn dpi_aware() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::HiDpi::{
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
        };
        // SAFETY: a plain Win32 call; it fails harmlessly when already set.
        unsafe {
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
    }
}

/// Bring the main window of process `pid` to the front (restored if it was
/// minimized). Used when RailMeter is started while it is already open.
pub fn focus_process(pid: Option<u32>) {
    let Some(pid) = pid else {
        return;
    };
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{HWND, LPARAM};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            EnumWindows, GW_OWNER, GetWindow, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
            SW_RESTORE, SetForegroundWindow, ShowWindow,
        };
        struct Find {
            pid: u32,
            hwnd: HWND,
        }
        unsafe extern "system" fn each(hwnd: HWND, lp: LPARAM) -> windows_sys::core::BOOL {
            // SAFETY: lp is the &mut Find passed below, alive for the whole call.
            let find = unsafe { &mut *(lp as *mut Find) };
            let mut owner = 0u32;
            // SAFETY: plain Win32 queries on a window handle Windows gave us.
            unsafe {
                GetWindowThreadProcessId(hwnd, &mut owner);
                if owner == find.pid
                    && IsWindowVisible(hwnd) != 0
                    && GetWindow(hwnd, GW_OWNER).is_null()
                {
                    find.hwnd = hwnd;
                    return 0; // found: stop
                }
            }
            1
        }
        let mut find = Find {
            pid,
            hwnd: std::ptr::null_mut(),
        };
        // SAFETY: the callback only touches `find` during this call.
        unsafe {
            EnumWindows(Some(each), &mut find as *mut Find as LPARAM);
            if !find.hwnd.is_null() {
                if IsIconic(find.hwnd) != 0 {
                    ShowWindow(find.hwnd, SW_RESTORE);
                }
                SetForegroundWindow(find.hwnd);
            }
        }
    }
    #[cfg(not(windows))]
    log::info!("RailMeter is already open (process {pid})");
}

/// The connected monitors. Empty when they can't be listed (then nothing is
/// moved). `RAILMETER_MONITORS="l,t,r,b,scale;…"` replaces the list (tests).
pub fn monitors() -> Vec<Mon> {
    if let Ok(v) = std::env::var("RAILMETER_MONITORS") {
        return v
            .split(';')
            .enumerate()
            .filter_map(|(i, part)| {
                let n: Vec<f32> = part
                    .split(',')
                    .filter_map(|x| x.trim().parse().ok())
                    .collect();
                (n.len() >= 4).then(|| Mon {
                    left: n[0] as i32,
                    top: n[1] as i32,
                    right: n[2] as i32,
                    bottom: n[3] as i32,
                    scale: n.get(4).copied().unwrap_or(1.0),
                    primary: i == 0,
                })
            })
            .collect();
    }
    os_monitors()
}

#[cfg(not(windows))]
fn os_monitors() -> Vec<Mon> {
    Vec::new()
}

#[cfg(windows)]
fn os_monitors() -> Vec<Mon> {
    use windows_sys::Win32::Foundation::{LPARAM, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
    };
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};

    unsafe extern "system" fn each(
        mon: HMONITOR,
        _dc: HDC,
        _rect: *mut RECT,
        data: LPARAM,
    ) -> windows_sys::core::BOOL {
        // SAFETY: `data` is the &mut Vec<Mon> passed to EnumDisplayMonitors
        // below, alive for the whole (synchronous) enumeration.
        let list = unsafe { &mut *(data as *mut Vec<Mon>) };
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: plain Win32 calls with a correctly sized MONITORINFO and
        // valid out-pointers.
        unsafe {
            if GetMonitorInfoW(mon, &mut info) != 0 {
                let (mut dx, mut dy) = (96u32, 96u32);
                if GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) != 0 || dx == 0 {
                    dx = 96;
                }
                let w = info.rcWork;
                if w.right > w.left && w.bottom > w.top {
                    list.push(Mon {
                        left: w.left,
                        top: w.top,
                        right: w.right,
                        bottom: w.bottom,
                        scale: dx as f32 / 96.0,
                        primary: info.dwFlags & 1 != 0, // MONITORINFOF_PRIMARY
                    });
                }
            }
        }
        1 // keep going
    }

    let mut list: Vec<Mon> = Vec::new();
    // SAFETY: the callback only runs during this call and only touches `list`.
    unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(each),
            &mut list as *mut Vec<Mon> as LPARAM,
        );
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mon(l: i32, t: i32, r: i32, b: i32, scale: f32, primary: bool) -> Mon {
        Mon {
            left: l,
            top: t,
            right: r,
            bottom: b,
            scale,
            primary,
        }
    }
    fn g(x: i32, y: i32, w: i32, h: i32) -> Geom {
        Geom {
            x,
            y,
            w,
            h,
            fw: 16,
            fh: 39,
            scale: 1.0,
            maximized: false,
        }
    }
    // main 1920x1080 with a 48 px taskbar, second monitor to the right
    fn two() -> Vec<Mon> {
        vec![
            mon(0, 0, 1920, 1032, 1.0, true),
            mon(1920, 0, 3840, 1032, 1.0, false),
        ]
    }

    #[test]
    fn a_place_that_fits_is_kept_exactly() {
        let a = g(300, 200, 1000, 600);
        assert_eq!(fit(&a, &two()), a);
        let b = g(2500, 100, 480, 800); // on the second monitor
        assert_eq!(fit(&b, &two()), b);
        // snapped to the left edge: the invisible border hangs over by 8
        let c = g(-8, 0, 944, 993);
        assert_eq!(fit(&c, &two()), c);
    }

    #[test]
    fn a_window_across_two_monitors_goes_back_into_one() {
        // most of it on the main monitor, 300 px spilling onto the second
        let f = fit(&g(1200, 100, 1000, 600), &two());
        assert_eq!(f.x + f.w + f.fw, 1920 + 8);
        assert_eq!((f.w, f.h, f.y), (1000, 600, 100));
        // most of it on the second monitor
        let f = fit(&g(1700, 100, 1000, 600), &two());
        assert_eq!(f.x, 1920 - 8);
    }

    #[test]
    fn a_window_bigger_than_the_monitor_is_shrunk_to_it() {
        let f = fit(&g(100, 50, 2600, 1400), &two());
        assert_eq!((f.x, f.y), (-8, 0));
        assert_eq!(f.w, 1920);
        assert_eq!(f.y + f.h + f.fh, 1032 + 8);
    }

    #[test]
    fn unplugged_monitor_moves_the_window_to_the_main_one() {
        let only_main = vec![mon(0, 0, 1920, 1032, 1.0, true)];
        let f = fit(&g(2500, 100, 480, 800), &only_main);
        assert!(f.x >= -8 && f.x + f.w + f.fw <= 1920 + 8);
        assert_eq!((f.w, f.h, f.y), (480, 800, 100));
        // main monitor left of a negative-coordinate monitor that is gone
        let f = fit(&g(-1500, 300, 480, 600), &only_main);
        assert_eq!(f.x, -8);
    }

    #[test]
    fn below_a_top_dock_and_above_the_taskbar() {
        let docked = vec![mon(0, 44, 1920, 1032, 1.0, true)];
        let f = fit(&g(100, 0, 480, 2000), &docked);
        assert_eq!(f.y, 44);
        assert_eq!(f.y + f.h + f.fh, 1032 + 8);
    }

    #[test]
    fn other_scale_keeps_the_size_on_screen() {
        // saved on a 100 % monitor, only a 150 % laptop screen now
        let laptop = vec![mon(0, 0, 2880, 1728, 1.5, true)];
        let f = fit(&g(100, 100, 480, 800), &laptop);
        assert_eq!((f.w, f.h, f.fw, f.scale), (720, 1200, 24, 1.5));
    }

    #[test]
    fn no_monitor_list_changes_nothing_and_junk_is_rejected() {
        let a = g(5000, 5000, 480, 800);
        assert_eq!(fit(&a, &[]), a);
        assert!(sane(&a));
        assert!(!sane(&g(-32000, -32000, 160, 28))); // minimized on Windows
        assert!(!sane(&g(0, 0, 0, 0)));
    }

    #[test]
    fn saved_file_round_trip() {
        let mut s = Saved {
            last: "mini".into(),
            ..Default::default()
        };
        s.set("mini", g(10, 20, 480, 900));
        let t = ron::to_string(&s).unwrap();
        assert_eq!(ron::from_str::<Saved>(&t).unwrap(), s);
        assert_eq!(s.get("mini").unwrap().w, 480);
        assert!(s.get("full").is_none());
        // an older or damaged file loads as "nothing saved"
        assert!(ron::from_str::<Saved>("(last:\"x\")").is_ok());
    }
}
