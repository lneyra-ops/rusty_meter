//! Named settings profiles. Default keeps the original `rustymeter` folder.
//! Every other profile is a sibling folder, and a lock file keeps two windows
//! from opening the same one.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::agent_proto::DEFAULT_PORT;

pub const DEFAULT_NAME: &str = "Default";
const DEFAULT_SLUG: &str = "default";

enum Startup {
    Profile { display: String },
    Picker { notice: Option<String> },
}

static STARTUP: std::sync::OnceLock<Startup> = std::sync::OnceLock::new();
static HELD_LOCK: Mutex<Option<File>> = Mutex::new(None);

pub struct NativeLaunch {
    pub app_id: String,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListedProfile {
    pub name: String,
    pub locked: bool,
}

/// Choose the settings folder and hold its lock before eframe starts.
pub fn resolve_launch() -> NativeLaunch {
    let startup = match requested_name() {
        Some(name) => match acquire_named(&name) {
            Ok(()) => Startup::Profile { display: name },
            Err(notice) => Startup::Picker {
                notice: Some(format!(
                    "{notice} This window starts from Default and stays disconnected."
                )),
            },
        },
        None => match acquire_slug(DEFAULT_SLUG) {
            Ok(()) => Startup::Profile {
                display: DEFAULT_NAME.to_owned(),
            },
            Err(_) => Startup::Picker {
                notice: Some(
                    "Default is open in another window. This window starts from those settings and stays disconnected. Choose another profile, or save this window as a new one."
                        .to_owned(),
                ),
            },
        },
    };
    let launch = match &startup {
        Startup::Profile { display } => NativeLaunch {
            app_id: app_id_for_slug(&slug_for(display).unwrap_or_else(|_| DEFAULT_SLUG.to_owned())),
            title: window_title(display),
        },
        Startup::Picker { .. } => NativeLaunch {
            app_id: format!("{}-unsaved-{}", crate::brand::DATA_ID, std::process::id()),
            title: window_title(""),
        },
    };
    let _ = STARTUP.set(startup);
    launch
}

pub fn startup_profile() -> Option<StartupView> {
    STARTUP.get().map(|startup| match startup {
        Startup::Profile { display } => StartupView::Profile {
            display: display.clone(),
        },
        Startup::Picker { notice } => StartupView::Picker {
            notice: notice.clone(),
        },
    })
}

pub enum StartupView {
    Profile { display: String },
    Picker { notice: Option<String> },
}

pub fn list_profiles() -> Vec<ListedProfile> {
    let Some(root) = data_root() else {
        return Vec::new();
    };
    list_profiles_in(&root)
}

pub fn write_new_profile(name: &str, app_ron: &str) -> Result<(), String> {
    let root = data_root().ok_or("could not find the settings folder")?;
    write_new_profile_in(&root, name, app_ron)
}

pub fn delete_profile(name: &str) -> Result<(), String> {
    let root = data_root().ok_or("could not find the settings folder")?;
    delete_profile_in(&root, name)
}

pub fn used_agent_ports() -> Vec<u16> {
    let Some(root) = data_root() else {
        return Vec::new();
    };
    used_agent_ports_in(&root)
}

/// Persisted app state from the Default profile, if that file can be read.
pub fn default_profile_app_ron() -> Option<String> {
    let root = data_root()?;
    let text = fs::read_to_string(slug_dir(root.as_path(), DEFAULT_SLUG).join("app.ron")).ok()?;
    app_value_from_storage(&text)
}

pub fn next_agent_port(used: &[u16]) -> u16 {
    let mut port = DEFAULT_PORT;
    while used.contains(&port) && port < u16::MAX {
        port += 1;
    }
    port
}

pub fn can_relaunch() -> bool {
    std::env::current_exe().is_ok()
}

pub fn relaunch(profile: &str) -> std::io::Result<()> {
    let exe = std::env::current_exe()?;
    let mut cmd = std::process::Command::new(exe);
    cmd.env_remove("RUSTY_METER_PROFILE");
    cmd.env(RELAUNCH_ENV, "1");
    if !profile.trim().eq_ignore_ascii_case(DEFAULT_NAME) {
        cmd.arg("--profile").arg(profile.trim());
    }
    cmd.spawn()?;
    Ok(())
}

/// Whether this process may run, or another RailMeter is already open.
#[derive(Debug, PartialEq, Eq)]
pub enum Instance {
    First,
    /// Another RailMeter holds the lock; its process id when known.
    Running(Option<u32>),
}

static INSTANCE_LOCK: Mutex<Option<File>> = Mutex::new(None);
/// Set on a profile switch: the new process waits for the old one to close.
const RELAUNCH_ENV: &str = "RAILMETER_RELAUNCH";

/// Only one RailMeter runs at a time: hold `instance.lock` for the life of
/// the process. A profile switch starts the new process while the old one is
/// still closing, so that one waits a few seconds for the lock.
pub fn claim_instance() -> Instance {
    let Some(root) = data_root() else {
        return Instance::First;
    };
    let wait = if std::env::var_os(RELAUNCH_ENV).is_some() {
        std::time::Duration::from_secs(30)
    } else {
        std::time::Duration::ZERO
    };
    claim_instance_in(&root, wait)
}

fn claim_instance_in(root: &Path, wait: std::time::Duration) -> Instance {
    if fs::create_dir_all(root).is_err() {
        return Instance::First;
    }
    let Ok(file) = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join(LOCK_FILE))
    else {
        return Instance::First; // never refuse to start over a file problem
    };
    let until = std::time::Instant::now() + wait;
    loop {
        match file.try_lock() {
            Ok(()) => break,
            Err(std::fs::TryLockError::WouldBlock) if std::time::Instant::now() < until => {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            Err(std::fs::TryLockError::WouldBlock) => {
                let pid = fs::read_to_string(root.join(PID_FILE))
                    .ok()
                    .and_then(|t| t.trim().parse().ok());
                return Instance::Running(pid);
            }
            Err(std::fs::TryLockError::Error(_)) => return Instance::First,
        }
    }
    let _ = fs::write(root.join(PID_FILE), std::process::id().to_string());
    *INSTANCE_LOCK.lock().unwrap_or_else(|e| e.into_inner()) = Some(file);
    Instance::First
}

fn requested_name() -> Option<String> {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--profile" {
            return args.next().map(|name| name.trim().to_owned());
        }
        if let Some(name) = arg.strip_prefix("--profile=") {
            return Some(name.trim().to_owned());
        }
    }
    std::env::var("RUSTY_METER_PROFILE")
        .ok()
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
}

