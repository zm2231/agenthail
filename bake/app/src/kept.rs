use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::mpsc::Sender;

use feed::derive::kept::{self, Kept};
use feed::derive::live::Overview;

use crate::App;

const SETTLE: std::time::Duration = std::time::Duration::from_secs(1);

fn path() -> Option<PathBuf> {
    Some(kept::path(Path::new(&std::env::var_os("HOME")?)))
}

pub fn load(daemon: &str) -> Option<Overview> {
    kept::load(&path()?, daemon)
}

pub fn save(s: &App) {
    let Some(client) = s.client.as_ref().filter(|_| s.ov.persist && !s.ov.live.kept()) else { return };
    if let Some(kept) = s.ov.live.keep(client.base()) {
        let _ = writer().send(kept);
    }
}

fn writer() -> &'static Sender<Kept> {
    static WRITER: OnceLock<Sender<Kept>> = OnceLock::new();
    WRITER.get_or_init(|| {
        let (tx, rx) = crate::wake::to_thread::<Kept>();
        std::thread::spawn(move || {
            while let Ok(mut latest) = rx.recv() {
                std::thread::sleep(SETTLE);
                while let Ok(next) = rx.try_recv() {
                    latest = next;
                }
                if let Some(path) = path() {
                    let _ = kept::write(&path, &latest.encode());
                }
            }
        });
        tx
    })
}
