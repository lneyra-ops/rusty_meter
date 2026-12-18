//! Jobs (work order + device) and always-on, crash-safe recording.
//!
//! Readings go to `<folder>/<WO>_<device>_<date>.xlsx`: one automatic row per
//! interval plus marked rows. Marked rows are saved at once, automatic rows
//! at least every 5 s; the file is always replaced whole (never half-written).

use std::io;

use super::store::Rec;
use std::path::{Path, PathBuf};

use chrono::{Datelike, Local, NaiveDate};
use serde::{Deserialize, Serialize};

pub const WO_PREFIX: &str = crate::brand::WO_PREFIX;
pub const WO_DIGITS: usize = 6;

/// Persistent job settings and the job that is open now.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct JobSettings {
    /// Work order (BMP-WO-007307) or a misc id (MISC-261128-01). Empty = no job.
    pub wo: String,
    pub device: String,
    /// Folder for recordings and reports. Empty = Documents\RustyMeter.
    pub folder: String,
    /// Record on start and keep recording.
    pub rec_on: bool,
    /// One automatic row every this many ms.
    pub rec_every_ms: u64,
    /// The app closed normally last time (used for the crash prompt).
    pub clean_exit: bool,
    /// Diode: measuring Direct (black probe on ground) instead of Indirect.
    pub diode_direct: bool,
    /// Auto-Mark: save a reading by itself once it holds steady.
    pub auto_mark: bool,
    /// Mini window instead of the full window.
    pub mini: bool,
    /// Mini window: always on top.
    pub pinned: bool,
    /// Mini window: compact view (reading only).
    pub compact: bool,
    /// Graph memory in seconds (10 min / 1 h / 8 h).
    pub keep_secs: u64,
    pub rows_per_page: usize,
    pub wo_prefix: String,
    pub wo_digits: usize,
    /// "en", "en+es" or "es"
    pub report_lang: String,
    pub report_shop: String,
    /// 0 = job change + app close, 1 = job change only, 2 = only when I press Save
    pub report_when: u8,
    pub net_copy: bool,
    pub net_folder: String,
    /// 0 = forever, else days to keep CSV files
    pub keep_csv_days: u32,
    pub crash_prompt: bool,
    pub start_pinned: bool,
    /// Recording is switched on every time the app starts.
    pub rec_on_start: bool,
    /// Full window size to come back to after the mini window.
    pub full_size: Option<(f32, f32)>,
    /// Global hotkeys on, and (action, keys) pairs.
    pub hotkeys_on: bool,
    pub hotkeys: Vec<(String, String)>,
}

impl Default for JobSettings {
    fn default() -> Self {
        Self {
            wo: String::new(),
            device: String::new(),
            folder: String::new(),
            rec_on: true,
            rec_every_ms: 1000,
            rec_on_start: true,
            full_size: None,
            hotkeys_on: true,
            hotkeys: super::hotkeys::default_keys(),
            clean_exit: true,
            diode_direct: false,
            mini: false,
            pinned: true,
            compact: false,
            keep_secs: 3600,
            auto_mark: true,
            rows_per_page: 10,
            wo_prefix: WO_PREFIX.to_owned(),
            wo_digits: WO_DIGITS,
            report_lang: crate::brand::REPORT_LANG.to_owned(),
            report_shop: crate::brand::REPORT_SHOP.to_owned(),
            report_when: 0,
            net_copy: false,
            net_folder: String::new(),
            keep_csv_days: 0,
            crash_prompt: true,
            start_pinned: true,
        }
    }
}

impl JobSettings {
    pub fn folder_path(&self) -> PathBuf {
        if self.folder.trim().is_empty() {
            default_folder()
        } else {
            PathBuf::from(self.folder.trim())
        }
    }
    pub fn is_misc(&self) -> bool {
        is_misc_id(&self.wo)
    }
}

/// `Documents\RustyMeter` (Windows) or `~/Documents/RustyMeter`.
pub fn default_folder() -> PathBuf {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join("Documents").join(crate::brand::DOCS_DIR)
}

/// "7307" -> "BMP-WO-007307"; "bmp-wo-7307" -> "BMP-WO-007307".
/// Returns the text unchanged (upper-cased) when it is not a work order number.
#[cfg(test)]
pub fn fix_wo(input: &str) -> String {
    fix_wo_with(input, WO_PREFIX, WO_DIGITS)
}

/// Like `fix_wo` with your own prefix and number of digits.
pub fn fix_wo_with(input: &str, prefix: &str, digits_n: usize) -> String {
    let prefix = prefix.trim().to_uppercase();
    let v = input.trim().to_uppercase();
    if v.is_empty() || is_misc_id(&v) {
        return v;
    }
    let squash = |s: &str| s.replace('-', "");
    let rest: String = if !prefix.is_empty() && v.starts_with(&prefix) {
        v[prefix.len()..].to_owned()
    } else if !prefix.is_empty() && squash(&v).starts_with(&squash(&prefix)) {
        squash(&v)[squash(&prefix).len()..].to_owned()
    } else {
        v.clone()
    };
    let rest = rest.trim_start_matches('-');
    let digits = rest.trim_start_matches('0');
    let digits = if digits.is_empty() && !rest.is_empty() {
        "0"
    } else {
        digits
    };
    if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) && digits.len() <= digits_n {
        return format!("{prefix}{:0>width$}", digits, width = digits_n);
    }
    v
}

/// A work order is OK when empty, BMP-WO- + 6 digits, or a misc id.
#[cfg(test)]
pub fn wo_ok(wo: &str) -> bool {
    wo_ok_with(wo, WO_PREFIX, WO_DIGITS)
}

pub fn wo_ok_with(wo: &str, prefix: &str, digits_n: usize) -> bool {
    let wo = wo.trim();
    if wo.is_empty() || is_misc_id(wo) {
        return true;
    }
    match wo.strip_prefix(prefix.trim().to_uppercase().as_str()) {
        Some(d) => d.len() == digits_n && d.chars().all(|c| c.is_ascii_digit()),
        None => false,
    }
}

/// MISC-YYMMDD-NN
pub fn is_misc_id(s: &str) -> bool {
    let Some(rest) = s.strip_prefix("MISC-") else {
        return false;
    };
    let parts: Vec<&str> = rest.split('-').collect();
    parts.len() == 2
        && parts[0].len() == 6
        && parts[0].chars().all(|c| c.is_ascii_digit())
        && parts[1].len() == 2
        && parts[1].chars().all(|c| c.is_ascii_digit())
}

/// Next free misc id for `date`, given ids already used.
pub fn next_misc_id<'a>(date: NaiveDate, used: impl IntoIterator<Item = &'a str>) -> String {
    let prefix = format!(
        "MISC-{:02}{:02}{:02}-",
        date.year() % 100,
        date.month(),
        date.day()
    );
    let taken: Vec<String> = used
        .into_iter()
        .filter(|u| u.starts_with(&prefix))
        .map(|u| u.to_owned())
        .collect();
    let mut n = 1;
    loop {
        let id = format!("{prefix}{n:02}");
        if !taken.contains(&id) {
            return id;
        }
        n += 1;
    }
}