fn acquire_named(name: &str) -> Result<(), String> {
    if name.eq_ignore_ascii_case(DEFAULT_NAME) {
        return acquire_slug(DEFAULT_SLUG)
            .map_err(|_| format!("{DEFAULT_NAME} is open in another window."));
    }
    let slug = slug_for(name)?;
    acquire_slug(&slug).map_err(|_| format!("{name} is open in another window."))
}

fn acquire_slug(slug: &str) -> Result<(), String> {
    let root = data_root().ok_or("could not find the settings folder")?;
    let dir = slug_dir(&root, slug);
    fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("profile.lock"))
        .map_err(|err| err.to_string())?;
    file.try_lock()
        .map_err(|_| "profile is locked".to_owned())?;
    *HELD_LOCK.lock().unwrap() = Some(file);
    Ok(())
}

/// "Already open" files. RSR Medidor uses its own names so it can run next
/// to RailMeter on the same PC.
const LOCK_FILE: &str = if crate::brand::SPANISH {
    "rsrmedidor-instance.lock"
} else {
    "instance.lock"
};
const PID_FILE: &str = if crate::brand::SPANISH {
    "rsrmedidor-instance.pid"
} else {
    "instance.pid"
};

/// Folder that holds one folder per profile. eframe stores a profile in
/// `<root>/<app id>` on Linux/macOS but `<root>/<app id>/data` on Windows.
fn data_root() -> Option<PathBuf> {
    let dir = eframe::storage_dir(crate::brand::DATA_ID)?;
    let dir = if DATA_SUB.is_empty() {
        dir
    } else {
        dir.parent()?.to_path_buf()
    };
    dir.parent().map(Path::to_path_buf)
}

