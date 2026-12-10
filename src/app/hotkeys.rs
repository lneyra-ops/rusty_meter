//! Global hotkeys: work anywhere in Windows, even when RustyMeter is not the
//! active window. Keys can be changed in Settings.

use std::cell::RefCell;
use std::str::FromStr;
use std::sync::Mutex;

use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

use crate::multimeter::MeterMode;

/// What a hotkey does.
pub const ACTIONS: [(&str, &str); 6] = [
    ("vdc", "VDC"),
    ("ohm", "Ohm"),
    ("cont", "Cont"),
    ("diode", "Diode"),
    (
        "reset",
        crate::brand::tr("Reset graph", "Reiniciar gráfica"),
    ),
    (
        "rec",
        crate::brand::tr("Recording on / off", "Grabación sí / no"),
    ),
];

pub fn default_keys() -> Vec<(String, String)> {
    [
        ("vdc", "Ctrl+Shift+Alt+V"),
        ("ohm", "Ctrl+Shift+Alt+O"),
        ("cont", "Ctrl+Shift+Alt+C"),
        ("diode", "Ctrl+Shift+Alt+D"),
        ("reset", "Ctrl+Shift+Alt+R"),
        ("rec", "Ctrl+Shift+Alt+S"),
    ]
    .iter()
    .map(|(a, k)| (a.to_string(), k.to_string()))
    .collect()
}

/// "Ctrl+Shift+Alt+V" → a hotkey (also accepts "KeyV", "F5", "Digit1").
pub fn parse(keys: &str) -> Option<HotKey> {
    let mut parts: Vec<String> = keys
        .split('+')
        .map(|p| p.trim().to_owned())
        .filter(|p| !p.is_empty())
        .collect();
    let last = parts.pop()?;
    let main = if last.len() == 1 && last.chars().all(|c| c.is_ascii_alphabetic()) {
        format!("Key{}", last.to_ascii_uppercase())
    } else if last.len() == 1 && last.chars().all(|c| c.is_ascii_digit()) {
        format!("Digit{last}")
    } else {
        last
    };
    // A plain letter or digit as a global hotkey would swallow that key in
    // every other program: require Ctrl/Shift/Alt, except for F1–F24.
    let is_fkey = main.len() > 1
        && main.starts_with(['F', 'f'])
        && main[1..].chars().all(|c| c.is_ascii_digit());
    if parts.is_empty() && !is_fkey {
        return None;
    }
    parts.push(main);
    HotKey::from_str(&parts.join("+")).ok()
}

struct Registered {
    manager: GlobalHotKeyManager,
    keys: Vec<(u32, String, HotKey)>,
    config: Vec<(String, String)>,
    on: bool,
}

thread_local! {
    // The manager must live on the thread that runs the window's event loop.
    static REG: RefCell<Option<Registered>> = const { RefCell::new(None) };
}

static PRESSED: Mutex<Vec<u32>> = Mutex::new(Vec::new());

/// Register the hotkeys when the settings change. Returns problems per action.
/// None = nothing changed.
pub fn sync(
    ctx: &egui::Context,
    on: bool,
    config: &[(String, String)],
) -> Option<Vec<(String, String)>> {
    REG.with(|cell| {
        let mut reg = cell.borrow_mut();
        if let Some(r) = reg.as_ref() {
            if r.on == on && r.config == config {
                return None;
            }
        }
        if reg.is_none() {
            let Ok(manager) = GlobalHotKeyManager::new() else {
                return Some(vec![(
                    "all".into(),
                    crate::brand::tr(
                        "hotkeys are not available on this computer",
                        "los atajos no están disponibles en esta computadora",
                    )
                    .into(),
                )]);
            };
            let ctx = ctx.clone();
            GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
                if e.state == HotKeyState::Pressed {
                    if let Ok(mut q) = PRESSED.lock() {
                        q.push(e.id);
                    }
                    ctx.request_repaint();
                }
            }));
            *reg = Some(Registered {
                manager,
                keys: Vec::new(),
                config: Vec::new(),
                on: false,
            });
        }
        let r = reg.as_mut().unwrap();
        for (_, _, hk) in r.keys.drain(..) {
            let _ = r.manager.unregister(hk);
        }
        let mut problems = Vec::new();
        if on {
            for (action, keys) in config {
                if keys.trim().is_empty() {
                    continue;
                }
                match parse(keys) {
                    None => problems.push((
                        action.clone(),
                        crate::brand::tr(
                            "not a valid key combination",
                            "no es una combinación de teclas válida",
                        )
                        .into(),
                    )),
                    Some(hk) => match r.manager.register(hk) {
                        Ok(()) => r.keys.push((hk.id(), action.clone(), hk)),
                        Err(_) => problems.push((
                            action.clone(),
                            crate::brand::tr(
                                "already used by another program",
                                "ya la usa otro programa",
                            )
                            .into(),
                        )),
                    },
                }
            }
        }
        r.config = config.to_vec();
        r.on = on;
        Some(problems)
    })
}

/// Actions pressed since the last call.
pub fn take_pressed() -> Vec<String> {
    let ids: Vec<u32> = PRESSED
        .lock()
        .map(|mut q| std::mem::take(&mut *q))
        .unwrap_or_default();
    if ids.is_empty() {
        return Vec::new();
    }
    REG.with(|cell| {
        let reg = cell.borrow();
        let Some(r) = reg.as_ref() else {
            return Vec::new();
        };
        ids.iter()
            .filter_map(|id| r.keys.iter().find(|k| k.0 == *id).map(|k| k.1.clone()))
            .collect()
    })
}

pub fn mode_for(action: &str) -> Option<MeterMode> {
    match action {
        "vdc" => Some(MeterMode::Vdc),
        "ohm" => Some(MeterMode::Res),
        "cont" => Some(MeterMode::Cont),
        "diode" => Some(MeterMode::Diod),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn plain_keys_need_a_modifier() {
        assert!(super::parse("V").is_none());
        assert!(super::parse("5").is_none());
        assert!(super::parse("F5").is_some());
        assert!(super::parse("Ctrl+Shift+Alt+V").is_some());
    }

    use super::*;

    #[test]
    fn parses_keys() {
        for (_, k) in default_keys() {
            assert!(parse(&k).is_some(), "{k}");
        }
        assert!(parse("Ctrl+Alt+F5").is_some());
        assert!(parse("Ctrl+Shift+1").is_some());
        assert!(parse("Ctrl+").is_none());
        assert_ne!(
            parse("Ctrl+Shift+Alt+V").unwrap().id(),
            parse("Ctrl+Shift+Alt+O").unwrap().id()
        );
    }
}