/// Safe file-name part: letters, digits, '-', '.', no spaces.
pub fn file_part(s: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in s.trim().chars() {
        if c.is_alphanumeric() || c == '.' || c == '-' {
            out.push(c);
            dash = false;
        } else if !dash && !out.is_empty() {
            out.push('-');
            dash = true;
        }
    }
    out.trim_matches('-').chars().take(60).collect()
}

/// `<WO>_<device>_<date>.xlsx`, `<WO>_<date>.xlsx`, or `NO-WO_<date>.xlsx`.
pub fn csv_name(wo: &str, device: &str, date: NaiveDate) -> String {
    let d = date.format("%Y-%m-%d");
    let wo = file_part(wo);
    let dev = file_part(device);
    match (wo.is_empty(), dev.is_empty()) {
        (true, true) => format!("NO-WO_{d}.xlsx"),
        (true, false) => format!("NO-WO_{dev}_{d}.xlsx"),
        (false, true) => format!("{wo}_{d}.xlsx"),
        (false, false) => format!("{wo}_{dev}_{d}.xlsx"),
    }
}

/// Work order key from a recording file name ("" for NO-WO files).
pub fn wo_from_name(name: &str) -> Option<String> {
    let stem = name
        .strip_suffix(".xlsx")
        .or_else(|| name.strip_suffix(".csv"))?;
    if !super::store::is_recording_stem(stem) {
        return None;
    }
    let first = stem.split('_').next()?;
    if first == "NO-WO" {
        Some(String::new())
    } else if is_misc_id(first)
        || (first.len() >= 3
            && first.chars().any(|c| c.is_ascii_digit())
            && first.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
    {
        Some(first.to_owned())
    } else {
        None
    }
}

/// One row of a recording file.
#[derive(Clone, Debug, Default)]
pub struct Row {
    pub kind: &'static str, // "auto" | "mark"
    pub mode: String,
    pub value: f64,
    pub unit: String,
    pub shown: String,
    pub line: String,
    pub note: String,
    pub diode_type: String,
    pub wo: String,
    pub device: String,
}

impl Row {
    /// The saved form of this row, stamped with `ts`.
    pub fn to_rec(&self, ts: chrono::NaiveDateTime) -> super::store::Rec {
        use chrono::Timelike;
        // whole milliseconds, so the time reads back from Excel exactly
        let ts = ts
            .with_nanosecond(ts.nanosecond() / 1_000_000 * 1_000_000)
            .unwrap_or(ts);
        let mut r = super::store::Rec {
            kind: self.kind.to_owned(),
            mode: self.mode.clone(),
            value: self.value,
            unit: self.unit.clone(),
            shown: self.shown.clone(),
            // an Excel cell holds 32,767 characters; one longer text would
            // make every save of the day fail
            line: cap_text(&self.line),
            note: cap_text(&self.note),
            diode_type: self.diode_type.clone(),
            wo: cap_text(&self.wo),
            device: cap_text(&self.device),
            ..Default::default()
        };
        r.set_time(ts);
        r
    }
}

/// Keeps the rows of today's recording file and saves it as .xlsx:
/// marked readings at once, automatic rows at least every 5 seconds.
/// Saving runs in the background; the file is always replaced whole.
#[derive(Default)]
pub struct Recorder {
    path: Option<PathBuf>,
    rows: Vec<Rec>,
    /// Rows already in the main file on disk.
    saved: usize,
    /// Rows already in `<name>_part2` (used while the main file is locked).
    saved_part2: usize,
    /// A part2 file was merged in: delete it once the main file is saved.
    part2_merged: bool,
    dirty_at: Option<std::time::Instant>,
    worker: Option<std::thread::JoinHandle<SaveResult>>,
    /// Files closed while their last save still runs in the background.
    closing: Vec<(PathBuf, SaveDone)>,
    /// The open file exists but couldn't be read: rows go to part2 only.
    main_unread: bool,
    pub last_error: Option<String>,
    /// Time of the last row written (as saved in the file).
    pub last_written: Option<(chrono::NaiveDateTime, String)>,
}

pub const SAVE_EVERY: std::time::Duration = std::time::Duration::from_secs(5);

/// What a background save did.
struct SaveResult {
    /// Saving the main file.
    res: io::Result<()>,
    /// Rows in the save.
    n: usize,
    /// Main file locked: rows written to `<name>_part2` instead (or why not).
    part2: Option<io::Result<usize>>,
}

/// Save `rows` to `path`; when that fails (file open in Excel), put the rows
/// after `saved` in `<name>_part2` so nothing is lost. Runs off the UI thread.
/// `main_unread`: the main file exists but couldn't be read (held by another
/// program, no access): never write over it, put everything in part2.
fn save_rows(path: &Path, rows: &[Rec], saved: usize, main_unread: bool) -> SaveResult {
    let res = if main_unread {
        Err(io::Error::other("the file couldn't be opened"))
    } else {
        super::store::write_file(path, rows)
    };
    let part2 = res.as_ref().err().map(|_| {
        let extra = &rows[saved.min(rows.len())..];
        super::store::write_file(&part2_path(path), extra).map(|()| extra.len())
    });
    SaveResult {
        res,
        n: rows.len(),
        part2,
    }
}

/// Set when the last background save of a closed file has finished.
#[derive(Clone, Default)]
pub struct SaveDone(
    std::sync::Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
    /// Set when the last save failed completely (file and part2).
    std::sync::Arc<std::sync::Mutex<Option<String>>>,
);

/// Sets its flag when dropped, so a save thread that panics still sets it
/// (nothing waits forever).
struct SetOnDrop(SaveDone);

impl Drop for SetOnDrop {
    fn drop(&mut self) {
        self.0.set();
    }
}

impl SaveDone {
    fn set(&self) {
        let (m, c) = &*self.0;
        *m.lock().unwrap_or_else(|e| e.into_inner()) = true;
        c.notify_all();
    }
    fn has_error(&self) -> bool {
        self.1.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }
    pub fn is_done(&self) -> bool {
        *self.0.0.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn wait(&self) {
        let (m, c) = &*self.0;
        let mut done = m.lock().unwrap_or_else(|e| e.into_inner());
        while !*done {
            done = c.wait(done).unwrap_or_else(|e| e.into_inner());
        }
    }
}

pub fn part2_path(path: &Path) -> PathBuf {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = path
        .extension()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "xlsx".into());
    path.with_file_name(format!("{stem}_part2.{ext}"))
}

impl Recorder {
    /// Load `path` (and a leftover part2 file) when switching to it.
    pub fn ensure(&mut self, path: &Path) -> io::Result<()> {
        if self.path.as_deref() == Some(path) {
            return Ok(());
        }
        // reopened right after closing: let its last save (and any background
        // rewrite of it) finish first
        self.closing.retain(|(_, d)| !d.is_done() || d.has_error());
        for (_, d) in self.closing.iter().filter(|(p, _)| p == path) {
            d.wait();
        }
        // the file open before: save it in the background (don't wait for it
        // or for earlier saves of other files on the UI thread)
        if self.path.is_some() {
            self.close_background();
        }
        // only "not there" means a new file: any other error (a network share
        // that dropped for a moment) must not start an empty file over it
        self.main_unread = false;
        let exists = match path.try_exists() {
            Ok(b) => b,
            Err(e) => {
                // can't tell whether it is there: don't write over it
                self.last_error = Some(format!("Can't reach the file: {e}"));
                self.main_unread = true;
                true
            }
        };
        let mut rows = if self.main_unread {
            Vec::new()
        } else if exists {
            match super::store::try_read_file(path) {
                Ok(r) => r,
                Err(e) if e.kind() != io::ErrorKind::InvalidData => {
                    // held by another program, no access: keep it as it is and
                    // record into <name>_part2 (merged back the next time)
                    self.last_error = Some(format!("Can't open the file ({e}); saving to part2"));
                    self.main_unread = true;
                    Vec::new()
                }
                Err(e) => {
                    // never overwrite a file we could not read: move it aside
                    self.quarantine(path, &e);
                    if path.is_file() {
                        // an unreadable file that could not be moved (locked):
                        // don't record over it – the next row tries again
                        return Err(e);
                    }
                    Vec::new()
                }
            }
        } else {
            Vec::new()
        };
        self.saved = rows.len();
        let p2 = part2_path(path);
        if p2.exists() {
            // left over from a time the main file was locked: merge it back
            match super::store::try_read_file(&p2) {
                Ok(r) => rows.extend(r),
                Err(e) => self.quarantine(&p2, &e),
            }
            rows.sort_by(|a, b| a.ts_raw.cmp(&b.ts_raw));
            rows.dedup_by(|a, b| a.ts_raw == b.ts_raw && a.kind == b.kind);
            self.part2_merged = true;
            let now = std::time::Instant::now();
            self.dirty_at = Some(now.checked_sub(SAVE_EVERY).unwrap_or(now));
        }
        self.saved_part2 = 0;
        self.rows = rows;
        self.path = Some(path.to_path_buf());
        Ok(())
    }

    /// Rename an unreadable recording file to `<name>.unreadable-<HHMMSS>.xlsx`
    /// (same folder) so it is kept and not overwritten; sets `last_error`.
    /// If it cannot be moved (e.g. locked) the error is still reported and the
    /// normal locked-file fallback (part2) takes over when saving.
    fn quarantine(&mut self, path: &Path, why: &io::Error) {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if !path.is_file() {
            return; // not a file at all (the save will report it)
        }
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let aside = path.with_file_name(format!(
            "{stem}.unreadable-{}.xlsx",
            Local::now().format("%H%M%S")
        ));
        self.last_error = Some(match std::fs::rename(path, &aside) {
            Ok(()) => format!(
                "Could not read {name} ({why}); kept as {} and started a new file",
                aside
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            ),
            Err(e) => format!("Could not read {name} ({why}) and could not move it aside ({e})"),
        });
    }

    pub fn write(&mut self, path: &Path, row: &Row) -> io::Result<()> {
        self.ensure(path)?;
        let rec = row.to_rec(unique_after(
            Local::now().naive_local(),
            self.rows.last().and_then(|r| r.ts),
        ));
        self.last_written = rec.ts.map(|t| (t, rec.ts_raw.clone()));
        self.rows.push(rec);
        if self.dirty_at.is_none() {
            self.dirty_at = Some(std::time::Instant::now());
        }
        if row.kind == "mark" {
            // Save right away, but in the background: waiting for the whole
            // day's file to be rewritten made the app stutter on every Mark.
            let now = std::time::Instant::now();
            self.dirty_at = Some(now.checked_sub(SAVE_EVERY).unwrap_or(now));
        }
        self.tick();
        // The row is in memory now and every later save (or the part2
        // fallback) includes it: a problem with the file is shown by
        // `last_error`, it doesn't make this row "unsaved".
        Ok(())
    }

    /// Call often: finishes a background save and starts the next one when due.
    pub fn tick(&mut self) {
        self.collect(false);
        if self.dirty_at.is_some_and(|t| t.elapsed() >= SAVE_EVERY) {
            self.save(false);
        }
    }

    /// Start a background save of anything not saved yet (never waits).
    pub fn flush(&mut self) {
        self.collect(false);
        if self.path.is_some() && self.saved < self.rows.len() {
            self.save(false);
        }
    }

    /// Result of a finished background save.
    fn collect(&mut self, wait: bool) {
        let done = self.worker.as_ref().is_some_and(|w| w.is_finished());
        if !(done || (wait && self.worker.is_some())) {
            return;
        }
        let Some(w) = self.worker.take() else { return };
        let r = w.join().unwrap_or(SaveResult {
            res: Err(io::Error::other("save thread stopped")),
            n: 0,
            part2: None,
        });
        let Some(path) = self.path.clone() else {
            return;
        };
        match r.res {
            Ok(()) => {
                self.saved = r.n;
                self.last_error = None;
                if self.saved_part2 > 0 || self.part2_merged {
                    let _ = std::fs::remove_file(part2_path(&path));
                    self.saved_part2 = 0;
                    self.part2_merged = false;
                }
            }
            Err(e) => {
                let name = part2_path(&path)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                match r.part2 {
                    Some(Ok(n)) => {
                        self.saved_part2 = n;
                        self.last_error = Some(format!("{e} – saving to {name} meanwhile"));
                    }
                    Some(Err(e2)) => self.last_error = Some(format!("{e}; {e2}")),
                    None => self.last_error = Some(e.to_string()),
                }
            }
        }
        if self.saved >= self.rows.len() {
            self.dirty_at = None;
        }
    }

    /// Start saving the file. `now` = save even if a save is running (waits).
    fn save(&mut self, now: bool) {
        if self.worker.is_some() {
            if !now {
                return;
            }
            self.collect(true);
        }
        let Some(path) = self.path.clone() else {
            return;
        };
        if self.saved >= self.rows.len() && self.dirty_at.is_none() {
            return;
        }
        let rows = self.rows.clone();
        let saved = self.saved;
        let unread = self.main_unread;
        self.dirty_at = None;
        let handle = std::thread::spawn(move || save_rows(&path, &rows, saved, unread));
        self.worker = Some(handle);
        if now {
            self.collect(true);
        }
    }

    /// Add finished rows with their own times (unsaved marks moved into a
    /// job) and save them in the background right away.
    pub fn add_rows(&mut self, path: &Path, recs: Vec<Rec>) -> io::Result<()> {
        self.ensure(path)?;
        self.collect(true); // a save in flight would bring back its own row count
        self.rows.extend(recs.into_iter().map(|mut r| {
            // whole milliseconds, like every other row, so it reads back the same
            if let Some(t) = r.ts {
                use chrono::Timelike;
                r.set_time(
                    t.with_nanosecond(t.nanosecond() / 1_000_000 * 1_000_000)
                        .unwrap_or(t),
                );
            }
            r
        }));
        self.rows.sort_by(|a, b| a.ts_raw.cmp(&b.ts_raw));
        // older rows now sit between saved ones: the whole file is out of date
        self.saved = 0;
        let now = std::time::Instant::now();
        self.dirty_at = Some(now.checked_sub(SAVE_EVERY).unwrap_or(now));
        self.tick();
        Ok(())
    }

    /// (file, (device, readings, marked)) of the open recording, from memory:
    /// that file changes every few seconds, so reading it from disk again
    /// on every job-list refresh would stall the window more as the day grows.
    pub fn live_stats(&self) -> Option<(PathBuf, (String, u64, u64))> {
        let path = self.path.clone()?;
        let marked = self.rows.iter().filter(|r| r.kind == "mark").count() as u64;
        let device = self
            .rows
            .iter()
            .rev()
            .find(|r| !r.device.is_empty())
            .map(|r| r.device.clone())
            .unwrap_or_default();
        Some((path, (device, self.rows.len() as u64, marked)))
    }

    /// Change rows of `path` in memory when it is the file being recorded
    /// (the normal background save writes it, at once). `f` returns how many
    /// rows it changed. None = not the open file (or it couldn't be read).
    pub fn edit_open(
        &mut self,
        path: &Path,
        f: impl FnOnce(&mut Vec<Rec>) -> usize,
    ) -> Option<usize> {
        if self.path.as_deref() != Some(path) || self.main_unread {
            return None;
        }
        let before = self.rows.len();
        let n = f(&mut self.rows);
        // deleted rows were already in the file: keep part2's start right
        self.saved = self
            .saved
            .saturating_sub(before.saturating_sub(self.rows.len()));
        if n > 0 {
            let now = std::time::Instant::now();
            self.dirty_at = Some(now.checked_sub(SAVE_EVERY).unwrap_or(now));
            let _ = self.checkpoint();
        }
        Some(n)
    }

    /// Run `job` (rewrites files on disk that are not being recorded) on a
    /// background thread after any pending save of those files. Opening one of
    /// `paths` again waits until it is done.
    pub fn rewrite_background(
        &mut self,
        paths: &[PathBuf],
        job: impl FnOnce() + Send + 'static,
    ) -> SaveDone {
        let waits: Vec<SaveDone> = self
            .closing
            .iter()
            .filter(|(p, _)| paths.contains(p))
            .map(|(_, d)| d.clone())
            .collect();
        let done = SaveDone::default();
        let guard = SetOnDrop(done.clone());
        std::thread::spawn(move || {
            let _guard = guard;
            for w in waits {
                w.wait();
            }
            job();
        });
        for p in paths {
            self.closing.push((p.clone(), done.clone()));
        }
        done
    }

    /// Save everything now and forget the file (next write loads it again).
    pub fn close(&mut self) {
        self.close_background().wait();
        // files closed a moment ago may still be saving: callers rewrite
        // files on disk next, so every one must be final
        for (_, d) in std::mem::take(&mut self.closing) {
            d.wait();
        }
    }

    /// Forget the file at once and save what is left of it in the background
    /// (never waits). The returned flag is set once the file is complete on
    /// disk; opening the same file again waits for it.
    pub fn close_background(&mut self) -> SaveDone {
        let done = SaveDone::default();
        let worker = self.worker.take();
        let rows = std::mem::take(&mut self.rows);
        let saved = self.saved;
        let had_part2 = self.saved_part2 > 0 || self.part2_merged;
        let unread = self.main_unread;
        self.saved = 0;
        self.saved_part2 = 0;
        self.part2_merged = false;
        self.dirty_at = None;
        let Some(path) = self.path.take() else {
            if let Some(w) = worker {
                let _ = w.join();
            }
            done.set();
            return done;
        };
        self.closing.retain(|(_, d)| !d.is_done() || d.has_error());
        self.closing.push((path.clone(), done.clone()));
        let flag = SetOnDrop(done.clone());
        std::thread::spawn(move || {
            let _flag = flag;
            let mut saved = saved;
            let mut part2 = had_part2;
            let mut ok = true;
            if let Some(w) = worker
                && let Ok(r) = w.join()
            {
                ok = r.res.is_ok();
                if ok {
                    saved = r.n;
                } else if let Some(Ok(_)) = r.part2 {
                    part2 = true;
                }
            }
            if saved < rows.len() || !ok {
                let r = save_rows(&path, &rows, saved, unread);
                ok = r.res.is_ok();
                if !ok {
                    log::warn!(
                        "could not save {} on close: {:?}",
                        path.display(),
                        r.res.as_ref().err()
                    );
                    // neither the file nor its part2 could be written: tell
                    // the user (the rows are lost otherwise without a word)
                    if !matches!(r.part2, Some(Ok(_))) {
                        let name = path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        *_flag.0.1.lock().unwrap_or_else(|e| e.into_inner()) = Some(format!(
                            "⚠ Could not save the last readings of {name}: {}",
                            r.res.err().map(|e| e.to_string()).unwrap_or_default()
                        ));
                    }
                }
            }
            if ok && part2 {
                let _ = std::fs::remove_file(part2_path(&path));
            }
        });
        done
    }

    /// Save everything recorded so far in the background and keep the file
    /// open (recording goes on). The flag is set once those rows are on disk.
    pub fn checkpoint(&mut self) -> SaveDone {
        let done = SaveDone::default();
        let Some(path) = self.path.clone() else {
            done.set();
            return done;
        };
        // a save already running may not hold the newest rows: this one
        // starts after it and replaces it
        let prev = self.worker.take();
        let rows = self.rows.clone();
        let saved = self.saved;
        let unread = self.main_unread;
        self.dirty_at = None;
        let flag = SetOnDrop(done.clone());
        self.worker = Some(std::thread::spawn(move || {
            let _flag = flag;
            if let Some(p) = prev {
                let _ = p.join();
            }
            save_rows(&path, &rows, saved, unread)
        }));
        done
    }

    /// Messages of closed files whose last save failed (taken once).
    pub fn take_close_errors(&mut self) -> Vec<String> {
        self.closing
            .iter()
            .filter(|(_, d)| d.is_done())
            .filter_map(|(_, d)| d.1.lock().unwrap_or_else(|e| e.into_inner()).take())
            .collect::<Vec<_>>()
    }

    /// A file is open for recording.
    pub fn is_open(&self) -> bool {
        self.path.is_some()
    }

    /// A save is still running (this file, or one closed a moment ago).
    pub fn busy(&self) -> bool {
        self.worker.is_some() || self.saving_closed()
    }

    /// A file closed a moment ago is still being saved.
    pub fn saving_closed(&self) -> bool {
        self.closing.iter().any(|(_, d)| !d.is_done())
    }
}

/// `t` in whole milliseconds, and later than `last`: the time is a row's
/// key (rename, edit, delete), so two readings marked in the same
/// millisecond must not share it.
pub fn unique_after(
    t: chrono::NaiveDateTime,
    last: Option<chrono::NaiveDateTime>,
) -> chrono::NaiveDateTime {
    use chrono::Timelike;
    let t = t
        .with_nanosecond(t.nanosecond() / 1_000_000 * 1_000_000)
        .unwrap_or(t);
    match last {
        Some(l) if t <= l => {
            let l = l
                .with_nanosecond(l.nanosecond() / 1_000_000 * 1_000_000)
                .unwrap_or(l);
            l + chrono::Duration::milliseconds(1)
        }
        _ => t,
    }
}

/// At most 2,000 characters (far below Excel's per-cell limit).
fn cap_text(s: &str) -> String {
    match s.char_indices().nth(2000) {
        Some((i, _)) => s[..i].to_owned(),
        None => s.to_owned(),
    }
}

/// A job found in the recordings folder (for Open job).
#[derive(Clone, Debug)]
pub struct JobInfo {
    pub wo: String,
    pub device: String,
    pub last: chrono::DateTime<Local>,
    pub readings: u64,
    pub marked: u64,
}

/// Scan `folder` for recording files and group them by job, newest first.
pub fn scan_jobs(folder: &Path) -> Vec<JobInfo> {
    scan_jobs_live(folder, None)
}

/// scan_jobs, taking the open recording's numbers from memory (`live`).
pub fn scan_jobs_live(folder: &Path, live: Option<(PathBuf, (String, u64, u64))>) -> Vec<JobInfo> {
    let mut jobs: Vec<JobInfo> = Vec::new();
    let Ok(dir) = std::fs::read_dir(folder) else {
        return jobs;
    };
    for entry in dir.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(wo) = wo_from_name(&name) else {
            continue;
        };
        if wo.is_empty() {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        let last: chrono::DateTime<Local> = meta
            .modified()
            .map(chrono::DateTime::<Local>::from)
            .unwrap_or_else(|_| Local::now());
        let (device, readings, marked) = {
            let p = entry.path();
            // leftover part2 next to its main file: the main file's entry covers both
            if name.contains("_part2.") && folder.join(name.replace("_part2.", ".")).exists() {
                continue;
            }
            let p2 = part2_path(&p);
            if let Some((_, stats)) = live.as_ref().filter(|(lp, _)| lp == &p) {
                stats.clone()
            } else if live.as_ref().is_some_and(|(lp, _)| part2_path(lp) == p) {
                continue; // the open file's rows in memory include its part2
            } else if !name.contains("_part2.") && p2.exists() {
                read_job_files_merged(&p, &p2)
            } else {
                read_job_file_cached(&p, &meta)
            }
        };
        match jobs.iter_mut().find(|j| j.wo == wo) {
            Some(j) => {
                j.readings += readings;
                j.marked += marked;
                if last > j.last {
                    j.last = last;
                    if !device.is_empty() {
                        j.device = device;
                    }
                } else if j.device.is_empty() {
                    j.device = device;
                }
            }
            None => jobs.push(JobInfo {
                wo,
                device,
                last,
                readings,
                marked,
            }),
        }
    }
    jobs.sort_by_key(|j| std::cmp::Reverse(j.last));
    jobs
}

/// (device, readings, marked) from one recording file.
/// read_job_file, remembered per file until its size or time changes.
fn read_job_file_cached(path: &Path, meta: &std::fs::Metadata) -> (String, u64, u64) {
    use std::collections::HashMap;
    use std::sync::Mutex;
    type Key = (std::time::SystemTime, u64);
    type Entry = (Key, (String, u64, u64));
    static CACHE: Mutex<Option<HashMap<PathBuf, Entry>>> = Mutex::new(None);
    let key: Key = (meta.modified().unwrap_or(std::time::UNIX_EPOCH), meta.len());
    if let Ok(mut c) = CACHE.lock() {
        let map = c.get_or_insert_with(HashMap::new);
        if let Some((k, v)) = map.get(path) {
            if *k == key {
                return v.clone();
            }
        }
        let v = read_job_file(path);
        map.insert(path.to_path_buf(), (key, v.clone()));
        return v;
    }
    read_job_file(path)
}

/// Main file plus leftover part2, de-duplicated like `report::job_rows`.
fn read_job_files_merged(main: &Path, p2: &Path) -> (String, u64, u64) {
    let mut rows = super::store::read_file(main);
    rows.extend(super::store::read_file(p2));
    job_stats(rows)
}

fn read_job_file(path: &Path) -> (String, u64, u64) {
    job_stats(super::store::read_file(path))
}

fn job_stats(mut rows: Vec<Rec>) -> (String, u64, u64) {
    rows.sort_by(|a, b| a.ts_raw.cmp(&b.ts_raw));
    rows.dedup_by(|a, b| a.ts_raw == b.ts_raw && a.kind == b.kind);
    let m = rows.iter().filter(|r| r.kind == "mark").count() as u64;
    let device = rows
        .iter()
        .rev()
        .find(|r| !r.device.is_empty())
        .map(|r| r.device.clone())
        .unwrap_or_default();
    (device, rows.len() as u64, m)
}

/// Job search for Open job: number ("7270"), text, or device.
pub fn job_matches(j: &JobInfo, query: &str, scope: SearchScope) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return true;
    }
    let in_wo = || {
        let wo = j.wo.to_lowercase();
        if wo.contains(&q) {
            return true;
        }
        let qd: String = q.trim_start_matches("bmp-wo-").chars().collect();
        if !qd.is_empty() && qd.chars().all(|c| c.is_ascii_digit()) {
            let digits: String = j.wo.chars().filter(|c| c.is_ascii_digit()).collect();
            return digits
                .trim_start_matches('0')
                .contains(qd.trim_start_matches('0'));
        }
        false
    };
    let in_dev = || j.device.to_lowercase().contains(&q);
    match scope {
        SearchScope::All => in_wo() || in_dev(),
        SearchScope::WorkOrder => in_wo(),
        SearchScope::Device => in_dev(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SearchScope {
    #[default]
    All,
    WorkOrder,
    Device,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(sec: u32, kind: &str) -> Rec {
        let mut r = Rec {
            kind: kind.into(),
            mode: "VDC".into(),
            value: 1.0,
            device: "Dev".into(),
            ..Default::default()
        };
        let t = chrono::NaiveDate::from_ymd_opt(2026, 11, 28)
            .unwrap()
            .and_hms_opt(8, 0, sec)
            .unwrap();
        r.set_time(t);
        r
    }

    #[test]
    fn moved_marks_keep_their_own_time() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("BMP-WO-000124_X_2026-11-30.xlsx");
        let mut rec = Recorder::default();
        let row = Row {
            kind: "auto",
            wo: "BMP-WO-000124".into(),
            ..Default::default()
        };
        rec.write(&path, &row).unwrap();
        let mut old = Rec {
            kind: "mark".into(),
            wo: "BMP-WO-000124".into(),
            ..Default::default()
        };
        old.set_time(
            chrono::NaiveDateTime::parse_from_str(
                "2020-01-01 09:00:00.000",
                super::super::store::TS_FMT,
            )
            .unwrap(),
        );
        rec.add_rows(&path, vec![old]).unwrap();
        rec.close();
        let rows = super::super::store::read_file(&path);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].ts_raw, "2020-01-01 09:00:00.000"); // oldest first in the app
        assert_eq!(rows[0].kind, "mark");
    }

    #[test]
    fn scan_jobs_takes_the_open_file_from_memory() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("BMP-WO-000123_iPad_2026-11-30.xlsx");
        let mut rec = Recorder::default();
        for kind in ["auto", "mark", "auto"] {
            let row = Row {
                kind,
                wo: "BMP-WO-000123".into(),
                device: "iPad".into(),
                ..Default::default()
            };
            rec.write(&path, &row).unwrap();
        }
        // the save runs in the background: wait for the file, not for its rows
        for _ in 0..200 {
            if path.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
            rec.tick();
        }
        // the disk may still be behind; the list must show what was recorded
        let jobs = scan_jobs_live(dir.path(), rec.live_stats());
        let j = jobs.iter().find(|j| j.wo == "BMP-WO-000123").unwrap();
        assert_eq!((j.readings, j.marked, j.device.as_str()), (3, 1, "iPad"));
        rec.close();
    }

    #[test]
    fn scan_jobs_does_not_double_count_part2() {
        let dir = tempfile::tempdir().unwrap();
        let main = dir.path().join("BMP-WO-000001_Dev_2026-11-28.xlsx");
        let rows: Vec<Rec> = (0..5).map(|i| rec(i, "auto")).collect();
        super::super::store::write_file(&main, &rows).unwrap();
        let p2 = part2_path(&main);
        super::super::store::write_file(&p2, &rows[2..]).unwrap();
        let jobs = scan_jobs(dir.path());
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].readings, 5);
        assert_eq!(jobs[0].device, "Dev");
    }

    #[test]
    fn ensure_moves_unreadable_file_aside() {
        let dir = tempfile::tempdir().unwrap();
        let main = dir.path().join("BMP-WO-000001_Dev_2026-11-28.xlsx");
        std::fs::write(&main, b"this is not a workbook").unwrap();
        let mut rec = Recorder::default();
        rec.ensure(&main).unwrap();
        assert!(!main.exists());
        assert!(
            rec.last_error
                .as_deref()
                .unwrap_or("")
                .contains("unreadable-")
        );
        let kept = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".unreadable-"))
            .count();
        assert_eq!(kept, 1);
        assert!(rec.rows.is_empty());
    }

    #[cfg(feature = "edgar")]
    #[test]
    fn rsr_work_orders_use_their_own_prefix() {
        assert_eq!(fix_wo("7307"), "RSR-OT-007307");
        assert_eq!(fix_wo(" rsr-ot-7307 "), "RSR-OT-007307");
        assert!(wo_ok("RSR-OT-007307"));
        assert!(!wo_ok("RSR-OT-7307"));
        assert!(wo_ok("MISC-261128-02"));
    }

    #[cfg(not(feature = "edgar"))]
    #[test]
    fn fixes_work_orders() {
        assert_eq!(fix_wo("7307"), "BMP-WO-007307");
        assert_eq!(fix_wo(" bmp-wo-7307 "), "BMP-WO-007307");
        assert_eq!(fix_wo("BMP-WO-007307"), "BMP-WO-007307");
        assert_eq!(fix_wo("007400"), "BMP-WO-007400");
        assert_eq!(fix_wo("74A"), "74A");
        assert_eq!(fix_wo("1234567"), "1234567");
        assert_eq!(fix_wo(""), "");
        assert_eq!(fix_wo("misc-261128-01"), "MISC-261128-01");
        assert_eq!(fix_wo("bmpwo7307"), "BMP-WO-007307");
        assert_eq!(fix_wo_with("55", "RL-", 4), "RL-0055");
    }

    #[cfg(not(feature = "edgar"))]
    #[test]
    fn checks_work_orders() {
        assert!(wo_ok(""));
        assert!(wo_ok("BMP-WO-007307"));
        assert!(wo_ok("MISC-261128-02"));
        assert!(!wo_ok("BMP-WO-7307"));
        assert!(!wo_ok("74A"));
    }

    #[test]
    fn misc_ids_count_up() {
        let d = NaiveDate::from_ymd_opt(2026, 11, 28).unwrap();
        assert_eq!(next_misc_id(d, []), "MISC-261128-01");
        assert_eq!(
            next_misc_id(d, ["MISC-261128-01", "MISC-261127-05", "MISC-261128-02"]),
            "MISC-261128-03"
        );
    }

    #[test]
    fn names_files() {
        let d = NaiveDate::from_ymd_opt(2026, 11, 28).unwrap();
        assert_eq!(
            csv_name("BMP-WO-007307", "iPhone 12 Pro", d),
            "BMP-WO-007307_iPhone-12-Pro_2026-11-28.xlsx"
        );
        assert_eq!(csv_name("", "", d), "NO-WO_2026-11-28.xlsx");
        assert_eq!(
            csv_name("BMP-WO-007307", "", d),
            "BMP-WO-007307_2026-11-28.xlsx"
        );
        assert_eq!(
            csv_name("BMP-WO-007307", "Galaxy S23 / Ultra", d),
            "BMP-WO-007307_Galaxy-S23-Ultra_2026-11-28.xlsx"
        );
        assert_eq!(
            wo_from_name("BMP-WO-007307_iPhone_2026-11-28.csv").as_deref(),
            Some("BMP-WO-007307")
        );
        assert_eq!(wo_from_name("NO-WO_2026-11-28.csv").as_deref(), Some(""));
        assert_eq!(wo_from_name("notes.csv"), None);
        assert_eq!(wo_from_name("History-export.csv"), None);
        assert_eq!(wo_from_name("BMP-WO-007307_iPhone_report.xlsx"), None);
        assert_eq!(
            wo_from_name("BMP-WO-007307_iPhone_2026-11-28.xlsx").as_deref(),
            Some("BMP-WO-007307")
        );
    }

    #[test]
    fn records_and_reopens() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir
            .path()
            .join("BMP-WO-007307_iPhone-12-Pro_2026-11-28.xlsx");
        let mut rec = Recorder::default();
        let row = Row {
            kind: "auto",
            mode: "VDC".into(),
            value: 1.5,
            unit: "V".into(),
            wo: "BMP-WO-007307".into(),
            device: "iPhone 12 Pro".into(),
            ..Default::default()
        };
        rec.write(&path, &row).unwrap();
        rec.write(
            &path,
            &Row {
                kind: "mark",
                line: "VBUS".into(),
                ..row.clone()
            },
        )
        .unwrap();
        rec.close();
        // A second recorder (app restarted) adds to the same file.
        let mut rec2 = Recorder::default();
        rec2.write(&path, &row).unwrap();
        rec2.close();
        assert_eq!(super::super::store::read_file(&path).len(), 3);
        let jobs = scan_jobs(dir.path());
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].wo, "BMP-WO-007307");
        assert_eq!(jobs[0].device, "iPhone 12 Pro");
        assert_eq!((jobs[0].readings, jobs[0].marked), (3, 1));
    }

    #[test]
    fn marks_in_the_same_millisecond_get_their_own_time() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("BMP-WO-1_2026-12-03.xlsx");
        let mut rec = Recorder::default();
        let row = Row {
            kind: "mark",
            ..Default::default()
        };
        for _ in 0..5 {
            rec.write(&path, &row).unwrap();
        }
        rec.close();
        let rows = super::super::store::read_file(&path);
        let mut ts: Vec<&str> = rows.iter().map(|r| r.ts_raw.as_str()).collect();
        let n = ts.len();
        ts.dedup();
        assert_eq!(n, 5);
        assert_eq!(ts.len(), 5, "every mark keeps its own time");
    }

    #[test]
    fn reopening_waits_for_the_background_close() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("BMP-WO-2_2026-12-03.xlsx");
        let mut rec = Recorder::default();
        let row = Row {
            kind: "auto",
            ..Default::default()
        };
        for _ in 0..2000 {
            rec.write(&path, &row).unwrap();
        }
        let done = rec.close_background();
        // opened again at once: the 2000 rows must come back, not an old file
        rec.write(&path, &row).unwrap();
        assert!(done.is_done());
        rec.close();
        assert_eq!(super::super::store::read_file(&path).len(), 2001);
        assert!(!rec.busy());
    }

    #[test]
    fn edit_open_changes_the_recorded_file_without_closing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("BMP-WO-5_2026-12-12.xlsx");
        let mut rec = Recorder::default();
        let mark = Row {
            kind: "mark",
            line: "OLD".into(),
            ..Default::default()
        };
        rec.write(&path, &mark).unwrap();
        rec.write(
            &path,
            &Row {
                kind: "auto",
                ..Default::default()
            },
        )
        .unwrap();
        rec.checkpoint().wait();
        let n = rec.edit_open(&path, |rows| {
            let mut n = 0;
            for r in rows.iter_mut().filter(|r| r.kind == "mark") {
                r.line = "NEW".into();
                n += 1;
            }
            n
        });
        assert_eq!(n, Some(1));
        assert!(rec.is_open(), "not closed");
        rec.write(
            &path,
            &Row {
                kind: "auto",
                ..Default::default()
            },
        )
        .unwrap();
        rec.close();
        let rows = super::super::store::read_file(&path);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows.iter().find(|r| r.kind == "mark").unwrap().line, "NEW");
        // another file is not the open one
        assert_eq!(rec.edit_open(&dir.path().join("other.xlsx"), |_| 1), None);
    }

    #[test]
    fn reopening_waits_for_a_background_rewrite() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("BMP-WO-6_2026-12-11.xlsx");
        let mut rec = Recorder::default();
        rec.write(
            &path,
            &Row {
                kind: "mark",
                line: "A".into(),
                ..Default::default()
            },
        )
        .unwrap();
        rec.close();
        let p2 = path.clone();
        rec.rewrite_background(std::slice::from_ref(&path), move || {
            std::thread::sleep(std::time::Duration::from_millis(300));
            let mut rows = super::super::store::read_file(&p2);
            rows[0].line = "B".into();
            super::super::store::write_file(&p2, &rows).unwrap();
        });
        // writing to it again must not start before the rewrite is done
        rec.write(
            &path,
            &Row {
                kind: "auto",
                ..Default::default()
            },
        )
        .unwrap();
        rec.close();
        let rows = super::super::store::read_file(&path);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].line, "B");
    }

    #[test]
    fn checkpoint_saves_without_closing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("BMP-WO-3_2026-12-03.xlsx");
        let mut rec = Recorder::default();
        let row = Row {
            kind: "auto",
            ..Default::default()
        };
        for _ in 0..300 {
            rec.write(&path, &row).unwrap();
        }
        rec.checkpoint().wait();
        assert_eq!(super::super::store::read_file(&path).len(), 300);
        assert!(rec.is_open());
        rec.write(&path, &row).unwrap();
        rec.close();
        assert_eq!(super::super::store::read_file(&path).len(), 301);
    }

    #[test]
    fn mark_after_unreadable_file_is_not_unsaved() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("BMP-WO-4_2026-12-10.xlsx");
        std::fs::write(&path, b"not an xlsx at all").unwrap();
        let mut rec = Recorder::default();
        let row = Row {
            kind: "mark",
            ..Default::default()
        };
        // the broken file is set aside and the mark still counts as saved
        assert!(rec.write(&path, &row).is_ok());
        assert!(rec.last_error.is_some());
        rec.close();
        assert_eq!(super::super::store::read_file(&path).len(), 1);
        let aside = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .any(|e| e.file_name().to_string_lossy().contains(".unreadable-"));
        assert!(aside, "the unreadable file is kept");
    }

    #[test]
    fn unreadable_main_file_is_never_written_over() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("BMP-WO-5_2026-12-10.xlsx");
        let mut rec = Recorder::default();
        let row = Row {
            kind: "auto",
            ..Default::default()
        };
        for _ in 0..2 {
            rec.write(&path, &row).unwrap();
        }
        rec.close();
        let rows = super::super::store::read_file(&path);
        // held by another program: everything goes to part2, main untouched
        let r = save_rows(&path, &rows[..1], 0, true);
        assert!(r.res.is_err());
        assert!(matches!(r.part2, Some(Ok(1))));
        assert_eq!(super::super::store::read_file(&path).len(), 2);
        assert_eq!(super::super::store::read_file(&part2_path(&path)).len(), 1);
    }

    #[test]
    fn unique_after_steps_past_the_last_time() {
        let t = chrono::NaiveDate::from_ymd_opt(2026, 12, 3)
            .unwrap()
            .and_hms_micro_opt(8, 0, 0, 500_400)
            .unwrap();
        assert_eq!(unique_after(t, None).format("%.3f").to_string(), ".500");
        assert_eq!(unique_after(t, Some(t)).format("%.3f").to_string(), ".501");
        let later = t + chrono::Duration::milliseconds(5);
        assert_eq!(
            unique_after(later, Some(t)),
            later - chrono::Duration::microseconds(400)
        );
    }

    #[test]
    fn merges_part2_once() {
        use super::super::store::{Rec, read_file, write_file};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("BMP-WO-000009_X_2026-11-28.xlsx");
        let t0 = chrono::NaiveDateTime::parse_from_str(
            "2026-11-28 10:00:00.000",
            "%Y-%m-%d %H:%M:%S%.3f",
        )
        .unwrap();
        let mk = |s: i64, kind: &str| {
            let mut r = Rec {
                kind: kind.into(),
                mode: "VDC".into(),
                value: 1.0,
                wo: "BMP-WO-000009".into(),
                ..Default::default()
            };
            r.set_time(t0 + chrono::Duration::seconds(s));
            r
        };
        write_file(&path, &[mk(0, "auto"), mk(1, "mark")]).unwrap();
        // left over from a locked main file: one repeated row + two new ones
        write_file(
            &part2_path(&path),
            &[mk(1, "mark"), mk(2, "auto"), mk(3, "mark")],
        )
        .unwrap();
        let mut rec = Recorder::default();
        let row = Row {
            kind: "mark",
            mode: "VDC".into(),
            value: 2.0,
            wo: "BMP-WO-000009".into(),
            ..Default::default()
        };
        rec.write(&path, &row).unwrap();
        rec.close();
        assert!(!part2_path(&path).exists());
        assert_eq!(read_file(&path).len(), 5);
        let marks = super::super::history::load_marks(dir.path());
        assert_eq!(marks.len(), 3);
    }

    #[test]
    fn rename_finds_every_mark_by_its_saved_time() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("BMP-WO-000010_X_2026-11-28.xlsx");
        let mut rec = Recorder::default();
        let mut stamps = Vec::new();
        for n in 0..200 {
            let row = Row {
                kind: "mark",
                mode: "VDC".into(),
                value: n as f64,
                wo: "BMP-WO-000010".into(),
                ..Default::default()
            };
            rec.write(&path, &row).unwrap();
            stamps.push(rec.last_written.clone().unwrap().1);
            std::thread::sleep(std::time::Duration::from_micros(370));
        }
        rec.close();
        let changed = super::super::history::rename_line(&path, &stamps, "NEW").unwrap();
        assert_eq!(changed, 200);
    }

    #[test]
    fn searches_jobs() {
        let j = JobInfo {
            wo: "BMP-WO-007270".into(),
            device: "iPhone 11".into(),
            last: Local::now(),
            readings: 0,
            marked: 0,
        };
        assert!(job_matches(&j, "7270", SearchScope::All));
        assert!(job_matches(&j, "007270", SearchScope::WorkOrder));
        assert!(job_matches(&j, "iphone", SearchScope::Device));
        assert!(!job_matches(&j, "iphone", SearchScope::WorkOrder));
        assert!(!job_matches(&j, "galaxy", SearchScope::All));
    }
}

