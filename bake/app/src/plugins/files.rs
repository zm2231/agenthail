//! Reads and builds plugins away from the window, and says what changed.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Weak};
use std::time::{Duration, SystemTime};

use feed::wake::Sender;
use rune_psychoscript::{Compiled, Sources};

use super::{ENTRY, Manifest};

const LOOK_EVERY: Duration = Duration::from_secs(1);
const MOST_FILES: usize = 200;
const MOST_BYTES: u64 = 2 << 20;

pub struct Built {
    pub manifest: Manifest,
    pub files: Sources,
    pub compiled: Compiled,
}

pub enum News {
    Built(String, Box<Built>),
    /// It couldn't be read or doesn't build, with why.
    Refused(String, String),
    Gone(String),
}

/// Every file of a plugin with its size and when it was saved, to tell a change without reading them again.
type Print = Vec<(String, u64, Option<SystemTime>)>;

/// Watches `dir` for as long as what it returns is kept.
pub fn watch(dir: PathBuf) -> (Receiver<News>, Arc<()>) {
    let (tx, rx) = agenthail_ui::wake::channel();
    let kept = Arc::new(());
    let still = Arc::downgrade(&kept);
    let watching = std::thread::Builder::new().name("plugins".into()).spawn(move || follow(&dir, &tx, &still));
    if let Err(error) = watching {
        eprintln!("agenthail: plugins aren't watched: {error}");
    }
    (rx, kept)
}

fn follow(dir: &Path, tx: &Sender<News>, still: &Weak<()>) {
    let mut seen: BTreeMap<String, Result<Print, String>> = BTreeMap::new();
    while still.strong_count() > 0 {
        let names = folders(dir);
        let gone: Vec<String> = seen.keys().filter(|name| !names.contains(name)).cloned().collect();
        let mut news: Vec<News> = Vec::new();
        for name in gone {
            seen.remove(&name);
            news.push(News::Gone(name));
        }
        for name in names {
            let folder = dir.join(&name);
            let print = files(&folder).map(|(print, _)| print);
            if seen.get(&name) == Some(&print) {
                continue;
            }
            news.push(match print.clone().and_then(|_| build(&name, &folder)) {
                Ok(built) => News::Built(name.clone(), Box::new(built)),
                Err(why) => News::Refused(name.clone(), why),
            });
            seen.insert(name, print);
        }
        if news.into_iter().any(|x| tx.send(x).is_err()) {
            return;
        }
        std::thread::sleep(LOOK_EVERY);
    }
}

fn folders(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| e.path().join("plugin.json").exists()).filter_map(|e| e.file_name().into_string().ok()).collect();
    names.sort();
    names
}

/// The plugin's own files. Links aren't followed, so nothing outside its folder is read, and what a package manager or an
/// editor keeps there is left out. The folder itself may be a link: a person made that.
fn files(folder: &Path) -> Result<(Print, Vec<(String, PathBuf)>), String> {
    let mut print = Vec::new();
    let mut found = Vec::new();
    let mut left = vec![(String::new(), folder.to_path_buf())];
    let mut bytes = 0;
    while let Some((under, at)) = left.pop() {
        for entry in std::fs::read_dir(&at).map_err(|e| e.to_string())?.flatten() {
            let (Ok(kind), Ok(name)) = (entry.file_type(), entry.file_name().into_string()) else { continue };
            if name.starts_with('.') || name == "node_modules" {
                continue;
            }
            let path = format!("{under}{name}");
            if kind.is_dir() {
                left.push((format!("{path}/"), entry.path()));
                continue;
            }
            let wanted = !name.ends_with(".d.ts") && [".ts", ".tsx", ".js", ".jsx", ".json"].iter().any(|end| name.ends_with(end));
            if !kind.is_file() || !wanted {
                continue;
            }
            let about = entry.metadata().map_err(|e| format!("{path}: {e}"))?;
            bytes += about.len();
            print.push((path.clone(), about.len(), about.modified().ok()));
            found.push((path, entry.path()));
            if found.len() > MOST_FILES || bytes > MOST_BYTES {
                return Err(format!("it has more than {MOST_FILES} files or {} MB of code", MOST_BYTES >> 20));
            }
        }
    }
    print.sort();
    Ok((print, found))
}

fn named_well(name: &str) -> bool {
    name.len() <= 40 && name.starts_with(|c: char| c.is_ascii_lowercase()) && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn build(name: &str, folder: &Path) -> Result<Built, String> {
    if !named_well(name) {
        return Err("its folder needs a name of lowercase letters, digits and dashes".into());
    }
    let mut sources = Sources::new();
    let mut manifest = None;
    for (path, at) in files(folder)?.1 {
        let text = std::fs::read_to_string(&at).map_err(|e| format!("{path}: {e}"))?;
        if path == "plugin.json" {
            manifest = Some(serde_json::from_str::<Manifest>(&text).map_err(|e| format!("plugin.json: {e}"))?);
        }
        sources.insert(path, text);
    }
    let manifest = manifest.ok_or("plugin.json is a link, and links aren't read")?;
    if let Some(page) = &manifest.replaces
        && !crate::kinds::all().iter().any(|k| k.name() == page)
    {
        return Err(format!("plugin.json: there's no page called {page:?} to replace"));
    }
    if sources.get(ENTRY).is_none() {
        return Err(format!("there's no {ENTRY}"));
    }
    let files = sources.entry(ENTRY);
    let compiled = files.compile().map_err(|e| e.message)?;
    Ok(Built { manifest, files, compiled })
}