/// The agent key file: in the app's own settings folder (only this Windows
/// user can read it). Rewritten with a new key each time the agent starts.
pub fn agent_token_path() -> Option<PathBuf> {
    let dir = eframe::storage_dir(crate::brand::DATA_ID)?;
    let dir = if DATA_SUB.is_empty() {
        dir
    } else {
        dir.parent()?.to_path_buf()
    };
    Some(dir.join("agent.token"))
}

/// A new random agent key (128 bits from the OS-seeded hasher keys).
pub fn new_agent_token() -> String {
    use std::hash::{BuildHasher, Hasher};
    let part = || {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0),
        );
        h.finish()
    };
    format!("{:016x}{:016x}", part(), part())
}

/// The agent key for a client: RUSTY_METER_AGENT_TOKEN, else the key file.
pub fn read_agent_token() -> Option<String> {
    if let Ok(t) = std::env::var("RUSTY_METER_AGENT_TOKEN") {
        let t = t.trim().to_owned();
        if !t.is_empty() {
            return Some(t);
        }
    }
    let t = fs::read_to_string(agent_token_path()?).ok()?;
    let t = t.trim().to_owned();
    (!t.is_empty()).then_some(t)
}

/// eframe's extra folder level inside a profile folder (Windows only).
const DATA_SUB: &str = if cfg!(windows) { "data" } else { "" };

/// Where eframe keeps `app.ron` for this profile (and our name/lock files).
fn slug_dir(root: &Path, slug: &str) -> PathBuf {
    let dir = root.join(directory_name(slug));
    if DATA_SUB.is_empty() {
        dir
    } else {
        dir.join(DATA_SUB)
    }
}

fn app_id_for_slug(slug: &str) -> String {
    if slug == DEFAULT_SLUG {
        crate::brand::DATA_ID.to_owned()
    } else {
        format!("{}-{slug}", crate::brand::DATA_ID)
    }
}

fn directory_name(slug: &str) -> String {
    app_id_for_slug(slug).to_ascii_lowercase()
}

fn slug_for(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Enter a profile name.".into());
    }
    if name.eq_ignore_ascii_case(DEFAULT_NAME) {
        return Ok(DEFAULT_SLUG.to_owned());
    }
    let mut slug = String::new();
    let mut pending_hyphen = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            if pending_hyphen && !slug.is_empty() {
                slug.push('-');
            }
            pending_hyphen = false;
            slug.push(ch.to_ascii_lowercase());
        } else {
            pending_hyphen = true;
        }
    }
    if slug.is_empty() {
        return Err("Use a name with letters or digits.".into());
    }
    if slug.starts_with("unsaved-") {
        return Err("That name is reserved.".into());
    }
    Ok(slug)
}

fn list_profiles_in(root: &Path) -> Vec<ListedProfile> {
    let mut profiles = Vec::new();
    let Ok(entries) = fs::read_dir(root) else {
        return profiles;
    };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_dir() {
            continue;
        }
        let folder = entry.file_name().to_string_lossy().to_ascii_lowercase();
        // Leftover settings of a closed profile-picker window: remove it.
        if let Some(pid) = folder.strip_prefix(&format!("{}-unsaved-", data_dir_base())) {
            // another picker window that is still open saves into its folder
            // every 30 s: only remove folders nobody touched for 10 minutes
            let dir = entry.path();
            let stale = [
                dir.clone(),
                dir.join("app.ron"),
                dir.join("data").join("app.ron"),
            ]
            .iter()
            .filter_map(|p| fs::metadata(p).and_then(|m| m.modified()).ok())
            .filter_map(|t| t.elapsed().ok())
            .min()
            .is_some_and(|age| age > std::time::Duration::from_secs(600));
            if pid != std::process::id().to_string() && stale {
                let _ = fs::remove_dir_all(entry.path());
            }
            continue;
        }
        let Some(slug) = slug_from_directory(&folder) else {
            continue;
        };
        let dir = if DATA_SUB.is_empty() {
            entry.path()
        } else {
            entry.path().join(DATA_SUB)
        };
        let name = fs::read_to_string(dir.join("name.txt"))
            .or_else(|_| fs::read_to_string(entry.path().join("name.txt")))
            .ok()
            .map(|text| text.trim().to_owned())
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| {
                if slug == DEFAULT_SLUG {
                    DEFAULT_NAME.to_owned()
                } else {
                    slug.clone()
                }
            });
        profiles.push(ListedProfile {
            locked: directory_is_locked(&dir),
            name,
        });
    }
    profiles.sort_by(|a, b| {
        let a_default = a.name.eq_ignore_ascii_case(DEFAULT_NAME);
        let b_default = b.name.eq_ignore_ascii_case(DEFAULT_NAME);
        b_default.cmp(&a_default).then_with(|| {
            a.name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
        })
    });
    profiles
}

