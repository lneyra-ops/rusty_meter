//! Recording files: read and write `.xlsx` (and still read old `.csv`).
//!
//! An `.xlsx` can't be appended to, so it is always written whole to a
//! temporary file and then swapped in. A crash can never leave half a file:
//! at worst the last few seconds of automatic rows are missing.

use std::io;
use std::path::{Path, PathBuf};

use chrono::{Datelike, NaiveDateTime, Timelike};
use xlsxwriter::prelude::*;
use xlsxwriter::worksheet::table::{TableColumn, TableOptions, TableStyleType};

pub const TS_FMT: &str = "%Y-%m-%d %H:%M:%S%.3f";
pub const SHEET: &str = "Readings";
pub const HEADERS: [&str; 12] = [
    "Time",
    "Kind",
    "Mode",
    "Value",
    "Unit",
    "Shown",
    "Line",
    "Note",
    "Diode",
    "Work order",
    "Device",
    "Edited",
];

/// One saved reading.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rec {
    pub ts: Option<NaiveDateTime>,
    pub ts_raw: String,
    pub kind: String,
    pub mode: String,
    pub value: f64,
    pub unit: String,
    pub shown: String,
    pub line: String,
    pub note: String,
    pub diode_type: String,
    pub wo: String,
    pub device: String,
    /// Set when the value was changed by hand: what it was ("was 4.72598 Ohm").
    pub edited: String,
}

impl Rec {
    pub fn set_time(&mut self, t: NaiveDateTime) {
        self.ts = Some(t);
        self.ts_raw = t.format(TS_FMT).to_string();
    }
}

fn is_xlsx(p: &Path) -> bool {
    p.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("xlsx"))
}

/// `stem` ends with `_YYYY-MM-DD` or `_YYYY-MM-DD_part2`.
pub fn is_recording_stem(stem: &str) -> bool {
    let s = stem.strip_suffix("_part2").unwrap_or(stem);
    let Some(date) = s.rsplit('_').next() else {
        return false;
    };
    s.contains('_') && chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").is_ok()
}

/// Read every row of a recording file (.xlsx or old .csv), in file order.
pub fn read_file(path: &Path) -> Vec<Rec> {
    try_read_file(path).unwrap_or_default()
}

/// Like `read_file`, but an Err when the file is missing or exists and cannot
/// be opened / parsed (not a workbook, no "Readings" sheet), so callers can
/// avoid overwriting a file they could not read.
pub fn try_read_file(path: &Path) -> io::Result<Vec<Rec>> {
    let mut rows = if is_xlsx(path) {
        try_read_xlsx(path)?
    } else {
        read_csv(path)
    };
    // Files list the newest reading first (older versions oldest first): the
    // app always works oldest → newest, so put them back in time order.
    // Reverse first so rows saved in the same millisecond keep their order.
    rows.reverse();
    rows.sort_by(|a, b| a.ts_raw.cmp(&b.ts_raw));
    Ok(rows)
}

fn read_csv(path: &Path) -> Vec<Rec> {
    let mut out = Vec::new();
    let Ok(mut rdr) = csv::ReaderBuilder::new().flexible(true).from_path(path) else {
        return out;
    };
    for rec in rdr.records().flatten() {
        let g = |i: usize| rec.get(i).unwrap_or("").to_owned();
        let ts_raw = g(0);
        out.push(Rec {
            ts: NaiveDateTime::parse_from_str(&ts_raw, TS_FMT).ok(),
            ts_raw,
            kind: g(1),
            mode: g(2),
            value: g(3).parse().unwrap_or(f64::NAN),
            unit: g(4),
            shown: g(5),
            line: csv_text_back(g(6)),
            note: csv_text_back(g(7)),
            diode_type: csv_text_back(g(8)),
            wo: csv_text_back(g(9)),
            device: csv_text_back(g(10)),
            edited: csv_text_back(g(11)),
        });
    }
    out
}

