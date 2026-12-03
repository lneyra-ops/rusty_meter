//! "Meter log": for one minute, every command sent to the meter, every
//! answer it gives and what the big display showed, with times, in a text
//! file. Used to compare RailMeter with the meter's own screen.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const LENGTH: Duration = Duration::from_secs(60);

struct Log {
    start: Instant,
    out: BufWriter<File>,
    path: PathBuf,
}

static LOG: Mutex<Option<Log>> = Mutex::new(None);
/// The file of a log that just finished (shown to the user once).
static DONE: Mutex<Option<PathBuf>> = Mutex::new(None);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// Start a log in `folder` (an old one still running is ended first).
pub fn start(folder: &Path, header: &str) -> std::io::Result<PathBuf> {
    stop();
    std::fs::create_dir_all(folder)?;
    let name = format!(
        "meter-log-{}.txt",
        chrono::Local::now().format("%Y-%m-%d_%H%M%S")
    );
    let path = folder.join(name);
    let mut out = BufWriter::new(File::create(&path)?);
    writeln!(out, "{header}")?;
    writeln!(out, "time_s  what  text")?;
    *lock(&LOG) = Some(Log {
        start: Instant::now(),
        out,
        path: path.clone(),
    });
    Ok(path)
}

/// Seconds left, or None when no log is running.
pub fn remaining() -> Option<u64> {
    let mut g = lock(&LOG);
    let left = g
        .as_ref()
        .map(|l| LENGTH.saturating_sub(l.start.elapsed()))?;
    if left.is_zero() {
        if let Some(mut l) = g.take() {
            let _ = l.out.flush();
            *lock(&DONE) = Some(l.path);
        }
        return None;
    }
    Some(left.as_secs() + 1)
}

/// A log that finished since the last call.
pub fn take_done() -> Option<PathBuf> {
    lock(&DONE).take()
}

pub fn stop() {
    if let Some(mut l) = lock(&LOG).take() {
        let _ = l.out.flush();
        *lock(&DONE) = Some(l.path);
    }
}

pub fn active() -> bool {
    lock(&LOG).is_some()
}

/// One line: `what` is "sent", "got" or "shown".
pub fn note(what: &str, text: &str) {
    let mut g = lock(&LOG);
    let Some(l) = g.as_mut() else { return };
    let t = l.start.elapsed();
    if t > LENGTH {
        return; // closed by remaining() on the next frame
    }
    let text = text.trim_end_matches(['\r', '\n']);
    let _ = writeln!(l.out, "{:8.3}  {what:5}  {text}", t.as_secs_f64());
}

#[cfg(test)]
mod tests {
    #[test]
    fn writes_lines_and_finishes() {
        let dir = tempfile::tempdir().unwrap();
        let p = super::start(dir.path(), "RailMeter test").unwrap();
        assert!(super::active());
        super::note("sent", "MEAS?\n");
        super::note("got", "1.146734E+00");
        super::note("shown", "1.14673 VDC");
        assert!(super::remaining().is_some_and(|s| s <= 60));
        super::stop();
        assert!(!super::active());
        assert_eq!(super::take_done().as_deref(), Some(p.as_path()));
        let t = std::fs::read_to_string(&p).unwrap();
        assert!(t.starts_with("RailMeter test\n"));
        assert!(t.contains("sent   MEAS?") && t.contains("got    1.146734E+00"));
        assert!(t.contains("shown  1.14673 VDC"));
        super::note("got", "after stop"); // ignored, no panic
    }
}
