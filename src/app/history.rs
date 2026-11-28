//! Marked readings (History): read from the job CSV files, paired Diode
//! Indirect/Direct rows, and renaming a line inside its file.

use std::path::{Path, PathBuf};

use chrono::NaiveDateTime;

use super::job;

pub const TS_FMT: &str = "%Y-%m-%d %H:%M:%S%.3f";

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
}

impl Mark {
    pub fn is_diode(&self) -> bool {
        self.mode == "Diode"
    }
    pub fn is_direct(&self) -> bool {
        self.diode_type.eq_ignore_ascii_case("Direct")
    }
    pub fn is_ol(&self) -> bool {
        !self.value.is_finite() || self.value.abs() >= 1e9 || self.shown.contains("OVERLOAD")
    }
    pub fn is_short(&self) -> bool {
        self.is_diode() && !self.is_ol() && self.value.abs() < 0.05
    }
    /// Text for tables: Diode in mV, OL for overload, else what was shown.
    pub fn display(&self) -> String {
        if self.is_ol() {
            return "OL".to_owned();
        }
        if self.is_diode() {
            return format!("{:.0} mV", self.value * 1000.0);
        }
        if self.shown.is_empty() {
            format!("{} {}", self.value, self.unit)
        } else {
            self.shown.clone()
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
    let mut out = Vec::new();
    let Ok(mut rdr) = csv::ReaderBuilder::new().flexible(true).from_path(path) else {
        return out;
    };
    for rec in rdr.records().flatten() {
        if rec.get(1) != Some("mark") {
            continue;
        }
        let g = |i: usize| rec.get(i).unwrap_or("").to_owned();
        let ts_raw = g(0);
        out.push(Mark {
            ts: NaiveDateTime::parse_from_str(&ts_raw, TS_FMT).ok(),
            ts_raw,
            mode: g(2),
            value: g(3).parse().unwrap_or(f64::NAN),
            unit: g(4),
            shown: g(5),
            line: g(6),
            note: g(7),
            diode_type: g(8),
            wo: g(9),
            device: g(10),
            file: path.to_path_buf(),
        });
    }
    out
}

/// Change the line name of the rows with these timestamps in `file`.
/// Writes a new copy next to it, then swaps it in.
pub fn rename_line(file: &Path, ts_list: &[String], new_line: &str) -> std::io::Result<usize> {
    let mut rdr = csv::ReaderBuilder::new()
        .flexible(true)
        .has_headers(false)
        .from_path(file)?;
    let tmp = file.with_extension("csv.tmp");
    let mut changed = 0;
    {
        let mut wtr = csv::WriterBuilder::new().flexible(true).from_path(&tmp)?;
        for rec in rdr.records() {
            let rec = rec?;
            let mut fields: Vec<String> = rec.iter().map(|f| f.to_owned()).collect();
            if fields.len() > 6
                && fields.get(1).map(|k| k == "mark").unwrap_or(false)
                && ts_list.iter().any(|t| t == &fields[0])
            {
                fields[6] = new_line.to_owned();
                changed += 1;
            }
            wtr.write_record(&fields)?;
        }
        wtr.flush()?;
    }
    std::fs::rename(&tmp, file)?;
    Ok(changed)
}

/// One History row in Diode: a line with its Indirect and Direct readings.
#[derive(Clone, Debug, Default)]
#[allow(dead_code)]
pub struct Pair {
    pub line: String,
    pub wo: String,
    /// Index into the marks slice.
    pub ind: Option<usize>,
    pub dir: Option<usize>,
}

impl Pair {
    /// Direct ÷ Indirect.
    pub fn ratio(&self, marks: &[Mark]) -> Option<f64> {
        let (i, d) = (marks[self.ind?].value, marks[self.dir?].value);
        (i > 0.05 && d > 0.0 && i.is_finite() && d.is_finite() && d < 1e9).then(|| d / i)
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
                    line: m.line.clone(),
                    wo: m.wo.clone(),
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
        assert_eq!(rows[1].line, "");
        assert_eq!(rows[2].dir, None);
    }

    #[test]
    fn displays_values() {
        assert_eq!(mark("a", "Indirect", 0.4521).display(), "452 mV");
        assert_eq!(mark("a", "Indirect", 9.9e37).display(), "OL");
        assert!(mark("a", "Indirect", 0.001).is_short());
    }

    #[test]
    fn loads_and_renames_marks() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("BMP-WO-007307_iPhone_2026-11-28.csv");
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
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.lines().count(), 4);
    }
}