fn try_read_xlsx(path: &Path) -> io::Result<Vec<Rec>> {
    use calamine::{Data, DataType, Reader, open_workbook_auto};
    let mut out = Vec::new();
    // A file we can't open (held by antivirus or a sync tool, no permission)
    // is an I/O error, not a broken file: report its real kind so the caller
    // doesn't set a good file aside as unreadable.
    std::fs::File::open(path)?;
    let mut wb = open_workbook_auto(path).map_err(|e| {
        if !path.exists() {
            io::Error::new(io::ErrorKind::NotFound, e.to_string())
        } else {
            io::Error::new(io::ErrorKind::InvalidData, e.to_string())
        }
    })?;
    let range = wb
        .worksheet_range(SHEET)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
    let text = |c: Option<&Data>| -> String {
        match c {
            Some(Data::String(s)) => s.clone(),
            Some(Data::Float(f)) => format!("{f}"),
            Some(Data::Int(i)) => format!("{i}"),
            Some(Data::Bool(b)) => format!("{b}"),
            _ => String::new(),
        }
    };
    for row in range.rows().skip(1) {
        let ts = match row.first() {
            Some(d @ Data::DateTime(_)) => d.as_datetime().map(round_ms),
            Some(Data::String(s)) => NaiveDateTime::parse_from_str(s, TS_FMT).ok(),
            _ => None,
        };
        let value = match row.get(3) {
            Some(Data::Float(f)) => *f,
            Some(Data::Int(i)) => *i as f64,
            _ => f64::NAN,
        };
        out.push(Rec {
            ts,
            ts_raw: ts.map(|t| t.format(TS_FMT).to_string()).unwrap_or_default(),
            kind: text(row.get(1)),
            mode: text(row.get(2)),
            value,
            unit: text(row.get(4)),
            shown: text(row.get(5)),
            line: text(row.get(6)),
            note: text(row.get(7)),
            diode_type: text(row.get(8)),
            wo: text(row.get(9)),
            device: text(row.get(10)),
            edited: text(row.get(11)),
        });
    }
    Ok(out)
}

/// Excel stores times as day fractions; round back to whole milliseconds.
fn round_ms(t: NaiveDateTime) -> NaiveDateTime {
    let ms = (t.and_utc().timestamp_nanos_opt().unwrap_or(0) as f64 / 1e6).round() as i64;
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|d| d.naive_utc())
        .unwrap_or(t)
}

