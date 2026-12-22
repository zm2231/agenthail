use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use feed::derive::kept::{self, Kept};
use feed::derive::live::Overview;

use crate::App;

const SETTLE: Duration = Duration::from_secs(1);
const APART: Duration = Duration::from_secs(30);

static CLOSED: Mutex<bool> = Mutex::new(false);

fn path() -> Option<PathBuf> {
    Some(kept::path(Path::new(&std::env::var_os("HOME")?)))
}

pub fn load(daemon: &str) -> Option<Overview> {
    kept::load(&path()?, daemon)
}

fn latest(s: &App) -> Option<Kept> {
    let client = s.hosts.client().filter(|_| s.ov.persist && !s.ov.live.kept())?;
    let panes: Vec<(&str, &[feed::Item], Option<u64>)> = s.panes.iter().map(|(id, p)| (id.as_str(), p.transcript.items(), p.read_through.then_some(p.transcript.seq))).collect();
    s.ov.live.keep(client.base(), &panes)
}

pub fn save(s: &App) {
    if let Some(kept) = latest(s) {
        let _ = writer().send(Some(kept));
    }
}

pub fn save_now(s: &App) {
    let mut closed = CLOSED.lock().expect("kept lock");
    if let (Some(kept), Some(path)) = (latest(s), path()) {
        let _ = kept::write(&path, &kept.encode());
    }
    *closed = true;
}

pub fn leaving(s: &App) {
    if s.ov.persist {
        let _ = writer().send(None);
    }
}

fn writer() -> &'static Sender<Option<Kept>> {
    static WRITER: OnceLock<Sender<Option<Kept>>> = OnceLock::new();
    WRITER.get_or_init(|| {
        let (tx, rx) = agenthail_ui::wake::to_thread::<Option<Kept>>();
        std::thread::spawn(move || {
            write_apart(&rx, SETTLE, APART, |kept| {
                let closed = CLOSED.lock().expect("kept lock");
                if let Some(path) = path().filter(|_| !*closed) {
                    let _ = kept::write(&path, &kept.encode());
                }
            })
        });
        tx
    })
}

fn write_apart<T>(rx: &Receiver<Option<T>>, settle: Duration, apart: Duration, mut write: impl FnMut(T)) {
    let mut written: Option<Instant> = None;
    while let Ok(first) = rx.recv() {
        let Some(mut latest) = first else { continue };
        let soon = Instant::now() + settle;
        let due = written.map_or(soon, |at| soon.max(at + apart));
        loop {
            match rx.recv_timeout(due.saturating_duration_since(Instant::now())) {
                Ok(Some(next)) => latest = next,
                Ok(None) | Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return write(latest),
            }
        }
        write(latest);
        written = Some(Instant::now());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steady_news_is_written_now_and_then_and_the_latest_at_once_on_leaving() {
        let (tx, rx) = std::sync::mpsc::channel();
        let (wrote, writes) = std::sync::mpsc::channel();
        let ms = Duration::from_millis;
        let writer = std::thread::spawn(move || write_apart(&rx, ms(20), Duration::from_secs(600), |n: u32| wrote.send(n).unwrap()));
        tx.send(Some(1)).unwrap();
        assert_eq!(writes.recv_timeout(Duration::from_secs(10)), Ok(1), "the first news is kept soon");
        for n in 2..=20 {
            tx.send(Some(n)).unwrap();
            std::thread::sleep(ms(5));
        }
        assert!(writes.recv_timeout(ms(100)).is_err(), "news arriving all the time isn't written each time");
        tx.send(None).unwrap();
        assert_eq!(writes.recv_timeout(Duration::from_secs(10)), Ok(20), "leaving writes the latest at once");
        tx.send(None).unwrap();
        assert!(writes.recv_timeout(ms(100)).is_err(), "nothing new, nothing written");
        drop(tx);
        writer.join().unwrap();
    }
}
