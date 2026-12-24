//! Marked readings (History): read from the job CSV files, paired Diode
//! Indirect/Direct rows, and renaming a line inside its file.

use std::path::{Path, PathBuf};

use chrono::NaiveDateTime;

use super::job;

pub use super::store::TS_FMT;

#[derive(Clone, Debug, Default)]
pub struct Mark {
    /// Timestamp text exactly as written (used to find the row again).
    pub ts_raw: String,
    pub ts: Option<NaiveDateTime>,
    pub mode: String,
    pub value: f64,
    pub unit: String,
    pub shown: String,
    pub line: String,
    pub note: String,
    pub diode_type: String,
    pub wo: String,
    pub device: String,
    pub file: PathBuf,
    /// Value changed by hand: what it was ("was 4.72598 Ohm"); empty if not.
    pub edited: String,
    /// Marked with no work order or Misc job: on screen only, not in a file.
    pub unsaved: bool,
}

impl Mark {
    pub fn is_diode(&self) -> bool {
        self.mode == "Diode"
    }
    pub fn is_direct(&self) -> bool {
        self.diode_type.eq_ignore_ascii_case("Direct")
    }
    pub fn is_ol(&self) -> bool {
        !self.value.is_finite() || self.value.abs() >= 1e9 || self.shown.contains("OVERLOAD") // files from before 12-03
            || self.shown.trim() == "OL"
    }
    pub fn is_short(&self) -> bool {
        self.is_diode() && !self.is_ol() && self.value.abs() < super::dib::DIODE_SHORT_V
    }
    /// Text for tables: Diode like the meter (0.9711 V), OL for overload,
    /// else what was shown.
    pub fn display(&self) -> String {
        if self.is_ol() {
            return "OL".to_owned();
        }
        if self.is_diode() {
            return format!("{} V", super::dib::diode_text(self.value));
        }
        if self.shown.is_empty() {
            format!("{} {}", self.value, self.unit)
        } else {
            self.shown.clone()
        }
    }
}

impl Mark {
    /// display() plus " (edited)" when the value was changed by hand.
    pub fn display_tagged(&self) -> String {
        if self.edited.is_empty() {
            self.display()
        } else {
            format!("{} (edited)", self.display())
        }
    }
    pub fn shown_tagged(&self) -> String {
        if self.edited.is_empty() {
            self.shown.clone()
        } else {
            format!("{} (edited)", self.shown)
        }
    }
}

/// All marked readings in `folder`, newest first.
pub fn load_marks(folder: &Path) -> Vec<Mark> {
    let mut out = Vec::new();
    let Ok(dir) = std::fs::read_dir(folder) else {
        return out;
    };
    for entry in dir.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if job::wo_from_name(&name).is_none() {
            continue;
        }
        out.extend(read_marks_cached(&entry.path()));
    }
    out.sort_by(|a, b| b.ts_raw.cmp(&a.ts_raw));
    // a part2 file can repeat marks already in the main file
    out.dedup_by(|a, b| a.ts_raw == b.ts_raw && a.wo == b.wo);
    out
}

/// read_marks, remembered per file until its size or time changes.
fn read_marks_cached(path: &Path) -> Vec<Mark> {
    use std::collections::HashMap;
    use std::sync::Mutex;
    type Key = (std::time::SystemTime, u64);
    type Entry = (Key, Vec<Mark>);
    static CACHE: Mutex<Option<HashMap<std::path::PathBuf, Entry>>> = Mutex::new(None);
    let Ok(meta) = std::fs::metadata(path) else {
        return Vec::new();
    };
    let key: Key = (meta.modified().unwrap_or(std::time::UNIX_EPOCH), meta.len());
    if let Ok(mut c) = CACHE.lock() {
        let map = c.get_or_insert_with(HashMap::new);
        if let Some((k, v)) = map.get(path) {
            if *k == key {
                return v.clone();
            }
        }
        let v = read_marks(path);
        map.insert(path.to_path_buf(), (key, v.clone()));
        return v;
    }
    read_marks(path)
}

