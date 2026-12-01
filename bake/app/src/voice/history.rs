use std::cell::RefCell;
use std::path::PathBuf;

use feed::voice::{History, Said, State};

pub const SAVE_EVERY_SECS: f64 = 2.0;

thread_local! {
    static HISTORY: RefCell<Option<History>> = const { RefCell::new(None) };
}

fn file() -> Option<PathBuf> {
    if rune::is_headless() || cfg!(test) {
        return None;
    }
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join("Library/Application Support/Agenthail/voice-transcript.json"))
}

fn saved(path: &std::path::Path) -> History {
    match std::fs::read_to_string(path) {
        Ok(saved) => History::parse(&saved).unwrap_or_else(|error| {
            eprintln!("voice: the call transcript couldn't be read ({error}); starting a new one");
            History::default()
        }),
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            eprintln!("voice: the call transcript couldn't be read: {error}");
            History::default()
        }
        Err(_) => History::default(),
    }
}

fn load() -> History {
    file().map(|path| saved(&path)).unwrap_or_default()
}



fn with<R>(f: impl FnOnce(&mut History) -> R) -> R {
    HISTORY.with_borrow_mut(|h| f(h.get_or_insert_with(load)))
}

pub fn remember(state: Option<&State>) -> bool {
    let Some(state) = state else { return false };
    let now_ms = i64::try_from(time::OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000).unwrap_or(i64::MAX);
    with(|h| h.observe(state, now_ms))
}

pub fn calls(current: Option<&str>) -> Vec<Said> {
    with(|h| {
        let earlier = h.has_lines();
        h.calls.iter().filter(|c| !c.lines.is_empty() || (earlier && current == Some(c.attempt.as_str()))).cloned().collect()
    })
}

pub fn reset() {
    HISTORY.with_borrow_mut(|h| *h = Some(History::default()));
}

pub fn unsaved() -> bool {
    with(|h| h.changed)
}

pub fn save() -> bool {
    with(|h| {
        if !h.changed {
            return true;
        }
        let Some(path) = file() else {
            h.changed = false;
            return true;
        };
        let written = (|| -> Result<(), String> {
            let dir = path.parent().ok_or("it has no folder")?;
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            let part = path.with_extension(format!("{}.part", std::process::id()));
            private(&part, h.save().as_bytes()).and_then(|()| std::fs::rename(&part, &path)).map_err(|e| e.to_string())
        })();
        match written {
            Ok(()) => {
                h.changed = false;
                true
            }
            Err(error) => {
                eprintln!("voice: the call transcript couldn't be saved: {error}");
                false
            }
        }
    })
}

fn private(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    #[cfg(unix)]
    use std::os::unix::fs::OpenOptionsExt;
    let mut options = std::fs::File::options();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut file = options.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    file.write_all(bytes)
}
