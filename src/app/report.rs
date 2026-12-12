//! Excel reports: the job report (Report / Summary / Marked / All readings /
//! How to use), the master log (one row per job) and the history export.

use std::path::{Path, PathBuf};

use xlsxwriter::prelude::*;
use xlsxwriter::worksheet::table::{TableColumn, TableOptions, TableStyleType};
use xlsxwriter::worksheet::validation::{DataValidation, DataValidationType, InputMessageOptions};

use super::history::Mark;
use super::job::{self, JobInfo};

/// Text in the report language ("en", "es" or "en+es").
pub struct Tr<'a>(pub &'a str);

impl Tr<'_> {
    pub fn t(&self, en: &str, es: &str) -> String {
        match self.0 {
            "es" => es.to_owned(),
            "en+es" => format!("{en} / {es}"),
            _ => en.to_owned(),
        }
    }
}

/// What a marked reading means for the customer page.
pub fn verdict(m: &Mark, tr: &Tr<'_>) -> (String, String, bool) {
    let ol = m.is_ol();
    match m.mode.as_str() {
        "Diode" if m.is_short() => (
            tr.t("Short", "Corto"),
            tr.t(
                "Shorted to ground – needs repair",
                "En corto a tierra – necesita reparación",
            ),
            true,
        ),
        "Diode" if ol => (
            tr.t("Open", "Abierto"),
            tr.t("No connection on this line", "Sin conexión en esta línea"),
            true,
        ),
        "Diode" => (
            tr.t("OK", "OK"),
            tr.t("Normal reading", "Lectura normal"),
            false,
        ),
        "Cont" if !ol && m.value < 10.0 => (
            tr.t("Connected", "Conectado"),
            tr.t("The path is connected", "El camino está conectado"),
            false,
        ),
        "Cont" => (
            tr.t("Open", "Abierto"),
            tr.t("No connection", "Sin conexión"),
            true,
        ),
        "Ohm" if ol => (
            tr.t("Open", "Abierto"),
            tr.t(
                "No connection (very high resistance)",
                "Sin conexión (resistencia muy alta)",
            ),
            true,
        ),
        "Ohm" if m.value < 1.0 => (
            tr.t("Short", "Corto"),
            tr.t(
                "Almost no resistance – possible short",
                "Casi sin resistencia – posible corto",
            ),
            true,
        ),
        "Ohm" => (
            tr.t("Reading", "Lectura"),
            tr.t("Resistance measured", "Resistencia medida"),
            false,
        ),
        "VDC" if m.value.abs() < 0.05 => (
            tr.t("No voltage", "Sin voltaje"),
            tr.t("No voltage on this line", "No hay voltaje en esta línea"),
            true,
        ),
        "VDC" => (
            tr.t("Voltage OK", "Voltaje presente"),
            tr.t("Voltage is present", "Hay voltaje"),
            false,
        ),
        _ => (tr.t("Reading", "Lectura"), String::new(), false),
    }
}

/// One row of a recording file.
pub struct CsvRow {
    pub kind: String,
    pub mark: Mark,
}

pub fn read_rows(path: &Path) -> Vec<CsvRow> {
    super::store::read_file(path)
        .into_iter()
        .map(|r| CsvRow {
            kind: r.kind,
            mark: Mark {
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
            },
        })
        .collect()
}

/// All rows of one job (every day's file), oldest first.
#[cfg(test)]
pub fn job_rows(folder: &Path, wo: &str) -> Vec<CsvRow> {
    job_rows_for(folder, wo, "")
}

/// Device part of a recording file name `<WO>_<device>_<date>[_part2].ext`,
/// "" when the name has none (`<WO>_<date>`, `NO-WO_<date>`).
fn device_from_name(name: &str) -> String {
    let stem = name
        .strip_suffix(".xlsx")
        .or_else(|| name.strip_suffix(".csv"))
        .unwrap_or(name);
    let stem = stem.strip_suffix("_part2").unwrap_or(stem);
    let parts: Vec<&str> = stem.split('_').collect();
    // WO _ device... _ date
    if parts.len() >= 3 {
        parts[1..parts.len() - 1].join("_")
    } else {
        String::new()
    }
}

/// Like `job_rows`; when `device` is known only files of that device (or files
/// without a device in their name) are used, so two devices on one work order
/// are not mixed.
pub fn job_rows_for(folder: &Path, wo: &str, device: &str) -> Vec<CsvRow> {
    let want = job::file_part(device);
    let mut files: Vec<PathBuf> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let n = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if job::wo_from_name(&n).as_deref() != Some(wo) {
                return false;
            }
            let dev = device_from_name(&n);
            want.is_empty() || dev.is_empty() || dev.eq_ignore_ascii_case(&want)
        })
        .collect();
    files.sort();
    let mut rows: Vec<CsvRow> = files
        .iter()
        .flat_map(|f| read_rows(f))
        .filter(|r| r.mark.wo == wo || r.mark.wo.is_empty())
        .collect();
    rows.sort_by(|a, b| a.mark.ts_raw.cmp(&b.mark.ts_raw));
    // a part2 file can repeat rows already in the main file
    rows.dedup_by(|a, b| a.mark.ts_raw == b.mark.ts_raw && a.kind == b.kind);
    rows
}

