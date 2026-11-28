//! Jobs (work order + device) and always-on, crash-safe recording.
//!
//! Every reading is written to `<folder>/<WO>_<device>_<date>.csv` as soon as
//! it is taken: one automatic row per interval plus marked rows. Each row is
//! written and flushed on its own, so a crash loses at most the row in flight.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use chrono::{Datelike, Local, NaiveDate};
use serde::{Deserialize, Serialize};

pub const WO_PREFIX: &str = "BMP-WO-";
pub const WO_DIGITS: usize = 6;
pub const CSV_HEADER: &str =
    "timestamp,kind,mode,value,unit,shown,line,note,diode_type,work_order,device\n";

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
            clean_exit: true,
            diode_direct: false,
            mini: false,
            pinned: true,
            compact: false,
            keep_secs: 3600,
            rows_per_page: 10,
            wo_prefix: WO_PREFIX.to_owned(),
            wo_digits: WO_DIGITS,
            report_lang: "en".to_owned(),
            report_shop: "Dibary Belmopan · Repair Lab".to_owned(),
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
    home.join("Documents").join("RustyMeter")
}

/// "7307" -> "BMP-WO-007307"; "bmp-wo-7307" -> "BMP-WO-007307".
/// Returns the text unchanged (upper-cased) when it is not a work order number.
#[allow(dead_code)]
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
#[allow(dead_code)]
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

/// `<WO>_<device>_<date>.csv`, `<WO>_<date>.csv`, or `NO-WO_<date>.csv`.
pub fn csv_name(wo: &str, device: &str, date: NaiveDate) -> String {
    let d = date.format("%Y-%m-%d");
    let wo = file_part(wo);
    let dev = file_part(device);
    match (wo.is_empty(), dev.is_empty()) {
        (true, true) => format!("NO-WO_{d}.csv"),
        (true, false) => format!("NO-WO_{dev}_{d}.csv"),
        (false, true) => format!("{wo}_{d}.csv"),
        (false, false) => format!("{wo}_{dev}_{d}.csv"),
    }
}

/// Work order key from a recording file name ("" for NO-WO files).
pub fn wo_from_name(name: &str) -> Option<String> {
    let stem = name.strip_suffix(".csv")?;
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

fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_owned()
    }
}

impl Row {
    pub fn to_csv(&self, ts: &chrono::DateTime<Local>) -> String {
        let fields = [
            ts.format("%Y-%m-%d %H:%M:%S%.3f").to_string(),
            self.kind.to_owned(),
            self.mode.clone(),
            if self.value.is_finite() {
                format!("{}", self.value)
            } else {
                String::new()
            },
            self.unit.clone(),
            self.shown.clone(),
            self.line.clone(),
            self.note.clone(),
            self.diode_type.clone(),
            self.wo.clone(),
            self.device.clone(),
        ];
        let mut line = fields
            .iter()
            .map(|f| csv_field(f))
            .collect::<Vec<_>>()
            .join(",");
        line.push('\n');
        line
    }
}

/// Writes rows to the job's CSV file, one write + flush per row.
#[derive(Default)]
pub struct Recorder {
    path: Option<PathBuf>,
    file: Option<File>,
    pub rows: u64,
    pub marks: u64,
    pub last_error: Option<String>,
}

impl Recorder {
    /// Open (append) `path`, writing the header when the file is new or empty.
    pub fn ensure(&mut self, path: &Path) -> io::Result<()> {
        if self.path.as_deref() == Some(path) && self.file.is_some() {
            return Ok(());
        }
        self.file = None;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut f = OpenOptions::new().create(true).append(true).open(path)?;
        if f.metadata()?.len() == 0 {
            f.write_all(CSV_HEADER.as_bytes())?;
            f.flush()?;
        }
        self.rows = 0;
        self.marks = 0;
        self.path = Some(path.to_path_buf());
        self.file = Some(f);
        Ok(())
    }

