//! Stream panel: a small read-only web page that OBS shows as a browser
//! source (448 x 252, the size of one camera tile). It only ever answers
//! GET requests with the page, its fonts and the current reading; nothing
//! on it can change the meter or the app.

use std::sync::{Arc, RwLock};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;

pub const DEFAULT_PORT: u16 = 8765;

const PAGE: &str = include_str!("../../assets/stream/panel.html");
const FONT_I7: &[u8] = include_bytes!("../../assets/stream/inter-latin-700-normal.woff2");
const FONT_I8: &[u8] = include_bytes!("../../assets/stream/inter-latin-800-normal.woff2");
/// Greek letters (Ω, μ) for the same font.
const FONT_IG7: &[u8] = include_bytes!("../../assets/stream/inter-greek-700-normal.woff2");
const FONT_IG8: &[u8] = include_bytes!("../../assets/stream/inter-greek-800-normal.woff2");
// Old layouts (448 x 84 and 324 x 90), kept until OBS is switched over.
const FONT_M6: &[u8] = include_bytes!("../../assets/stream/montserrat-latin-600-normal.woff2");
const FONT_M8: &[u8] = include_bytes!("../../assets/stream/montserrat-latin-800-normal.woff2");
const FONT_J7: &[u8] = include_bytes!("../../assets/stream/jetbrains-mono-latin-700-normal.woff2");
const FONT_JG7: &[u8] = include_bytes!("../../assets/stream/jetbrains-mono-greek-700-normal.woff2");

/// What the page shows right now.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct Snap {
    pub connected: bool,
    pub mode: String,
    /// Empty = no reading (the page shows dashes).
    pub value: String,
    pub unit: String,
    /// Newest first, at most three: (value, unit).
    pub last: Vec<(String, String)>,
    pub title: String,
    pub label: String,
}

/// A running panel server. Dropping it stops the server.
pub struct Server {
    pub port: u16,
    pub lan: bool,
    _stop: oneshot::Sender<()>,
}

/// One HTTP answer: status line, content type, cache rule, body.
struct Reply {
    status: &'static str,
    ctype: &'static str,
    cache: &'static str,
    body: Vec<u8>,
}

fn reply(status: &'static str, ctype: &'static str, cache: &'static str, body: Vec<u8>) -> Reply {
    Reply {
        status,
        ctype,
        cache,
        body,
    }
}

/// Answer for one request line ("GET /data HTTP/1.1"). Read-only by design:
/// anything but GET on a known path is refused.
fn respond(request_line: &str, snap: &Snap) -> Reply {
    let mut parts = request_line.split_ascii_whitespace();
    let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    if method != "GET" {
        return reply(
            "405 Method Not Allowed",
            "text/plain",
            "no-store",
            b"read only".to_vec(),
        );
    }
    let path = target.split(['?', '#']).next().unwrap_or("");
    const FONT: &str = "public, max-age=86400";
    match path {
        "/" | "/index.html" => reply(
            "200 OK",
            "text/html; charset=utf-8",
            "no-store",
            PAGE.as_bytes().to_vec(),
        ),
        "/data" => reply(
            "200 OK",
            "application/json",
            "no-store",
            serde_json::to_vec(snap).unwrap_or_else(|_| b"{}".to_vec()),
        ),
        "/favicon.ico" => reply("204 No Content", "image/x-icon", FONT, Vec::new()),
        "/f/i7.woff2" => reply("200 OK", "font/woff2", FONT, FONT_I7.to_vec()),
        "/f/i8.woff2" => reply("200 OK", "font/woff2", FONT, FONT_I8.to_vec()),
        "/f/ig7.woff2" => reply("200 OK", "font/woff2", FONT, FONT_IG7.to_vec()),
        "/f/ig8.woff2" => reply("200 OK", "font/woff2", FONT, FONT_IG8.to_vec()),
        "/f/m6.woff2" => reply("200 OK", "font/woff2", FONT, FONT_M6.to_vec()),
        "/f/m8.woff2" => reply("200 OK", "font/woff2", FONT, FONT_M8.to_vec()),
        "/f/j7.woff2" => reply("200 OK", "font/woff2", FONT, FONT_J7.to_vec()),
        "/f/jg7.woff2" => reply("200 OK", "font/woff2", FONT, FONT_JG7.to_vec()),
        _ => reply(
            "404 Not Found",
            "text/plain",
            "no-store",
            b"not found".to_vec(),
        ),
    }
}

