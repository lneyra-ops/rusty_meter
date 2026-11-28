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
        out.extend(read_marks(&entry.path()));
    }
    out.sort_by(|a, b| b.ts_raw.cmp(&a.ts_raw));
    out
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
    let mut rows: Vec<Pair> = Vec::new();
    for &i in idx {
        let m = &marks[i];
        if !m.is_diode() {
            continue;
        }
        let direct = m.is_direct();
        let slot_free = |p: &Pair| {
            if direct {
                p.dir.is_none()
            } else {
                p.ind.is_none()
            }
        };
        let found = if m.line.is_empty() {
            None
        } else {
            rows.iter_mut()
                .find(|p| p.line == m.line && p.wo == m.wo && slot_free(p))
        };
        match found {
            Some(p) => {
                if direct {
                    p.dir = Some(i)
                } else {
                    p.ind = Some(i)
                }
            }
            None => rows.push(Pair {
                line: m.line.clone(),
                wo: m.wo.clone(),
                ind: (!direct).then_some(i),
                dir: direct.then_some(i),
            }),
        }
    }
    rows
}

#[cfg(test)]
mod tests {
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