/// Folder name of the default profile: "rustymeter" (RailMeter) or "rsrmedidor".
fn data_dir_base() -> String {
    crate::brand::DATA_ID.to_ascii_lowercase()
}

fn slug_from_directory(dir_name: &str) -> Option<String> {
    let base = data_dir_base();
    if dir_name == base {
        return Some(DEFAULT_SLUG.to_owned());
    }
    let slug = dir_name.strip_prefix(&format!("{base}-"))?;
    if slug.is_empty() || slug.starts_with("unsaved-") {
        return None;
    }
    Some(slug.to_owned())
}

fn directory_is_locked(dir: &Path) -> bool {
    let Ok(file) = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("profile.lock"))
    else {
        return false;
    };
    match file.try_lock() {
        Ok(()) => {
            let _ = file.unlock();
            false
        }
        Err(std::fs::TryLockError::WouldBlock) => true,
        Err(std::fs::TryLockError::Error(err)) => {
            log::debug!("profile lock probe failed: {err}");
            false
        }
    }
}

fn write_new_profile_in(root: &Path, name: &str, app_ron: &str) -> Result<(), String> {
    let slug = slug_for(name)?;
    if slug == DEFAULT_SLUG {
        return Err("Default already exists.".into());
    }
    let dir = slug_dir(root, &slug);
    if dir.join("app.ron").exists() || dir.join("name.txt").exists() {
        return Err("A profile with that name already exists.".into());
    }
    fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    let mut kv = std::collections::HashMap::new();
    kv.insert("app".to_owned(), app_ron.to_owned());
    let mut file = File::create(dir.join("app.ron")).map_err(|err| err.to_string())?;
    ron::Options::default()
        .to_io_writer_pretty(&mut file, &kv, ron::ser::PrettyConfig::default())
        .map_err(|err| err.to_string())?;
    file.flush().map_err(|err| err.to_string())?;
    fs::write(dir.join("name.txt"), format!("{}\n", name.trim())).map_err(|err| err.to_string())?;
    Ok(())
}

fn delete_profile_in(root: &Path, name: &str) -> Result<(), String> {
    let slug = slug_for(name)?;
    if slug == DEFAULT_SLUG {
        return Err("Default stays. Other windows copy it when they open.".into());
    }
    let dir = slug_dir(root, &slug);
    if !dir.is_dir() {
        return Err("That profile is already gone.".into());
    }
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("profile.lock"))
        .map_err(|err| err.to_string())?;
    if lock.try_lock().is_err() {
        return Err(format!("{name} is open in another window."));
    }
    drop(lock);
    // Remove the whole profile folder (on Windows the data folder's parent).
    fs::remove_dir_all(root.join(directory_name(&slug))).map_err(|err| err.to_string())?;
    Ok(())
}

fn used_agent_ports_in(root: &Path) -> Vec<u16> {
    list_profiles_in(root)
        .into_iter()
        .filter_map(|profile| {
            let slug = slug_for(&profile.name).ok()?;
            let text = fs::read_to_string(slug_dir(root, &slug).join("app.ron")).ok()?;
            agent_port_in_text(&text)
        })
        .collect()
}

fn app_value_from_storage(text: &str) -> Option<String> {
    let kv: std::collections::HashMap<String, String> = ron::from_str(text).ok()?;
    kv.get("app").cloned()
}

fn agent_port_in_text(text: &str) -> Option<u16> {
    let rest = text.split("agent_port:").nth(1)?;
    let digits: String = rest
        .trim_start()
        .chars()
        .take_while(|ch| ch.is_ascii_digit())
        .collect();
    digits.parse().ok()
}

/// Program name shown to people (window title, footer, Settings).
/// The data folders keep the old "RustyMeter" name so nothing is lost.
pub const APP_NAME: &str = crate::brand::APP_NAME;
pub const APP_BYLINE: &str = crate::brand::APP_BYLINE;