/// Excel range (absolute, 1-based rows) of the `n` data rows of the "By line"
/// table whose title sits on 0-based row `first_by` (title, header, then data).
fn by_line_range(col: char, first_by: u32, n: u32) -> String {
    let first = first_by + 3;
    let last = first_by + 2 + n.max(1);
    format!("${col}${first}:${col}${last}")
}

pub struct ReportInput<'a> {
    pub folder: &'a Path,
    pub wo: &'a str,
    pub device: &'a str,
    pub lang: &'a str,
    pub shop: &'a str,
}

fn e(err: XlsxError) -> String {
    format!("{err}")
}

fn fmt() -> Format {
    let mut f = Format::new();
    f.set_font_name("Arial").set_font_size(10.0);
    f
}

const RED: u32 = 0xA3141C;
const DARK: u32 = 0x1D1A1A;

pub fn report_path(folder: &Path, wo: &str, device: &str) -> PathBuf {
    let wo_part = if wo.is_empty() {
        "NO-WO".to_owned()
    } else {
        job::file_part(wo)
    };
    let dev = job::file_part(device);
    let name = if dev.is_empty() {
        format!("{wo_part}_report.xlsx")
    } else {
        format!("{wo_part}_{dev}_report.xlsx")
    };
    folder.join(name)
}