async fn handle(mut sock: TcpStream, snap: &Arc<RwLock<Snap>>) -> std::io::Result<()> {
    // Only the request line matters; stop at the end of the headers or 4 KB.
    let mut buf = Vec::with_capacity(512);
    let mut chunk = [0u8; 512];
    while buf.len() < 4096 && !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = sock.read(&mut chunk).await?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let text = String::from_utf8_lossy(&buf);
    let line = text.lines().next().unwrap_or("");
    let r = {
        let s = snap.read().map(|s| s.clone()).unwrap_or_default();
        respond(line, &s)
    };
    let head = format!(
        "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: {}\r\n\
         X-Content-Type-Options: nosniff\r\n\
         Content-Security-Policy: default-src 'self'; style-src 'unsafe-inline'; \
         script-src 'unsafe-inline'; frame-ancestors 'none'\r\n\
         Connection: close\r\n\r\n",
        r.status,
        r.ctype,
        r.body.len(),
        r.cache
    );
    sock.write_all(head.as_bytes()).await?;
    sock.write_all(&r.body).await?;
    sock.shutdown().await
}

/// Start serving. `lan` = also answer other computers on the network;
/// otherwise this PC only.
pub fn start(port: u16, lan: bool, snap: Arc<RwLock<Snap>>) -> Result<Server, String> {
    let ip = if lan { [0, 0, 0, 0] } else { [127, 0, 0, 1] };
    let std_listener = std::net::TcpListener::bind((std::net::Ipv4Addr::from(ip), port))
        .map_err(|e| e.to_string())?;
    std_listener
        .set_nonblocking(true)
        .map_err(|e| e.to_string())?;
    let (stop_tx, mut stop_rx) = oneshot::channel::<()>();
    tokio::spawn(async move {
        let Ok(listener) = TcpListener::from_std(std_listener) else {
            return;
        };
        // a browser source needs one or two connections at a time
        let slots = Arc::new(tokio::sync::Semaphore::new(32));
        loop {
            tokio::select! {
                _ = &mut stop_rx => break,
                accepted = listener.accept() => match accepted {
                    Ok((sock, _)) => {
                        let Ok(permit) = slots.clone().try_acquire_owned() else {
                            continue; // too many at once: drop this one
                        };
                        let snap = snap.clone();
                        tokio::spawn(async move {
                            let _ = tokio::time::timeout(
                                Duration::from_secs(5),
                                handle(sock, &snap),
                            )
                            .await;
                            drop(permit);
                        });
                    }
                    Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
                },
            }
        }
    });
    Ok(Server {
        port,
        lan,
        _stop: stop_tx,
    })
}

/// This PC's address on the network (no packet is sent to find it).
pub fn lan_ip() -> Option<std::net::IpAddr> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    let ip = s.local_addr().ok()?.ip();
    (!ip.is_unspecified() && !ip.is_loopback()).then_some(ip)
}

/// The unit as the meter's screen writes it: DC/AC belongs to the mode,
/// and resistance is Ω ("mVDC" -> "mV", "kOhm" -> "kΩ", "°C" stays).
pub fn meter_unit(unit: &str) -> String {
    let u = unit.trim().replace("Ohm", "Ω");
    for kind in ["DC", "AC"] {
        if let Some(base) = u.strip_suffix(kind)
            && (base.ends_with('V') || base.ends_with('A'))
        {
            return base.to_owned();
        }
    }
    u
}

/// The mode name on the panel: capitals, short enough to sit beside the
/// longest reading ("4W Ohm" -> "4W Ω", "Period" -> "PER").
pub fn panel_mode(label: &str) -> String {
    match label {
        "4W Ohm" => "4W Ω".to_owned(),
        "Period" => "PER".to_owned(),
        other => other.to_uppercase(),
    }
}

/// "3.3012 VDC" -> ("3.3012", "VDC"); "OL" -> ("OL", "").
pub fn split_value(text: &str) -> (String, String) {
    match text.trim().rsplit_once(' ') {
        Some((v, u)) if !v.trim().is_empty() => (v.trim().to_owned(), u.to_owned()),
        _ => (text.trim().to_owned(), String::new()),
    }
}

