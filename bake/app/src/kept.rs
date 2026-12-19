use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::sync::{Mutex, OnceLock};

use feed::derive::kept::{self, Kept};
use feed::derive::live::Overview;

use crate::App;

const SETTLE: std::time::Duration = std::time::Duration::from_secs(1);

static CLOSED: Mutex<bool> = Mutex::new(false);

fn path() -> Option<PathBuf> {
    Some(kept::path(Path::new(&std::env::var_os("HOME")?)))
}

pub fn load(daemon: &str) -> Option<Overview> {
    kept::load(&path()?, daemon)
}

fn latest(s: &App) -> Option<Kept> {
    let client = s.client.as_ref().filter(|_| s.ov.persist && !s.ov.live.kept())?;
    let panes: Vec<(&str, &[feed::Item], Option<u64>)> = s.panes.iter().map(|(id, p)| (id.as_str(), p.transcript.items(), p.read_through.then_some(p.transcript.seq))).collect();
    s.ov.live.keep(client.base(), &panes)
}

pub fn save(s: &App) {
    if let Some(kept) = latest(s) {
        let _ = writer().send(kept);
    }
}

pub fn save_now(s: &App) {
    let mut closed = CLOSED.lock().expect("kept lock");
    if let (Some(kept), Some(path)) = (latest(s), path()) {
        let _ = kept::write(&path, &kept.encode());
    }
    *closed = true;
}

fn writer() -> &'static Sender<Kept> {
    static WRITER: OnceLock<Sender<Kept>> = OnceLock::new();
    WRITER.get_or_init(|| {
        let (tx, rx) = agenthail_ui::wake::to_thread::<Kept>();
        std::thread::spawn(move || {
            while let Ok(mut latest) = rx.recv() {
                std::thread::sleep(SETTLE);
                while let Ok(next) = rx.try_recv() {
                    latest = next;
                }
                let closed = CLOSED.lock().expect("kept lock");
                if let Some(path) = path().filter(|_| !*closed) {
                    let _ = kept::write(&path, &latest.encode());
                }
            }
        });
        tx
    })
}