    pub fn write(&mut self, path: &Path, row: &Row) -> io::Result<()> {
        let res = self.write_to(path, row);
        if res.is_ok() {
            return res;
        }
        // The file can't be written (e.g. opened in Excel, which locks it):
        // keep recording into a second file for the same job and day.
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let alt = path.with_file_name(format!("{stem}_part2.csv"));
        let first_err = self.last_error.clone();
        match self.write_to(&alt, row) {
            Ok(()) => {
                self.last_error =
                    first_err.map(|e| format!("{e} – saving to {stem}_part2.csv meanwhile"));
                Ok(())
            }
            Err(e) => Err(e),
        }
    }

    fn write_to(&mut self, path: &Path, row: &Row) -> io::Result<()> {
        let res: io::Result<()> = (|| {
            self.ensure(path)?;
            let f = self.file.as_mut().expect("file open after ensure");
            f.write_all(row.to_csv(&Local::now()).as_bytes())?;
            f.flush()?;
            if row.kind == "mark" {
                // Marked readings also go to disk now, not only to the OS.
                f.sync_data()?;
            }
            Ok(())
        })();
        match &res {
            Ok(()) => {
                self.rows += 1;
                if row.kind == "mark" {
                    self.marks += 1;
                }
                self.last_error = None;
            }
            Err(e) => {
                self.file = None;
                self.last_error = Some(e.to_string());
            }
        }
        res
    }

    pub fn close(&mut self) {
        if let Some(f) = self.file.as_mut() {
            let _ = f.flush();
            let _ = f.sync_all();
        }
        self.file = None;
        self.path = None;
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
        let (device, readings, marked) = read_job_file_cached(&entry.path(), &meta);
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

fn read_job_file(path: &Path) -> (String, u64, u64) {
    let Ok(mut rdr) = csv::ReaderBuilder::new().flexible(true).from_path(path) else {
        return (String::new(), 0, 0);
    };
    let (mut device, mut n, mut m) = (String::new(), 0u64, 0u64);
    for rec in rdr.records().flatten() {
        n += 1;
        if rec.get(1) == Some("mark") {
            m += 1;
        }
        if let Some(d) = rec.get(10) {
            if !d.is_empty() {
                device = d.to_owned();
            }
        }
    }
    (device, n, m)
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
            "BMP-WO-007307_iPhone-12-Pro_2026-11-28.csv"
        );
        assert_eq!(csv_name("", "", d), "NO-WO_2026-11-28.csv");
        assert_eq!(
            csv_name("BMP-WO-007307", "", d),
            "BMP-WO-007307_2026-11-28.csv"
        );
        assert_eq!(
            csv_name("BMP-WO-007307", "Galaxy S23 / Ultra", d),
            "BMP-WO-007307_Galaxy-S23-Ultra_2026-11-28.csv"
        );
        assert_eq!(
            wo_from_name("BMP-WO-007307_iPhone_2026-11-28.csv").as_deref(),
            Some("BMP-WO-007307")
        );
        assert_eq!(wo_from_name("NO-WO_2026-11-28.csv").as_deref(), Some(""));
        assert_eq!(wo_from_name("notes.csv"), None);
        assert_eq!(wo_from_name("History-export.csv"), None);
    }

    #[test]
    fn csv_quotes_text() {
        let r = Row {
            kind: "mark",
            line: "PP_VDD, main".into(),
            note: "say \"hi\"".into(),
            value: 0.452,
            ..Default::default()
        };
        let s = r.to_csv(&Local::now());
        assert!(s.contains("\"PP_VDD, main\""));
        assert!(s.contains("\"say \"\"hi\"\"\""));
        assert!(s.ends_with('\n'));
    }

    #[test]
    fn records_and_reopens() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir
            .path()
            .join("BMP-WO-007307_iPhone-12-Pro_2026-11-28.csv");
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
        // A second recorder (app restarted) appends without a second header.
        let mut rec2 = Recorder::default();
        rec2.write(&path, &row).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.matches("timestamp,kind").count(), 1);
        assert_eq!(text.lines().count(), 4);
        let jobs = scan_jobs(dir.path());
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].wo, "BMP-WO-007307");
        assert_eq!(jobs[0].device, "iPhone 12 Pro");
        assert_eq!((jobs[0].readings, jobs[0].marked), (3, 1));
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