pub fn read_marks(path: &Path) -> Vec<Mark> {
    super::store::read_file(path)
        .into_iter()
        .filter(|r| r.kind == "mark")
        .map(|r| Mark {
            ts: r.ts,
            ts_raw: r.ts_raw,
            mode: r.mode,
            value: r.value,
            unit: r.unit,
            shown: r.shown,
            line: r.line,
            note: r.note,
            diode_type: r.diode_type,
            wo: r.wo,
            device: r.device,
            file: path.to_path_buf(),
            edited: r.edited,
            unsaved: false,
        })
        .collect()
}

/// Change the line name of the rows with these timestamps in `file`.
/// Writes a new copy next to it, then swaps it in.
pub fn rename_line(file: &Path, ts_list: &[String], new_line: &str) -> std::io::Result<usize> {
    if !file.exists() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("file not found: {}", file.display()),
        ));
    }
    let mut rows = super::store::read_file(file);
    let mut changed = 0;
    for r in rows.iter_mut() {
        if r.kind == "mark" && ts_list.iter().any(|t| t == &r.ts_raw) {
            r.line = new_line.to_owned();
            changed += 1;
        }
    }
    if changed > 0 {
        super::store::write_file(file, &rows)?;
    }
    Ok(changed)
}

/// What to do with one marked reading in its file.
#[derive(Clone)]
pub enum Change {
    /// New value, shown text, line, note, "edited" text.
    Edit {
        value: f64,
        shown: String,
        line: String,
        note: String,
        edited: String,
    },
    Delete,
}

/// Edit or delete the marked reading with this timestamp in `file`.
/// Returns how many rows changed (0 = not found).
pub fn change_mark(file: &Path, ts_raw: &str, change: &Change) -> std::io::Result<usize> {
    if !file.exists() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("file not found: {}", file.display()),
        ));
    }
    let mut rows = super::store::read_file(file);
    let changed = change_rows(&mut rows, ts_raw, change);
    if changed > 0 {
        super::store::write_file(file, &rows)?;
    }
    Ok(changed)
}

/// Edit or delete the marked reading with this timestamp in `rows`.
/// Returns how many rows changed.
pub fn change_rows(rows: &mut Vec<super::store::Rec>, ts_raw: &str, change: &Change) -> usize {
    let hit = |r: &super::store::Rec| r.kind == "mark" && r.ts_raw == ts_raw;
    let changed = rows.iter().filter(|r| hit(r)).count();
    if changed == 0 {
        return 0;
    }
    match change {
        Change::Delete => rows.retain(|r| !hit(r)),
        Change::Edit {
            value,
            shown,
            line,
            note,
            edited,
        } => {
            for r in rows.iter_mut().filter(|r| hit(r)) {
                r.value = *value;
                r.shown = shown.clone();
                r.line = line.clone();
                r.note = note.clone();
                r.edited = edited.clone();
            }
        }
    }
    changed
}

/// Split shown text like "12.5063 kOhm" into the number and its unit, and
/// the factor from that number to the stored value (kOhm → 1000).
pub fn shown_parts(m: &Mark) -> (String, String, f64) {
    if m.is_diode() {
        return (super::dib::diode_text(m.value), "V".into(), 1.0);
    }
    if m.is_ol() {
        return (String::new(), m.unit.trim().to_owned(), 1.0);
    }
    let t = m.shown.trim();
    let cut = t
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E')))
        .unwrap_or(t.len());
    let (num, unit) = (t[..cut].trim(), t[cut..].trim());
    let unit = if unit.is_empty() { m.unit.trim() } else { unit };
    let factor = match num.parse::<f64>() {
        Ok(n) if n != 0.0 && n.is_finite() && m.value.is_finite() && m.value != 0.0 => {
            10f64.powf((m.value / n).abs().log10().round())
        }
        // zero (or no number): the unit's prefix says the scale (mVDC → 0.001)
        _ => unit_prefix_factor(unit),
    };
    let num = if num.is_empty() && m.value.is_finite() {
        format!("{}", m.value / factor)
    } else {
        num.to_owned()
    };
    (num, unit.to_owned(), factor)
}