/// Build the job report. Returns its path.
pub fn make_job_report(inp: &ReportInput<'_>) -> Result<PathBuf, String> {
    let tr = Tr(inp.lang);
    let rows = job_rows_for(inp.folder, inp.wo, inp.device);
    let marks: Vec<&Mark> = rows
        .iter()
        .filter(|r| r.kind == "mark")
        .map(|r| &r.mark)
        .collect();
    let path = report_path(inp.folder, inp.wo, inp.device);
    let _ = std::fs::create_dir_all(inp.folder);
    let tmp = super::store::tmp_path(&path);
    let wb = Workbook::new(&tmp.to_string_lossy()).map_err(e)?;

    // formats
    let base = fmt();
    let mut bold = fmt();
    bold.set_bold();
    let mut title = fmt();
    title
        .set_bold()
        .set_font_size(18.0)
        .set_font_color(FormatColor::Custom(DARK));
    let mut shop = fmt();
    shop.set_bold()
        .set_font_size(12.0)
        .set_font_color(FormatColor::Custom(RED));
    let mut label = fmt();
    label.set_font_color(FormatColor::Custom(0x666666));
    let mut head = fmt();
    head.set_bold()
        .set_font_color(FormatColor::White)
        .set_bg_color(FormatColor::Custom(DARK))
        .set_border(FormatBorder::Thin);
    let mut cell = fmt();
    cell.set_border(FormatBorder::Thin)
        .set_text_wrap()
        .set_vertical_align(FormatVerticalAlignment::VerticalCenter);
    let mut bad = cell.clone();
    bad.set_bold().set_font_color(FormatColor::Custom(RED));
    let mut good = cell.clone();
    good.set_bold()
        .set_font_color(FormatColor::Custom(0x1E7B34));
    let mut banner_ok = fmt();
    banner_ok
        .set_bold()
        .set_font_size(13.0)
        .set_font_color(FormatColor::White)
        .set_bg_color(FormatColor::Custom(0x1E7B34))
        .set_align(FormatAlignment::Center)
        .set_vertical_align(FormatVerticalAlignment::VerticalCenter);
    let mut banner_bad = banner_ok.clone();
    banner_bad.set_bg_color(FormatColor::Custom(RED));
    let mut tile_num = fmt();
    tile_num
        .set_bold()
        .set_font_size(22.0)
        .set_align(FormatAlignment::Center)
        .set_border(FormatBorder::Thin)
        .set_bg_color(FormatColor::Custom(0xF3F3F3));
    let mut tile_lbl = fmt();
    tile_lbl
        .set_align(FormatAlignment::Center)
        .set_font_color(FormatColor::Custom(0x555555))
        .set_border(FormatBorder::Thin)
        .set_bg_color(FormatColor::Custom(0xF3F3F3));
    let mut date_f = fmt();
    date_f.set_num_format("yyyy-mm-dd hh:mm:ss");
    let mut num_f = fmt();
    num_f.set_num_format("0.000000");

    let attention: Vec<&&Mark> = marks.iter().filter(|m| verdict(m, &tr).2).collect();
    let when = rows
        .last()
        .and_then(|r| r.mark.ts)
        .map(|t| t.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default();

    // ---- Report (customer page)
    {
        let mut ws = wb
            .add_worksheet(Some(&tr.t("Report", "Reporte").replace(" / ", "-")))
            .map_err(e)?;
        ws.set_column(0, 0, 26.0, None).map_err(e)?;
        ws.set_column(1, 1, 14.0, None).map_err(e)?;
        ws.set_column(2, 2, 16.0, None).map_err(e)?;
        ws.set_column(3, 3, 46.0, None).map_err(e)?;
        ws.set_paper(PaperType::Letter);
        ws.fit_to_pages(1, 0);
        let logo = inp.folder.join("logo.png");
        let mut r = 0;
        if logo.exists() {
            let _ = ws.insert_image_opt(
                0,
                3,
                &logo.to_string_lossy(),
                &ImageOptions {
                    x_offset: 120,
                    y_offset: 2,
                    x_scale: 0.35,
                    y_scale: 0.35,
                },
            );
        }
        ws.write_string(r, 0, inp.shop, Some(&shop)).map_err(e)?;
        r += 1;
        ws.set_row(r, 26.0, None).map_err(e)?;
        ws.write_string(
            r,
            0,
            &tr.t("Repair test report", "Reporte de pruebas"),
            Some(&title),
        )
        .map_err(e)?;
        r += 2;
        let wo_txt = if job::is_misc_id(inp.wo) {
            format!("{} ({})", inp.wo, tr.t("misc job", "trabajo varios"))
        } else {
            inp.wo.to_owned()
        };
        for (k, v) in [
            (tr.t("Work order", "Orden de trabajo"), wo_txt),
            (tr.t("Device", "Equipo"), inp.device.to_owned()),
            (tr.t("Date", "Fecha"), when.clone()),
        ] {
            ws.write_string(r, 0, &k, Some(&label)).map_err(e)?;
            ws.write_string(r, 1, &v, Some(&bold)).map_err(e)?;
            r += 1;
        }
        r += 1;
        ws.set_row(r, 28.0, None).map_err(e)?;
        let (btxt, bf) = if marks.is_empty() {
            (
                tr.t("No points were tested", "No se probaron puntos"),
                &banner_ok,
            )
        } else if attention.is_empty() {
            (
                format!(
                    "{} {}",
                    marks.len(),
                    tr.t(
                        "points tested · all normal",
                        "puntos probados · todo normal"
                    )
                ),
                &banner_ok,
            )
        } else {
            (
                format!(
                    "{} {} · {} {}",
                    marks.len(),
                    tr.t("points tested", "puntos probados"),
                    attention.len(),
                    tr.t("need attention", "requieren atención")
                ),
                &banner_bad,
            )
        };
        ws.merge_range(r, 0, r, 3, &btxt, Some(bf)).map_err(e)?;
        r += 2;
        for (c, h) in [
            tr.t("Point", "Punto"),
            tr.t("Result", "Resultado"),
            tr.t("Reading", "Lectura"),
            tr.t("What it means", "Qué significa"),
        ]
        .iter()
        .enumerate()
        {
            ws.write_string(r, c as u16, h, Some(&head)).map_err(e)?;
        }
        r += 1;
        for m in &marks {
            let (res, why, is_bad) = verdict(m, &tr);
            let point = if m.line.is_empty() {
                tr.t("(no name)", "(sin nombre)")
            } else if m.is_diode() {
                format!(
                    "{} ({})",
                    m.line,
                    if m.is_direct() {
                        tr.t("Direct", "Directo")
                    } else {
                        tr.t("Indirect", "Indirecto")
                    }
                )
            } else {
                m.line.clone()
            };
            ws.write_string(r, 0, &point, Some(&cell)).map_err(e)?;
            ws.write_string(r, 1, &res, Some(if is_bad { &bad } else { &good }))
                .map_err(e)?;
            ws.write_string(r, 2, &m.display_tagged(), Some(&cell))
                .map_err(e)?;
            let why = if m.note.is_empty() {
                why
            } else {
                format!("{why} · {}", m.note)
            };
            ws.write_string(r, 3, &why, Some(&cell)).map_err(e)?;
            r += 1;
        }
        r += 2;
        ws.write_string(r, 0, &tr.t("Measured with an OWON XDM1051 bench multimeter. Readings are saved automatically while the job is open.", "Medido con un multímetro de banco OWON XDM1051. Las lecturas se guardan solas mientras el trabajo está abierto."), Some(&label)).map_err(e)?;
        ws.activate();
    }

    // ---- Summary
    {
        let mut ws = wb
            .add_worksheet(Some(&tr.t("Summary", "Resumen").replace(" / ", "-")))
            .map_err(e)?;
        ws.set_column(0, 0, 28.0, None).map_err(e)?;
        ws.set_column(1, 4, 18.0, None).map_err(e)?;
        ws.set_column(2, 2, 26.0, None).map_err(e)?;
        ws.fit_to_pages(1, 0);
        ws.write_string(0, 0, &format!("{} · {}", inp.wo, inp.device), Some(&title))
            .map_err(e)?;
        let lines: Vec<String> = {
            let mut v: Vec<String> = Vec::new();
            for m in &marks {
                let l = if m.line.is_empty() {
                    "(no name)".to_owned()
                } else {
                    m.line.clone()
                };
                if !v.contains(&l) {
                    v.push(l);
                }
            }
            v
        };
        let tiles = [
            (
                rows.len() as f64,
                tr.t("Readings saved", "Lecturas guardadas"),
            ),
            (marks.len() as f64, tr.t("Marked points", "Puntos marcados")),
            (lines.len() as f64, tr.t("Lines", "Líneas")),
            (
                attention.len() as f64,
                tr.t("Need attention", "Requieren atención"),
            ),
        ];
        for (i, (n, l)) in tiles.iter().enumerate() {
            ws.set_row(2, 34.0, None).map_err(e)?;
            ws.write_number(2, i as u16, *n, Some(&tile_num))
                .map_err(e)?;
            ws.write_string(3, i as u16, l, Some(&tile_lbl))
                .map_err(e)?;
        }
        // Check one line
        ws.write_string(
            5,
            0,
            &tr.t(
                "Check one line ▸ pick it here:",
                "Revisar una línea ▸ elíjala aquí:",
            ),
            Some(&bold),
        )
        .map_err(e)?;
        let first_by = 10u32;
        let n_lines = lines.len().max(1) as u32;
        let mut pick = fmt();
        pick.set_bg_color(FormatColor::Custom(0xFFF2CC))
            .set_border(FormatBorder::Thin)
            .set_bold();
        ws.write_string(
            5,
            1,
            lines.first().map(|s| s.as_str()).unwrap_or(""),
            Some(&pick),
        )
        .map_err(e)?;
        if !lines.is_empty() {
            let dv = DataValidation::new(
                DataValidationType::ListFormula {
                    ignore_blank: true,
                    formula: format!("={}", by_line_range('A', first_by, n_lines)),
                },
                Some(InputMessageOptions {
                    title: tr.t("Line", "Línea"),
                    message: tr.t(
                        "Pick a line to see its readings",
                        "Elija una línea para ver sus lecturas",
                    ),
                }),
                None,
            );
            ws.data_validation_cell(5, 1, &dv).map_err(e)?;
        }
        let rng = |c: char| by_line_range(c, first_by, n_lines);
        for (i, (lbl, col)) in [
            (tr.t("Mode", "Modo"), 'B'),
            (tr.t("Last reading", "Última lectura"), 'C'),
            (tr.t("Times measured", "Veces medida"), 'D'),
            (tr.t("Result", "Resultado"), 'E'),
        ]
        .iter()
        .enumerate()
        {
            let r = 6 + i as u32;
            ws.write_string(r, 0, lbl, Some(&label)).map_err(e)?;
            ws.write_formula(
                r,
                1,
                &format!(
                    "=IFERROR(INDEX({},MATCH($B$6,{},0)),\"\")",
                    rng(*col),
                    rng('A')
                ),
                Some(&bold),
            )
            .map_err(e)?;
        }
        // By line table
        let hdr = [
            tr.t("Line", "Línea"),
            tr.t("Mode", "Modo"),
            tr.t("Last reading", "Última lectura"),
            tr.t("Times measured", "Veces medida"),
            tr.t("Result", "Resultado"),
        ];
        ws.write_string(first_by, 0, &tr.t("By line", "Por línea"), Some(&bold))
            .map_err(e)?;
        let hr = first_by + 1;
        for (c, h) in hdr.iter().enumerate() {
            ws.write_string(hr, c as u16, h, Some(&head)).map_err(e)?;
        }
        for (i, l) in lines.iter().enumerate() {
            let r = hr + 1 + i as u32;
            let ms: Vec<&&Mark> = marks
                .iter()
                .filter(|m| {
                    (if m.line.is_empty() {
                        "(no name)"
                    } else {
                        m.line.as_str()
                    }) == l
                })
                .collect();
            let last = ms.last().unwrap();
            let mode_txt = if last.is_diode() {
                let ind = ms
                    .iter()
                    .rev()
                    .find(|m| !m.is_direct())
                    .map(|m| m.display_tagged());
                let dir = ms
                    .iter()
                    .rev()
                    .find(|m| m.is_direct())
                    .map(|m| m.display_tagged());
                ws.write_string(
                    r,
                    2,
                    &format!(
                        "IND {} | DIR {}",
                        ind.unwrap_or("—".into()),
                        dir.unwrap_or("—".into())
                    ),
                    Some(&cell),
                )
                .map_err(e)?;
                "Diode".to_owned()
            } else {
                ws.write_string(r, 2, &last.display_tagged(), Some(&cell))
                    .map_err(e)?;
                last.mode.clone()
            };
            ws.write_string(r, 0, l, Some(&cell)).map_err(e)?;
            ws.write_string(r, 1, &mode_txt, Some(&cell)).map_err(e)?;
            ws.write_number(r, 3, ms.len() as f64, Some(&cell))
                .map_err(e)?;
            let any_bad = ms.iter().any(|m| verdict(m, &tr).2);
            let (res, _, _) = verdict(last, &tr);
            ws.write_string(r, 4, &res, Some(if any_bad { &bad } else { &good }))
                .map_err(e)?;
        }
    }

    // ---- Marked readings + All readings
    let headers_all = [
        "Time",
        "Kind",
        "Mode",
        "Line",
        "Diode",
        "Value",
        "Unit",
        "Shown",
        "Note",
        "Work order",
        "Device",
    ];
    for (sheet, only_marks) in [
        (tr.t("Marked readings", "Lecturas marcadas"), true),
        (tr.t("All readings", "Todas las lecturas"), false),
    ] {
        let name: String = sheet.replace(" / ", "-").chars().take(31).collect();
        let mut ws = wb.add_worksheet(Some(&name)).map_err(e)?;
        ws.set_column(0, 0, 20.0, None).map_err(e)?;
        ws.set_column(3, 3, 24.0, None).map_err(e)?;
        ws.set_column(7, 10, 16.0, None).map_err(e)?;
        // newest reading on top
        let list: Vec<&CsvRow> = rows
            .iter()
            .rev()
            .filter(|r| !only_marks || r.kind == "mark")
            .collect();
        for (c, h) in headers_all.iter().enumerate() {
            ws.write_string(0, c as u16, h, Some(&head)).map_err(e)?;
        }
        for (i, row) in list.iter().enumerate() {
            let r = 1 + i as u32;
            let m = &row.mark;
            match m.ts {
                Some(t) => {
                    use chrono::{Datelike, Timelike};
                    let dt = DateTime::new(
                        t.year() as i16,
                        t.month() as i8,
                        t.day() as i8,
                        t.hour() as i8,
                        t.minute() as i8,
                        t.second() as f64 + t.nanosecond() as f64 / 1e9,
                    );
                    ws.write_datetime(r, 0, &dt, Some(&date_f)).map_err(e)?;
                }
                None => ws.write_string(r, 0, &m.ts_raw, Some(&base)).map_err(e)?,
            }
            ws.write_string(r, 1, &row.kind, Some(&base)).map_err(e)?;
            ws.write_string(r, 2, &m.mode, Some(&base)).map_err(e)?;
            ws.write_string(r, 3, &m.line, Some(&base)).map_err(e)?;
            let dt = match m.diode_type.as_str() {
                "Direct" => tr.t("Direct", "Directo"),
                "Indirect" => tr.t("Indirect", "Indirecto"),
                other => other.to_owned(),
            };
            ws.write_string(r, 4, &dt, Some(&base)).map_err(e)?;
            if m.value.is_finite() {
                ws.write_number(r, 5, m.value, Some(&num_f)).map_err(e)?;
            } else {
                ws.write_string(r, 5, "OL", Some(&base)).map_err(e)?;
            }
            ws.write_string(r, 6, &m.unit, Some(&base)).map_err(e)?;
            ws.write_string(r, 7, &m.shown_tagged(), Some(&base))
                .map_err(e)?;
            ws.write_string(r, 8, &m.note, Some(&base)).map_err(e)?;
            ws.write_string(r, 9, &m.wo, Some(&base)).map_err(e)?;
            ws.write_string(r, 10, &m.device, Some(&base)).map_err(e)?;
        }
        let last = list.len().max(1) as u32;
        let cols: Vec<TableColumn> = headers_all
            .iter()
            .map(|h| TableColumn {
                header: Some(h.to_string()),
                ..Default::default()
            })
            .collect();
        ws.add_table(
            0,
            0,
            last,
            (headers_all.len() - 1) as u16,
            Some(TableOptions {
                columns: Some(cols),
                style_type: TableStyleType::Medium,
                style_type_number: 2,
                ..Default::default()
            }),
        )
        .map_err(e)?;
        ws.freeze_panes(1, 0);
    }

    // ---- How to use
    {
        let mut ws = wb
            .add_worksheet(Some(&tr.t("How to use", "Cómo usar").replace(" / ", "-")))
            .map_err(e)?;
        ws.set_column(0, 0, 100.0, None).map_err(e)?;
        let lines = [
            tr.t("How to use this file", "Cómo usar este archivo"),
            tr.t("Report: the page for the customer. Print it or save it as PDF.", "Reporte: la página para el cliente. Imprímala o guárdela como PDF."),
            tr.t("Summary: totals, one row per line, and 'Check one line' – pick a line in the yellow box.", "Resumen: totales, una fila por línea y 'Revisar una línea' – elija una línea en la casilla amarilla."),
            tr.t("Marked readings: only the readings you saved with Mark. Use the arrows in the header to filter.", "Lecturas marcadas: solo las que guardó con Mark. Use las flechas del encabezado para filtrar."),
            tr.t("All readings: every reading saved during the job (one per second).", "Todas las lecturas: cada lectura guardada durante el trabajo (una por segundo)."),
            tr.t("Diode: Indirect = red probe on ground; Direct = black probe on ground. Under 50 mV means a short.", "Diodo: Indirecto = punta roja a tierra; Directo = punta negra a tierra. Menos de 50 mV es un corto."),
            tr.t("The recording files (.xlsx, one per work order, device and day) in the same folder are the originals; this file is made from them.", "Los archivos de grabación (.xlsx, uno por orden, equipo y día) en la misma carpeta son los originales; este archivo se hace a partir de ellos."),
        ];
        for (i, l) in lines.iter().enumerate() {
            ws.write_string(
                i as u32 * 2,
                0,
                l,
                Some(if i == 0 { &title } else { &base }),
            )
            .map_err(e)?;
        }
    }
    wb.close().map_err(e)?;
    std::fs::rename(&tmp, &path).map_err(|err| {
        let _ = std::fs::remove_file(&tmp);
        if err.kind() == std::io::ErrorKind::PermissionDenied {
            "the report is open in Excel – close it and save again".to_owned()
        } else {
            err.to_string()
        }
    })?;
    Ok(path)
}

/// RustyMeter-log.xlsx: one row per job in the folder.
pub fn make_master_log(folder: &Path) -> Result<PathBuf, String> {
    let jobs: Vec<JobInfo> = job::scan_jobs(folder);
    let path = folder.join("RustyMeter-log.xlsx");
    let tmp = super::store::tmp_path(&path);
    let wb = Workbook::new(&tmp.to_string_lossy()).map_err(e)?;
    let mut ws = wb.add_worksheet(Some("Jobs")).map_err(e)?;
    let base = fmt();
    let headers = [
        "Last used",
        "Work order",
        "Device",
        "Readings",
        "Marked",
        "Report file",
    ];
    ws.set_column(0, 0, 18.0, None).map_err(e)?;
    ws.set_column(1, 2, 26.0, None).map_err(e)?;
    ws.set_column(5, 5, 50.0, None).map_err(e)?;
    let mut date_f = fmt();
    date_f.set_num_format("yyyy-mm-dd hh:mm");
    for (i, j) in jobs.iter().enumerate() {
        use chrono::{Datelike, Timelike};
        let r = 1 + i as u32;
        let t = j.last;
        ws.write_datetime(
            r,
            0,
            &DateTime::new(
                t.year() as i16,
                t.month() as i8,
                t.day() as i8,
                t.hour() as i8,
                t.minute() as i8,
                t.second() as f64,
            ),
            Some(&date_f),
        )
        .map_err(e)?;
        ws.write_string(r, 1, &j.wo, Some(&base)).map_err(e)?;
        ws.write_string(r, 2, &j.device, Some(&base)).map_err(e)?;
        ws.write_number(r, 3, j.readings as f64, Some(&base))
            .map_err(e)?;
        ws.write_number(r, 4, j.marked as f64, Some(&base))
            .map_err(e)?;
        let rp = report_path(folder, &j.wo, &j.device);
        if rp.exists() {
            let name = rp.file_name().unwrap().to_string_lossy().into_owned();
            ws.write_url(r, 5, &format!("external:{name}"), Some(&base))
                .map_err(e)?;
        }
    }
    let cols: Vec<TableColumn> = headers
        .iter()
        .map(|h| TableColumn {
            header: Some(h.to_string()),
            ..Default::default()
        })
        .collect();
    ws.add_table(
        0,
        0,
        jobs.len().max(1) as u32,
        5,
        Some(TableOptions {
            columns: Some(cols),
            style_type: TableStyleType::Medium,
            style_type_number: 2,
            ..Default::default()
        }),
    )
    .map_err(e)?;
    ws.freeze_panes(1, 0);
    wb.close().map_err(e)?;
    std::fs::rename(&tmp, &path).map_err(|err| {
        let _ = std::fs::remove_file(&tmp);
        if err.kind() == std::io::ErrorKind::PermissionDenied {
            "the log is open in Excel".to_owned()
        } else {
            err.to_string()
        }
    })?;
    Ok(path)
}

/// Export the filtered readings from the history window.
pub fn export_history(folder: &Path, marks: &[Mark], ids: &[usize]) -> Result<PathBuf, String> {
    let _ = std::fs::create_dir_all(folder);
    let path = folder.join(format!(
        "History-export_{}.xlsx",
        chrono::Local::now().format("%Y-%m-%d_%H%M%S")
    ));
    let wb = Workbook::new(&path.to_string_lossy()).map_err(e)?;
    let mut ws = wb.add_worksheet(Some("Readings")).map_err(e)?;
    let base = fmt();
    let mut date_f = fmt();
    date_f.set_num_format("yyyy-mm-dd hh:mm:ss");
    let headers = [
        "Time",
        "Mode",
        "Line",
        "Diode",
        "Value",
        "Shown",
        "Note",
        "Work order",
        "Device",
    ];
    ws.set_column(0, 0, 20.0, None).map_err(e)?;
    ws.set_column(2, 2, 24.0, None).map_err(e)?;
    ws.set_column(5, 8, 18.0, None).map_err(e)?;
    for (i, &k) in ids.iter().enumerate() {
        let m = &marks[k];
        let r = 1 + i as u32;
        match m.ts {
            Some(t) => {
                use chrono::{Datelike, Timelike};
                ws.write_datetime(
                    r,
                    0,
                    &DateTime::new(
                        t.year() as i16,
                        t.month() as i8,
                        t.day() as i8,
                        t.hour() as i8,
                        t.minute() as i8,
                        t.second() as f64,
                    ),
                    Some(&date_f),
                )
                .map_err(e)?;
            }
            None => ws.write_string(r, 0, &m.ts_raw, Some(&base)).map_err(e)?,
        }
        ws.write_string(r, 1, &m.mode, Some(&base)).map_err(e)?;
        ws.write_string(r, 2, &m.line, Some(&base)).map_err(e)?;
        ws.write_string(r, 3, crate::brand::word(&m.diode_type), Some(&base))
            .map_err(e)?;
        if m.value.is_finite() {
            ws.write_number(r, 4, m.value, Some(&base)).map_err(e)?;
        } else {
            ws.write_string(r, 4, "OL", Some(&base)).map_err(e)?;
        }
        ws.write_string(r, 5, &m.display_tagged(), Some(&base))
            .map_err(e)?;
        ws.write_string(r, 6, &m.note, Some(&base)).map_err(e)?;
        ws.write_string(r, 7, &m.wo, Some(&base)).map_err(e)?;
        ws.write_string(r, 8, &m.device, Some(&base)).map_err(e)?;
    }
    let cols: Vec<TableColumn> = headers
        .iter()
        .map(|h| TableColumn {
            header: Some(h.to_string()),
            ..Default::default()
        })
        .collect();
    ws.add_table(
        0,
        0,
        ids.len().max(1) as u32,
        (headers.len() - 1) as u16,
        Some(TableOptions {
            columns: Some(cols),
            style_type: TableStyleType::Medium,
            style_type_number: 2,
            ..Default::default()
        }),
    )
    .map_err(e)?;
    ws.freeze_panes(1, 0);
    wb.close().map_err(e)?;
    Ok(path)
}

/// Copy a file to the network folder (best effort).
pub fn net_copy(file: &Path, net_folder: &str) -> Result<(), String> {
    let dir = Path::new(net_folder);
    if net_folder.trim().is_empty() || !dir.is_dir() {
        return Err("network folder not reachable".into());
    }
    std::fs::copy(file, dir.join(file.file_name().unwrap_or_default()))
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_one_line_ranges_cover_exactly_the_data_rows() {
        // title on 0-based row 10 -> header Excel row 12 -> data Excel rows 13..=12+n
        assert_eq!(by_line_range('A', 10, 3), "$A$13:$A$15");
        assert_eq!(by_line_range('E', 10, 1), "$E$13:$E$13");
        assert_eq!(by_line_range('B', 10, 0), "$B$13:$B$13");
        assert_eq!(format!("={}", by_line_range('A', 10, 2)), "=$A$13:$A$14");
    }

    #[test]
    fn job_rows_filter_by_device() {
        let dir = std::env::temp_dir().join(format!("rm_jobdev_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let hdr = "timestamp,kind,mode,value,unit,shown,line,note,diode_type,work_order,device";
        for (name, dev, t) in [
            (
                "BMP-WO-000001_iPhone-12_2026-11-28.csv",
                "iPhone 12",
                "10:00:00",
            ),
            ("BMP-WO-000001_iPad_2026-11-28.csv", "iPad", "11:00:00"),
            ("BMP-WO-000001_2026-11-27.csv", "", "09:00:00"),
        ] {
            std::fs::write(
                dir.join(name),
                format!("{hdr}\n2026-11-28 {t}.000,mark,VDC,3.8,V,3.8 V,L,,,BMP-WO-000001,{dev}\n"),
            )
            .unwrap();
        }
        assert_eq!(job_rows(&dir, "BMP-WO-000001").len(), 3);
        let r = job_rows_for(&dir, "BMP-WO-000001", "iPhone 12");
        assert_eq!(r.len(), 2); // its own file + the file without a device
        assert!(r.iter().all(|x| x.mark.device != "iPad"));
        assert_eq!(device_from_name("NO-WO_2026-11-28.xlsx"), "");
        assert_eq!(device_from_name("A-1_Dev_2026-11-28_part2.xlsx"), "Dev");
    }

    #[test]
    fn report_builds() {
        let dir = std::env::temp_dir().join(format!("rm_report_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("BMP-WO-007307_iPhone-12_2026-11-28.csv");
        std::fs::write(
            &f,
            format!(
                "{}\n2026-11-28 10:00:00.000,auto,VDC,3.8,VDC,3.80000 VDC,,,,BMP-WO-007307,iPhone 12\n2026-11-28 10:00:01.000,mark,Diode,0.452,V,0.452 V,PP_VDD_MAIN,,Indirect,BMP-WO-007307,iPhone 12\n2026-11-28 10:00:02.000,mark,Diode,0.01,V,0.010 V,PP_BATT,short found,Direct,BMP-WO-007307,iPhone 12\n",
                "timestamp,kind,mode,value,unit,shown,line,note,diode_type,work_order,device"
            ),
        )
        .unwrap();
        let p = make_job_report(&ReportInput {
            folder: &dir,
            wo: "BMP-WO-007307",
            device: "iPhone 12",
            lang: "en+es",
            shop: "Shop",
        })
        .unwrap();
        assert!(p.exists());
        let log = make_master_log(&dir).unwrap();
        assert!(log.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn report_all_languages_and_odd_text() {
        let dir = std::env::temp_dir().join(format!("rm_report_lang_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let wo = "BMP-WO-000042";
        let dev = "Teléfono \"Ñandú\", 5G / A-12";
        let today = chrono::Local::now().date_naive();
        let path = dir.join(job::csv_name(wo, dev, today));
        let mut rec = job::Recorder::default();
        for (kind, line, note, v) in [
            ("auto", "", "", 3.3),
            (
                "mark",
                "PP_VDD, MAIN",
                "has \"quotes\", commas\nand a new line",
                0.012,
            ),
            ("mark", "Línea ñ", "", f64::NAN),
        ] {
            let row = job::Row {
                kind,
                mode: "Diode".into(),
                value: v,
                unit: "V".into(),
                shown: format!("{v} V"),
                line: line.into(),
                note: note.into(),
                diode_type: "Direct".into(),
                wo: wo.into(),
                device: dev.into(),
            };
            rec.write(&path, &row).unwrap();
        }
        rec.close();
        let marks = super::super::history::read_marks(&path);
        assert_eq!(marks.len(), 2);
        assert_eq!(marks[0].line, "PP_VDD, MAIN");
        assert_eq!(marks[0].note, "has \"quotes\", commas\nand a new line");
        assert_eq!(marks[0].device, dev);
        assert!(marks[1].is_ol());
        for lang in ["en", "es", "en+es"] {
            let p = make_job_report(&ReportInput {
                folder: &dir,
                wo,
                device: dev,
                lang,
                shop: "Shop",
            })
            .unwrap();
            assert!(p.exists(), "{lang}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn recorder_falls_back_when_file_is_locked() {
        let dir = std::env::temp_dir().join(format!("rm_lock_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("BMP-WO-000001_X_2026-11-28.xlsx");
        // a folder with the file's name can't be opened as a file
        std::fs::create_dir_all(&path).unwrap();
        let mut rec = job::Recorder::default();
        let row = job::Row {
            kind: "auto",
            mode: "VDC".into(),
            value: 1.0,
            ..Default::default()
        };
        rec.write(&path, &row).unwrap();
        rec.close();
        let alt = dir.join("BMP-WO-000001_X_2026-11-28_part2.xlsx");
        assert_eq!(super::super::store::read_file(&alt).len(), 1);
        assert_eq!(
            job::wo_from_name("BMP-WO-000001_X_2026-11-28_part2.xlsx").as_deref(),
            Some("BMP-WO-000001")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn verdicts() {
        let tr = Tr("en");
        let mut m = Mark {
            ts_raw: String::new(),
            ts: None,
            mode: "Diode".into(),
            value: 0.01,
            unit: "V".into(),
            shown: String::new(),
            line: "X".into(),
            note: String::new(),
            diode_type: "Direct".into(),
            wo: String::new(),
            device: String::new(),
            file: PathBuf::new(),
            edited: String::new(),
            unsaved: false,
        };
        assert_eq!(verdict(&m, &tr).0, "Short");
        m.value = 0.45;
        assert_eq!(verdict(&m, &tr).0, "OK");
        m.mode = "VDC".into();
        m.value = 0.0;
        assert!(verdict(&m, &tr).2);
    }
}