impl super::MyApp {
    /// The address to paste into OBS.
    pub(super) fn stream_address(&self) -> String {
        let host = if self.stream_lan {
            lan_ip()
                .map(|ip| ip.to_string())
                .unwrap_or_else(|| "127.0.0.1".to_owned())
        } else {
            "127.0.0.1".to_owned()
        };
        format!("http://{host}:{}/", self.stream_port)
    }

    /// Keep the server matching the settings and publish the current reading.
    /// Called every frame, also while the window is minimized.
    pub(super) fn stream_tick(&mut self) {
        let want = self
            .stream_on
            .then_some((self.stream_port, self.stream_lan));
        let have = self.stream_server.as_ref().map(|s| (s.port, s.lan));
        if want != have {
            if have.is_some() {
                // Stop the old one first and give it a moment to let go of the
                // port: starting right away on the same port would fail.
                self.stream_server = None;
                self.stream_error = None;
                self.stream_retry = Some(std::time::Instant::now());
            }
            match want {
                None => {
                    self.stream_error = None;
                    self.stream_retry = None;
                }
                Some((port, lan)) => {
                    // a failed start (port in use) is tried again every second
                    let pause = if self.stream_error.is_some() {
                        1000
                    } else {
                        300
                    };
                    let waiting = self
                        .stream_retry
                        .is_some_and(|t| t.elapsed() < Duration::from_millis(pause));
                    if !waiting {
                        match start(port, lan, self.stream_snap.clone()) {
                            Ok(s) => {
                                self.stream_server = Some(s);
                                self.stream_error = None;
                                self.stream_retry = None;
                            }
                            Err(e) => {
                                self.stream_error = Some((port, lan, e));
                                self.stream_retry = Some(std::time::Instant::now());
                            }
                        }
                    }
                }
            }
        }
        if self.stream_server.is_none() {
            return;
        }
        let snap = self.stream_snap_now();
        if let Ok(mut cur) = self.stream_snap.write()
            && *cur != snap
        {
            *cur = snap;
        }
    }

    fn stream_snap_now(&mut self) -> Snap {
        let connected = self.connection_state == super::ConnectionState::Connected;
        // Never show an old number: a reading counts only while new samples
        // keep arriving. Checked on the wall clock here because the app's own
        // 3 s check does not run while the window is minimized.
        let now = std::time::Instant::now();
        if self.last_sample_time != self.stream_seen_sample {
            self.stream_seen_sample = self.last_sample_time;
            self.stream_seen_at = (self.last_sample_time != 0.0).then_some(now);
        }
        let max_age =
            Duration::from_secs_f64((2.5 * self.poll_interval_ms as f64 / 1000.0).max(3.0));
        let fresh = self
            .stream_seen_at
            .is_some_and(|t| now.duration_since(t) <= max_age);
        let live = connected && fresh && self.curr_meas.is_finite() && !self.scpi_is_psu;
        let (value, unit) = if live {
            self.dib_lcd_text()
        } else {
            (String::new(), String::new())
        };
        // last measurements: marks made since the app started, newest first
        let key = (self.dib.marks_gen, self.dib.marks.len());
        if self.stream_last_key != Some(key) {
            self.stream_last_key = Some(key);
            let since = self.stream_since;
            let mut recent: Vec<&super::history::Mark> = self
                .dib
                .marks
                .iter()
                .filter(|m| m.ts.is_some_and(|t| t >= since))
                .collect();
            recent.sort_by_key(|m| std::cmp::Reverse(m.ts));
            self.stream_last = recent
                .into_iter()
                .take(3)
                .map(|m| split_value(&m.display()))
                .collect();
        }
        Snap {
            connected,
            mode: panel_mode(&self.dib_mode_label()),
            value,
            unit: meter_unit(&unit),
            last: self.stream_last.clone(),
            title: crate::brand::tr("MULTIMETER", "MULTÍMETRO").to_owned(),
            label: crate::brand::tr("LAST MEASUREMENTS", "ÚLTIMAS MEDICIONES").to_owned(),
        }
    }