/// Scale of a unit's metric prefix: "mVDC" → 0.001, "kOhm" → 1000, "Ohm" → 1.
fn unit_prefix_factor(unit: &str) -> f64 {
    let mut c = unit.chars();
    let Some(p) = c.next() else {
        return 1.0;
    };
    if c.as_str().is_empty() {
        return 1.0; // a one-letter unit ("V", "A") has no prefix
    }
    match p {
        'n' => 1e-9,
        'u' | 'µ' | 'μ' => 1e-6,
        'm' => 1e-3,
        'k' => 1e3,
        'M' => 1e6,
        _ => 1.0,
    }
}

/// One History row in Diode: a line with its Indirect and Direct readings.
#[derive(Clone, Debug, Default)]
pub struct Pair {
    /// Index into the marks slice.
    pub ind: Option<usize>,
    pub dir: Option<usize>,
}

impl Pair {
    /// Direct ÷ Indirect.
    pub fn ratio(&self, marks: &[Mark]) -> Option<f64> {
        let (i, d) = (marks[self.ind?].value, marks[self.dir?].value);
        (i > super::dib::DIODE_SHORT_V && d > 0.0 && i.is_finite() && d.is_finite() && d < 1e9)
            .then(|| d / i)
    }
}

/// Pair Diode marks (newest first) into one row per line and job.
/// Unnamed readings each get their own row.
pub fn pair_diode(marks: &[Mark], idx: &[usize]) -> Vec<Pair> {
    use std::collections::{HashMap, VecDeque};
    let mut rows: Vec<Pair> = Vec::new();
    // rows (by index) that still have a free Indirect / Direct slot, per line + job
    let mut free: HashMap<(String, String, bool), VecDeque<usize>> = HashMap::new();
    for &i in idx {
        let m = &marks[i];
        if !m.is_diode() {
            continue;
        }
        let direct = m.is_direct();
        let key = (m.line.clone(), m.wo.clone(), direct);
        let found = if m.line.is_empty() {
            None
        } else {
            free.get_mut(&key).and_then(|q| q.pop_front())
        };
        match found {
            Some(r) => {
                if direct {
                    rows[r].dir = Some(i)
                } else {
                    rows[r].ind = Some(i)
                }
            }
            None => {
                rows.push(Pair {
                    ind: (!direct).then_some(i),
                    dir: direct.then_some(i),
                });
                if !m.line.is_empty() {
                    free.entry((m.line.clone(), m.wo.clone(), !direct))
                        .or_default()
                        .push_back(rows.len() - 1);
                }
            }
        }
    }
    rows
}

/// One row on screen: a single reading or a diode Indirect/Direct pair.
pub enum Disp {
    One(usize),
    Pair(Pair),
}