/// Window title: "RailMeter · by … — Profile" (no profile part for the default one).
pub fn window_title(display: &str) -> String {
    let base = format!("{APP_NAME} · {APP_BYLINE}");
    if display.is_empty() || display.eq_ignore_ascii_case("default") {
        base
    } else {
        format!("{base} — {display}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_instance_holds_the_lock() {
        let root = std::env::temp_dir().join(format!("rm-inst-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        assert_eq!(
            claim_instance_in(&root, std::time::Duration::ZERO),
            Instance::First
        );
        // a second claim (another open handle) is refused and reads the pid
        let second = OpenOptions::new()
            .read(true)
            .write(true)
            .open(root.join(LOCK_FILE))
            .unwrap();
        assert!(second.try_lock().is_err());
        drop(second);
        let pid = fs::read_to_string(root.join(PID_FILE)).unwrap();
        assert_eq!(pid, std::process::id().to_string());
        *INSTANCE_LOCK.lock().unwrap() = None; // release
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn slugs_ignore_case_and_spaces() {
        assert_eq!(slug_for("Default").unwrap(), "default");
        assert_eq!(slug_for("Bench PSU").unwrap(), "bench-psu");
        assert_eq!(slug_for("bench psu").unwrap(), "bench-psu");
        assert!(slug_for("   ").is_err());
        assert!(slug_for("---").is_err());
    }

    #[test]
    fn directories_match_eframe_folder_names() {
        let base = crate::brand::DATA_ID.to_ascii_lowercase();
        assert_eq!(directory_name("default"), base);
        assert_eq!(directory_name("bench-psu"), format!("{base}-bench-psu"));
        #[cfg(not(feature = "edgar"))]
        assert_eq!(
            base, "rustymeter",
            "RailMeter's folder must never be renamed"
        );
    }

    #[test]
    fn reads_the_app_value_out_of_a_storage_file() {
        let text = "{\n    \"app\": \"serial_port:\\\"/dev/ttyUSB1\\\"\",\n}\n";
        assert_eq!(
            app_value_from_storage(text).as_deref(),
            Some("serial_port:\"/dev/ttyUSB1\"")
        );
    }

    #[test]
    fn next_port_skips_ports_already_stored() {
        assert_eq!(next_agent_port(&[]), DEFAULT_PORT);
        assert_eq!(next_agent_port(&[DEFAULT_PORT]), DEFAULT_PORT + 1);
        assert_eq!(
            next_agent_port(&[DEFAULT_PORT, DEFAULT_PORT + 1]),
            DEFAULT_PORT + 2
        );
    }

    #[test]
    fn save_as_roundtrip_lists_the_new_name_and_port() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir_all(root.path().join("rustymeter")).unwrap();
        write_new_profile_in(root.path(), "Bench PSU", "agent_port:9741").unwrap();
        let listed = list_profiles_in(root.path());
        assert!(listed.iter().any(|profile| profile.name == "Bench PSU"));
        assert_eq!(used_agent_ports_in(root.path()), vec![9741]);
        let err = write_new_profile_in(root.path(), "bench psu", "agent_port:1").unwrap_err();
        assert!(err.contains("already exists"));
        delete_profile_in(root.path(), "Bench PSU").unwrap();
        assert!(
            !list_profiles_in(root.path())
                .iter()
                .any(|profile| profile.name == "Bench PSU")
        );
        let err = delete_profile_in(root.path(), "Default").unwrap_err();
        assert!(err.contains("Default stays"));
    }

    #[test]
    fn lock_is_visible_to_another_open_and_released_on_drop() {
        let root = tempfile::tempdir().unwrap();
        // Same folder the app uses (on Windows eframe adds a "data" level).
        let dir = slug_dir(root.path(), "bench-psu");
        fs::create_dir_all(&dir).unwrap();
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join("profile.lock"))
            .unwrap();
        file.try_lock().unwrap();
        assert!(directory_is_locked(&dir));
        let err = delete_profile_in(root.path(), "Bench PSU").unwrap_err();
        assert!(err.contains("open in another window"));
        drop(file);
        assert!(!directory_is_locked(&dir));
    }
}