    /// Settings block for the stream panel.
    pub(super) fn stream_settings_ui(&mut self, ui: &mut egui::Ui) {
        use crate::brand::tr;
        ui.checkbox(
            &mut self.stream_on,
            tr(
                "Show the meter on a web page for OBS",
                "Mostrar el medidor en una página web para OBS",
            ),
        );
        if !self.stream_on {
            return;
        }
        ui.horizontal(|ui| {
            ui.radio_value(
                &mut self.stream_lan,
                false,
                tr("This PC only", "Solo esta PC"),
            );
            ui.radio_value(&mut self.stream_lan, true, tr("My network", "Mi red"));
        });
        if self.stream_lan {
            ui.label(tr(
                "Any device on your network can view the readings. View only: \
                 the page cannot change the meter.",
                "Cualquier equipo de tu red puede ver las lecturas. Solo lectura: \
                 la página no puede cambiar el medidor.",
            ));
        }
        ui.horizontal(|ui| {
            ui.label(tr("Port:", "Puerto:"));
            ui.add(
                egui::DragValue::new(&mut self.stream_port)
                    .range(1024..=65535)
                    .update_while_editing(false),
            );
        });
        if let Some((_, _, err)) = &self.stream_error {
            ui.colored_label(
                egui::Color32::from_rgb(255, 120, 110),
                crate::trf!(
                    "⚠ Could not start the panel: {}",
                    "⚠ No se pudo iniciar el panel: {}",
                    err
                ),
            );
            return;
        }
        let addr = self.stream_address();
        ui.horizontal(|ui| {
            ui.label(tr("Address for OBS:", "Dirección para OBS:"));
            ui.monospace(&addr);
            if ui.button(tr("Copy", "Copiar")).clicked() {
                ui.ctx().copy_text(addr.clone());
            }
        });
        ui.label(tr(
            "In OBS: add a Browser source and paste the address. Main stream: add ?layout=main, \
             Width 280, Height 78. Vertical: ?layout=vertical, Width 511, Height 142. \
             Compact (vertical Schematics/Main Monitor): ?layout=compact, Width 312, Height 87.",
            "En OBS: agrega una fuente Navegador y pega la dirección. Principal: ?layout=main, \
             Ancho 280, Alto 78. Vertical: ?layout=vertical, Ancho 511, Alto 142. \
             Compacto: ?layout=compact, Ancho 312, Alto 87.",
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(line: &str, snap: &Snap) -> (String, String) {
        let r = respond(line, snap);
        (
            r.status.to_owned(),
            String::from_utf8_lossy(&r.body).into_owned(),
        )
    }

    #[test]
    fn page_data_and_fonts_are_served() {
        let snap = Snap {
            connected: true,
            mode: "VDC".into(),
            value: "03.3012".into(),
            unit: "VDC".into(),
            last: vec![("3.8012".into(), "VDC".into())],
            ..Default::default()
        };
        let (st, page) = body("GET / HTTP/1.1", &snap);
        assert_eq!(st, "200 OK");
        assert!(
            page.contains("layout=")
                && page.contains(".compact #n")
                && page.contains(".old-main #o")
        );
        let (st, data) = body("GET /data?x=1 HTTP/1.1", &snap);
        assert_eq!(st, "200 OK");
        let v: serde_json::Value = serde_json::from_str(&data).unwrap();
        assert_eq!(v["value"], "03.3012");
        assert_eq!(v["last"][0][1], "VDC");
        assert_eq!(
            respond("GET /f/i8.woff2 HTTP/1.1", &snap).ctype,
            "font/woff2"
        );
    }

    #[test]
    fn the_panel_is_read_only() {
        let snap = Snap::default();
        for line in [
            "POST /data HTTP/1.1",
            "PUT / HTTP/1.1",
            "DELETE /data HTTP/1.1",
        ] {
            assert_eq!(body(line, &snap).0, "405 Method Not Allowed", "{line}");
        }
        for line in ["GET /../app.ron HTTP/1.1", "GET /agent.token HTTP/1.1", ""] {
            assert_ne!(body(line, &snap).0, "200 OK", "{line}");
        }
    }

    #[test]
    fn the_page_never_loads_anything_from_outside() {
        assert!(!PAGE.contains("http://") && !PAGE.contains("https://"));
        // values go in as text, never as markup
        assert!(!PAGE.contains("innerHTML"));
    }

    #[test]
    fn units_and_modes_read_like_the_meter() {
        assert_eq!(meter_unit("mVDC"), "mV");
        assert_eq!(meter_unit("VAC"), "V");
        assert_eq!(meter_unit("mADC"), "mA");
        assert_eq!(meter_unit("kOhm"), "kΩ");
        assert_eq!(meter_unit("MOhm"), "MΩ");
        assert_eq!(meter_unit("°C"), "°C");
        assert_eq!(meter_unit("mV"), "mV");
        assert_eq!(meter_unit(""), "");
        assert_eq!(panel_mode("VDC"), "VDC");
        assert_eq!(panel_mode("Ohm"), "OHM");
        assert_eq!(panel_mode("4W Ohm"), "4W Ω");
        assert_eq!(panel_mode("Period"), "PER");
        assert_eq!(panel_mode("Diode"), "DIODE");
    }

    #[test]
    fn diode_and_continuity_read_like_the_meter() {
        use crate::multimeter::MeterMode;
        let mut a = super::super::MyApp {
            connection_state: super::super::ConnectionState::Connected,
            ..Default::default()
        };
        a.adopt_mode(MeterMode::Diod, None);
        a.curr_meas = 0.9711;
        assert_eq!(a.dib_lcd_text(), ("0.9711".into(), "V".into()));
        a.adopt_mode(MeterMode::Cont, None);
        a.curr_meas = 0.17764;
        let (v, u) = a.dib_lcd_text();
        assert_eq!(v, "0000.2");
        assert_eq!(meter_unit(&u), "Ω");
        a.curr_meas = 512.34;
        assert_eq!(a.dib_lcd_text().0, "0512.3");
        a.curr_meas = -0.04; // lead offset: no minus on a zero reading
        assert_eq!(a.dib_lcd_text().0, "0000.0");
        a.curr_meas = -1.2;
        assert_eq!(a.dib_lcd_text().0, "-0001.2");
        a.adopt_mode(MeterMode::Diod, None);
        a.curr_meas = -0.00004;
        assert_eq!(a.dib_lcd_text().0, "0.0000");
        a.adopt_mode(MeterMode::Cont, None);
        a.curr_meas = 9.9e37; // probes open
        assert_ne!(
            a.dib_lcd_text().0,
            "9900000000000000000000000000000000000.0"
        );
    }

    #[test]
    fn an_old_reading_is_never_shown() {
        let mut a = super::super::MyApp {
            connection_state: super::super::ConnectionState::Connected,
            curr_meas: 3.3,
            ..Default::default()
        };
        // connected but no sample yet: dashes
        assert_eq!(a.stream_snap_now().value, "");
        // a new sample arrives: the reading shows
        a.last_sample_time = 12.0;
        assert_ne!(a.stream_snap_now().value, "");
        // no new sample for longer than the limit (window minimized, meter
        // switched off): dashes, even though the old number is still held
        a.stream_seen_at = Some(std::time::Instant::now() - Duration::from_secs(10));
        assert_eq!(a.stream_snap_now().value, "");
        // disconnected: dashes
        a.last_sample_time = 13.0;
        assert_ne!(a.stream_snap_now().value, "");
        a.connection_state = super::super::ConnectionState::Disconnected;
        assert_eq!(a.stream_snap_now().value, "");
    }

    #[test]
    fn greek_font_is_served() {
        for f in ["i7", "i8", "ig7", "ig8", "m6", "m8", "j7", "jg7"] {
            let r = respond(&format!("GET /f/{f}.woff2 HTTP/1.1"), &Snap::default());
            assert_eq!((r.status, r.ctype), ("200 OK", "font/woff2"), "{f}");
            assert!(!r.body.is_empty());
        }
        assert_eq!(
            respond("GET /f/x.woff2 HTTP/1.1", &Snap::default()).status,
            "404 Not Found"
        );
    }

    #[test]
    fn marks_split_into_value_and_unit() {
        assert_eq!(split_value("03.3012 VDC"), ("03.3012".into(), "VDC".into()));
        assert_eq!(split_value("512 mV"), ("512".into(), "mV".into()));
        assert_eq!(split_value("OL"), ("OL".into(), String::new()));
    }
}