/// Readings in `ids` order, with diode readings joined into pairs (each pair
/// shown where its first reading is).
pub fn mixed_rows(marks: &[Mark], ids: &[usize]) -> Vec<Disp> {
    use std::collections::HashMap;
    let dio: Vec<usize> = ids
        .iter()
        .copied()
        .filter(|&i| marks[i].is_diode())
        .collect();
    let pairs = pair_diode(marks, &dio);
    let mut at: HashMap<usize, usize> = HashMap::new();
    for (k, p) in pairs.iter().enumerate() {
        for i in [p.ind, p.dir].into_iter().flatten() {
            at.insert(i, k);
        }
    }
    let mut done = vec![false; pairs.len()];
    let mut out = Vec::with_capacity(ids.len());
    for &i in ids {
        if marks[i].is_diode() {
            if let Some(&k) = at.get(&i) {
                if !done[k] {
                    done[k] = true;
                    out.push(Disp::Pair(pairs[k].clone()));
                }
            }
        } else {
            out.push(Disp::One(i));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn edit_and_delete_a_mark_in_its_file() {
        use super::super::store::{Rec, read_file, write_file};
        use super::{Change, change_mark, read_marks};
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("BMP-WO-000009_X_2026-11-30.xlsx");
        let rec = |ts: &str, kind: &str, v: f64| {
            let mut r = Rec {
                kind: kind.into(),
                mode: "Ohm".into(),
                value: v,
                unit: "Ohm".into(),
                shown: format!("{v} Ohm"),
                wo: "BMP-WO-000009".into(),
                ..Default::default()
            };
            r.set_time(chrono::NaiveDateTime::parse_from_str(ts, super::TS_FMT).unwrap());
            r
        };
        write_file(
            &p,
            &[
                rec("2026-11-30 10:00:00.000", "mark", 1.0),
                rec("2026-11-30 10:00:01.000", "auto", 1.0),
                rec("2026-11-30 10:00:02.000", "mark", 2.0),
            ],
        )
        .unwrap();
        let edit = Change::Edit {
            value: 2.5,
            shown: "2.5 Ohm".into(),
            line: "R12".into(),
            note: "n".into(),
            edited: "was 2 Ohm".into(),
        };
        assert_eq!(
            change_mark(&p, "2026-11-30 10:00:02.000", &edit).unwrap(),
            1
        );
        let m = read_marks(&p);
        let e = m.iter().find(|m| m.line == "R12").unwrap();
        assert_eq!((e.value, e.edited.as_str()), (2.5, "was 2 Ohm"));
        assert_eq!(e.display_tagged(), "2.5 Ohm (edited)");
        // the automatic row with no mark is never touched
        assert_eq!(
            change_mark(&p, "2026-11-30 10:00:01.000", &Change::Delete).unwrap(),
            0
        );
        assert_eq!(
            change_mark(&p, "2026-11-30 10:00:00.000", &Change::Delete).unwrap(),
            1
        );
        assert_eq!(read_file(&p).len(), 2);
        assert_eq!(read_marks(&p).len(), 1);
    }

    #[test]
    fn value_is_edited_in_the_unit_shown() {
        let m = |v: f64, shown: &str, mode: &str| super::Mark {
            value: v,
            shown: shown.into(),
            mode: mode.into(),
            ..Default::default()
        };
        let (n, u, f) = super::shown_parts(&m(12506.3, "12.5063 kOhm", "Ohm"));
        assert_eq!((n.as_str(), u.as_str(), f), ("12.5063", "kOhm", 1000.0));
        let (n, u, f) = super::shown_parts(&m(0.0123, "12.3000 mVDC", "VDC"));
        assert_eq!((n.as_str(), u.as_str(), f), ("12.3000", "mVDC", 0.001));
        let (_, u, f) = super::shown_parts(&m(0.0, "0.00000 mVDC", "VDC"));
        assert_eq!((u.as_str(), f), ("mVDC", 0.001));
        let (_, u, f) = super::shown_parts(&m(0.0, "0.000 Ohm", "Ohm"));
        assert_eq!((u.as_str(), f), ("Ohm", 1.0));
        let ol = super::Mark {
            value: 9.9e37,
            shown: "OL".into(),
            unit: "Ohm".into(),
            mode: "Ohm".into(),
            ..Default::default()
        };
        assert_eq!(super::shown_parts(&ol).1, "Ohm");
        let (n, u, f) = super::shown_parts(&m(0.452, "0.452 V", "Diode"));
        assert_eq!((n.as_str(), u.as_str(), f), ("0.4520", "V", 1.0));
    }

    #[test]
    fn rename_line_missing_file_is_err() {
        let p = std::env::temp_dir()
            .join("rm_no_such_dir_xyz")
            .join("A_2026-11-28.xlsx");
        assert!(super::rename_line(&p, &["x".into()], "L").is_err());
    }

    #[test]
    fn mixed_rows_pairs_many_quickly() {
        let mk = |line: &str, direct: bool, mode: &str| Mark {
            mode: mode.into(),
            value: 0.4,
            line: line.into(),
            diode_type: if direct {
                "Direct".into()
            } else {
                "Indirect".into()
            },
            wo: "W".into(),
            ..Default::default()
        };
        let mut marks = Vec::new();
        for n in 0..20_000 {
            marks.push(mk(&format!("L{}", n / 2), n % 2 == 1, "Diode"));
            if n % 10 == 0 {
                marks.push(mk("V", false, "VDC"));
            }
        }
        let ids: Vec<usize> = (0..marks.len()).collect();
        let t = std::time::Instant::now();
        let rows = mixed_rows(&marks, &ids);
        assert!(t.elapsed().as_millis() < 500);
        let pairs = rows
            .iter()
            .filter(|r| matches!(r, Disp::Pair(p) if p.ind.is_some() && p.dir.is_some()))
            .count();
        assert_eq!(pairs, 10_000);
        assert_eq!(rows.len(), 10_000 + 2_000);
    }

    use super::*;
    use crate::app::job::{Recorder, Row};

    fn mark(line: &str, dt: &str, v: f64) -> Mark {
        Mark {
            mode: "Diode".into(),
            line: line.into(),
            diode_type: dt.into(),
            value: v,
            wo: "W".into(),
            ..Default::default()
        }
    }

    #[test]
    fn pairs_indirect_and_direct() {
        let m = vec![
            mark("PP1V8", "Direct", 1.3),
            mark("PP1V8", "Indirect", 0.45),
            mark("", "Indirect", 0.4),
            mark("VBUS", "Indirect", 0.5),
        ];
        let rows = pair_diode(&m, &[0, 1, 2, 3]);
        assert_eq!(rows.len(), 3);
        assert_eq!((rows[0].ind, rows[0].dir), (Some(1), Some(0)));
        assert!((rows[0].ratio(&m).unwrap() - 1.3 / 0.45).abs() < 1e-9);
        assert_eq!(m[rows[1].ind.unwrap()].line, "");
        assert_eq!(rows[2].dir, None);
    }

    #[test]
    fn displays_values() {
        assert_eq!(mark("a", "Indirect", 0.4521).display(), "0.4521 V");
        assert_eq!(mark("a", "Indirect", 9.9e37).display(), "OL");
        assert!(mark("a", "Indirect", 0.001).is_short());
    }

    #[test]
    fn loads_and_renames_marks() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("BMP-WO-007307_iPhone_2026-11-28.xlsx");
        let mut rec = Recorder::default();
        let base = Row {
            kind: "auto",
            mode: "Diode".into(),
            value: 0.45,
            wo: "BMP-WO-007307".into(),
            ..Default::default()
        };
        rec.write(&path, &base).unwrap();
        rec.write(
            &path,
            &Row {
                kind: "mark",
                line: "VBUS".into(),
                note: "a, b".into(),
                diode_type: "Indirect".into(),
                ..base.clone()
            },
        )
        .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        rec.write(
            &path,
            &Row {
                kind: "mark",
                line: "".into(),
                ..base.clone()
            },
        )
        .unwrap();
        rec.close();
        let marks = load_marks(dir.path());
        assert_eq!(marks.len(), 2);
        assert_eq!(marks[1].line, "VBUS");
        assert_eq!(marks[1].note, "a, b");
        let n = rename_line(&path, &[marks[0].ts_raw.clone()], "PP_VDD_MAIN").unwrap();
        assert_eq!(n, 1);
        let again = load_marks(dir.path());
        assert_eq!(again[0].line, "PP_VDD_MAIN");
        assert_eq!(again[1].note, "a, b");
        // auto rows are kept
        assert_eq!(super::super::store::read_file(&path).len(), 3);
    }
}