#[cfg(test)]
mod soak {
    use super::*;
    #[test]
    #[ignore]
    fn soak_full_day() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("BMP-WO-009999_iPhone-12_2026-12-03.xlsx");
        let t0 = chrono::NaiveDateTime::parse_from_str(
            "2026-12-03 08:00:00.000",
            super::super::store::TS_FMT,
        )
        .unwrap();
        // 8 hours, a row a second, a mark every 30 s
        let rows: Vec<Rec> = (0..28_800)
            .map(|i| {
                let mut r = Rec {
                    kind: if i % 30 == 0 {
                        "mark".into()
                    } else {
                        "auto".into()
                    },
                    mode: "VDC".into(),
                    value: 1.0 + (i as f64 * 0.001).sin(),
                    unit: "VDC".into(),
                    shown: "1.00000 VDC".into(),
                    line: if i % 30 == 0 {
                        format!("PP_LINE_{}", i / 30 % 40)
                    } else {
                        String::new()
                    },
                    wo: "BMP-WO-009999".into(),
                    device: "iPhone 12".into(),
                    ..Default::default()
                };
                r.set_time(t0 + chrono::Duration::seconds(i));
                r
            })
            .collect();
        if let Ok(out) = std::env::var("SOAK_OUT") {
            // a full day for the live soak run: the job's file for today
            let today = chrono::Local::now().date_naive();
            let rows: Vec<Rec> = rows
                .iter()
                .map(|r| {
                    let mut r = r.clone();
                    let t = r.ts.unwrap();
                    r.wo = "BMP-WO-007400".into();
                    r.device = "iPad Air 4".into();
                    r.set_time(today.and_time(t.time()) - chrono::Duration::hours(8));
                    r
                })
                .collect();
            super::super::store::write_file(std::path::Path::new(&out), &rows).unwrap();
            return;
        }
        let t = std::time::Instant::now();
        super::super::store::write_file(&path, &rows).unwrap();
        let w = t.elapsed();
        let size = std::fs::metadata(&path).unwrap().len() / 1024;
        let t = std::time::Instant::now();
        let back = super::super::store::try_read_file(&path).unwrap();
        let r = t.elapsed();
        assert_eq!(back.len(), 28_800);
        // what the 30 s autosave did: close (save) + reload on the next row
        let mut rec = Recorder::default();
        rec.ensure(&path).unwrap();
        let row = Row {
            kind: "auto",
            wo: "BMP-WO-009999".into(),
            device: "iPhone 12".into(),
            ..Default::default()
        };
        rec.write(&path, &row).unwrap();
        let t = std::time::Instant::now();
        rec.close();
        let c = t.elapsed();
        let t = std::time::Instant::now();
        rec.write(&path, &row).unwrap();
        let reload = t.elapsed();
        let t = std::time::Instant::now();
        let marks = super::super::history::load_marks(dir.path());
        let lm = t.elapsed();
        let t = std::time::Instant::now();
        let rep = super::super::report::make_job_report(&super::super::report::ReportInput {
            folder: dir.path(),
            wo: "BMP-WO-009999",
            device: "iPhone 12",
            lang: "es",
            shop: "Dibary",
        });
        let rp = t.elapsed();
        rec.close();
        println!(
            "SOAK file {size} KB | write {w:?} | read {r:?} | autosave close {c:?} + reload {reload:?} | load_marks {} in {lm:?} | report {:?} in {rp:?}",
            marks.len(),
            rep.map(|p| std::fs::metadata(p).map(|m| m.len() / 1024).unwrap_or(0))
        );
    }
}