/// Write `rows` to `path` (whole file, swapped in at the end).
pub fn write_file(path: &Path, rows: &[Rec]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = tmp_path(path);
    let res = if is_xlsx(path) {
        write_xlsx(&tmp, rows)
    } else {
        write_csv(&tmp, rows)
    };
    if let Err(e) = res {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

pub fn tmp_path(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    path.with_file_name(format!(".~{name}.tmp"))
}

fn io_err(e: impl std::fmt::Display) -> io::Error {
    io::Error::other(e.to_string())
}

/// Typed text starting with = + - @ gets a leading ' so Excel shows it as
/// text and never runs it as a formula (CSV formula injection).
fn csv_text(s: &str) -> String {
    const T: [char; 6] = ['=', '+', '-', '@', '\t', '\r'];
    // Also mark text that already starts with ' + trigger, so it reads back unchanged.
    if s.starts_with(T) || s.strip_prefix('\'').is_some_and(|r| r.starts_with(T)) {
        format!("'{s}")
    } else {
        s.to_owned()
    }
}

/// Undo `csv_text` when the file is read back.
fn csv_text_back(s: String) -> String {
    const T: [char; 6] = ['=', '+', '-', '@', '\t', '\r'];
    match s.strip_prefix('\'') {
        Some(rest)
            if rest.starts_with(T) || rest.strip_prefix('\'').is_some_and(|r| r.starts_with(T)) =>
        {
            rest.to_owned()
        }
        _ => s,
    }
}

fn write_csv(path: &Path, rows: &[Rec]) -> io::Result<()> {
    let mut w = csv::Writer::from_path(path).map_err(io_err)?;
    w.write_record([
        "timestamp",
        "kind",
        "mode",
        "value",
        "unit",
        "shown",
        "line",
        "note",
        "diode_type",
        "work_order",
        "device",
        "edited",
    ])
    .map_err(io_err)?;
    for r in rows.iter().rev() {
        let v = if r.value.is_finite() {
            format!("{}", r.value)
        } else {
            String::new()
        };
        w.write_record([
            &r.ts_raw,
            &r.kind,
            &r.mode,
            &v,
            &r.unit,
            &r.shown,
            &csv_text(&r.line),
            &csv_text(&r.note),
            &csv_text(&r.diode_type),
            &csv_text(&r.wo),
            &csv_text(&r.device),
            &csv_text(&r.edited),
        ])
        .map_err(io_err)?;
    }
    w.flush()
}

fn write_xlsx(path: &Path, rows: &[Rec]) -> io::Result<()> {
    let wb = Workbook::new(&path.to_string_lossy()).map_err(io_err)?;
    {
        let mut ws = wb.add_worksheet(Some(SHEET)).map_err(io_err)?;
        let mut date_f = Format::new();
        date_f.set_num_format("yyyy-mm-dd hh:mm:ss.000");
        let mut num_f = Format::new();
        num_f.set_num_format("0.000000");
        ws.set_column(0, 0, 23.0, None).map_err(io_err)?;
        ws.set_column(5, 8, 16.0, None).map_err(io_err)?;
        ws.set_column(9, 11, 20.0, None).map_err(io_err)?;
        // newest reading on top
        for (i, r) in rows.iter().rev().enumerate() {
            let row = 1 + i as u32;
            match r.ts {
                Some(t) => {
                    let dt = DateTime::new(
                        t.year() as i16,
                        t.month() as i8,
                        t.day() as i8,
                        t.hour() as i8,
                        t.minute() as i8,
                        t.second() as f64 + t.nanosecond() as f64 / 1e9,
                    );
                    ws.write_datetime(row, 0, &dt, Some(&date_f))
                        .map_err(io_err)?;
                }
                None => ws.write_string(row, 0, &r.ts_raw, None).map_err(io_err)?,
            }
            ws.write_string(row, 1, &r.kind, None).map_err(io_err)?;
            ws.write_string(row, 2, &r.mode, None).map_err(io_err)?;
            if r.value.is_finite() {
                ws.write_number(row, 3, r.value, Some(&num_f))
                    .map_err(io_err)?;
            }
            for (c, s) in [
                (4u16, &r.unit),
                (5, &r.shown),
                (6, &r.line),
                (7, &r.note),
                (8, &r.diode_type),
                (9, &r.wo),
                (10, &r.device),
                (11, &r.edited),
            ] {
                if !s.is_empty() {
                    ws.write_string(row, c, s, None).map_err(io_err)?;
                }
            }
        }
        let cols: Vec<TableColumn> = HEADERS
            .iter()
            .map(|h| TableColumn {
                header: Some(h.to_string()),
                ..Default::default()
            })
            .collect();
        ws.add_table(
            0,
            0,
            rows.len().max(1) as u32,
            (HEADERS.len() - 1) as u16,
            Some(TableOptions {
                columns: Some(cols),
                style_type: TableStyleType::Light,
                style_type_number: 9,
                ..Default::default()
            }),
        )
        .map_err(io_err)?;
        ws.freeze_panes(1, 0);
    }
    wb.close().map_err(io_err)
}

#[cfg(test)]
mod tests {
    #[test]
    fn csv_text_blocks_formulas_and_reads_back() {
        for t in [
            "=HYPERLINK(\"x\")",
            "+1",
            "-5V",
            "@SUM(A1)",
            "VBUS",
            "",
            "'=x",
            "'ok",
        ] {
            let safe = super::csv_text(t);
            assert!(!safe.starts_with(['=', '+', '-', '@']), "{t}");
            assert_eq!(super::csv_text_back(safe), t);
        }
    }

    use super::*;

    #[test]
    fn newest_reading_is_on_top_of_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("BMP-WO-000001_X_2026-11-30.xlsx");
        let mk = |ts: &str, v: f64| {
            let t = NaiveDateTime::parse_from_str(ts, TS_FMT).unwrap();
            Rec {
                ts: Some(t),
                ts_raw: t.format(TS_FMT).to_string(),
                kind: "mark".into(),
                mode: "VDC".into(),
                value: v,
                unit: "V".into(),
                shown: format!("{v} V"),
                line: String::new(),
                note: String::new(),
                diode_type: String::new(),
                wo: "BMP-WO-000001".into(),
                device: "X".into(),
                edited: String::new(),
            }
        };
        let rows = vec![
            mk("2026-11-30 13:00:00.000", 1.0),
            mk("2026-11-30 13:00:05.000", 2.0),
            mk("2026-11-30 13:00:09.000", 3.0),
        ];
        write_file(&p, &rows).unwrap();
        // in the file: newest first
        let raw = try_read_xlsx(&p).unwrap();
        assert_eq!(raw[0].value, 3.0);
        assert_eq!(raw[2].value, 1.0);
        // in the app: oldest → newest, as before
        let back = try_read_file(&p).unwrap();
        let vals: Vec<f64> = back.iter().map(|r| r.value).collect();
        assert_eq!(vals, vec![1.0, 2.0, 3.0]);
    }

    #[test]
    fn xlsx_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("BMP-WO-000001_X_2026-11-28.xlsx");
        let t = NaiveDateTime::parse_from_str("2026-11-28 16:04:53.123", TS_FMT).unwrap();
        let mut a = Rec {
            kind: "mark".into(),
            mode: "Diode".into(),
            value: 0.452,
            unit: "V".into(),
            shown: "0.452 V".into(),
            line: "PP_VDD, \"MAIN\"".into(),
            note: "línea ñ\nsecond line".into(),
            diode_type: "Direct".into(),
            wo: "BMP-WO-000001".into(),
            device: "Teléfono".into(),
            ..Default::default()
        };
        a.set_time(t);
        let mut b = a.clone();
        b.kind = "auto".into();
        b.value = f64::NAN;
        b.line.clear();
        b.note.clear();
        b.set_time(t + chrono::Duration::milliseconds(1001));
        write_file(&p, &[a.clone(), b.clone()]).unwrap();
        let back = read_file(&p);
        assert_eq!(back.len(), 2);
        assert_eq!(back[0], a);
        assert_eq!(back[1].ts_raw, b.ts_raw);
        assert!(back[1].value.is_nan());
        assert!(
            !dir.path()
                .join(".~BMP-WO-000001_X_2026-11-28.xlsx.tmp")
                .exists()
        );
    }

    #[test]
    fn try_read_file_errs_on_unreadable() {
        let dir = tempfile::tempdir().unwrap();
        let bad = dir.path().join("A_2026-11-28.xlsx");
        std::fs::write(&bad, b"garbage").unwrap();
        assert!(try_read_file(&bad).is_err());
        assert!(read_file(&bad).is_empty());
        assert!(try_read_file(&dir.path().join("missing_2026-11-28.xlsx")).is_err());
    }

    #[test]
    fn recording_names() {
        assert!(is_recording_stem("BMP-WO-1_X_2026-11-28"));
        assert!(is_recording_stem("NO-WO_2026-11-28"));
        assert!(is_recording_stem("BMP-WO-1_2026-11-28_part2"));
        assert!(!is_recording_stem("BMP-WO-1_X_report"));
        assert!(!is_recording_stem("RustyMeter-log"));
        assert!(!is_recording_stem("History-export_2026-11-28_160629"));
    }

    #[test]
    #[ignore]
    fn bench_day_file() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("BMP-WO-000001_X_2026-11-28.xlsx");
        let t0 = NaiveDateTime::parse_from_str("2026-11-28 08:00:00.000", TS_FMT).unwrap();
        let rows: Vec<Rec> = (0..28_800)
            .map(|i| {
                let mut r = Rec {
                    kind: "auto".into(),
                    mode: "VDC".into(),
                    value: 1.234567,
                    unit: "V".into(),
                    shown: "1.23457 V".into(),
                    wo: "BMP-WO-000001".into(),
                    device: "iPhone 12".into(),
                    ..Default::default()
                };
                r.set_time(t0 + chrono::Duration::seconds(i));
                r
            })
            .collect();
        let t = std::time::Instant::now();
        write_file(&p, &rows).unwrap();
        let w = t.elapsed();
        let t = std::time::Instant::now();
        let back = read_file(&p);
        eprintln!(
            "write {:?} read {:?} size {} rows {}",
            w,
            t.elapsed(),
            std::fs::metadata(&p).unwrap().len(),
            back.len()
        );
    }
}
