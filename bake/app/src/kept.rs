use std::collections::HashSet;
use std::hash::{DefaultHasher, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use feed::derive::kept::{self, Kept};
use feed::derive::live::Overview;

use crate::App;

const SETTLE: Duration = Duration::from_secs(1);
const APART: Duration = Duration::from_secs(30);

static CLOSED: Mutex<bool> = Mutex::new(false);
static COMPUTER: AtomicU64 = AtomicU64::new(0);

enum Save<T> {
    Soon(T),
    Now(T),
}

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
        let _ = writer().send(Save::Soon((COMPUTER.load(Ordering::Acquire), kept)));
    }
}

pub fn leaving(s: &App) {
    if let Some(kept) = latest(s) {
        let _ = writer().send(Save::Now((COMPUTER.load(Ordering::Acquire), kept)));
    }
}

pub fn switched() {
    COMPUTER.fetch_add(1, Ordering::AcqRel);
    drop(CLOSED.lock().expect("kept lock"));
}

pub fn save_now(s: &App) {
    let mut closed = CLOSED.lock().expect("kept lock");
    if let (Some(kept), Some(path)) = (latest(s), path()) {
        let _ = kept::write(&path, &kept.encode());
    }
    *closed = true;
}

fn writer() -> &'static Sender<Save<(u64, Kept)>> {
    static WRITER: OnceLock<Sender<Save<(u64, Kept)>>> = OnceLock::new();
    WRITER.get_or_init(|| {
        let (tx, rx) = agenthail_ui::wake::to_thread();
        std::thread::spawn(move || {
            let mut last = None;
            write_apart(&rx, SETTLE, APART, Kept::unread, |(computer, kept): (u64, Kept)| {
                let bytes = kept.encode();
                let mut hasher = DefaultHasher::new();
                hasher.write(&bytes);
                let now = Some((computer, hasher.finish()));
                let closed = CLOSED.lock().expect("kept lock");
                if *closed || now == last || computer != COMPUTER.load(Ordering::Acquire) {
                    return true;
                }
                let done = path().is_some_and(|path| kept::write(&path, &bytes).is_ok());
                if done {
                    last = now;
                }
                done
            })
        });
        tx
    })
}

fn write_apart<T>(rx: &Receiver<Save<(u64, T)>>, settle: Duration, apart: Duration, unread: impl Fn(&T) -> HashSet<String>, mut write: impl FnMut((u64, T)) -> bool) {
    let mut written: Option<(u64, Instant, Option<HashSet<String>>)> = None;
    while let Ok(first) = rx.recv() {
        let mut due = Instant::now();
        let mut next = Ok(first);
        let mut latest: Option<(u64, T)> = None;
        loop {
            match next {
                Ok(Save::Soon(news)) => {
                    let soon = Instant::now() + settle;
                    let last = written.as_ref().filter(|(computer, ..)| *computer == news.0);
                    if latest.as_ref().is_none_or(|(computer, _)| *computer != news.0) {
                        due = last.map_or(soon, |(_, at, _)| soon.max(*at + apart));
                    }
                    if due > soon && last.is_some_and(|(.., before)| before.as_ref().is_none_or(|before| !before.is_subset(&unread(&news.1)))) {
                        due = soon;
                    }
                    latest = Some(news);
                }
                Ok(Save::Now(news)) => {
                    latest = Some(news);
                    break;
                }
                Err(_) => break,
            }
            next = rx.recv_timeout(due.saturating_duration_since(Instant::now()));
        }
        if let Some(latest) = latest {
            let (computer, left) = (latest.0, unread(&latest.1));
            let done = write(latest);
            let on_disk = if done { Some(left) } else { written.take().filter(|(before, ..)| *before == computer).and_then(|(.., still)| still) };
            written = Some((computer, Instant::now(), on_disk));
        }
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
        let long = Duration::from_secs(10);
        let writer = std::thread::spawn(move || write_apart(&rx, ms(20), Duration::from_secs(600), |_| HashSet::new(), |(_, n): (u64, u32)| wrote.send(n).is_ok()));
        tx.send(Save::Soon((1, 1))).unwrap();
        assert_eq!(writes.recv_timeout(long), Ok(1), "the first news is kept soon");
        for n in 2..=20 {
            tx.send(Save::Soon((1, n))).unwrap();
            std::thread::sleep(ms(5));
        }
        assert!(writes.recv_timeout(ms(100)).is_err(), "news arriving all the time isn't written each time");
        tx.send(Save::Now((1, 21))).unwrap();
        assert_eq!(writes.recv_timeout(long), Ok(21), "leaving writes what is there now, at once");
        tx.send(Save::Now((1, 22))).unwrap();
        assert_eq!(writes.recv_timeout(long), Ok(22), "with nothing waiting too");
        tx.send(Save::Soon((1, 23))).unwrap();
        tx.send(Save::Soon((2, 24))).unwrap();
        assert_eq!(writes.recv_timeout(long), Ok(24), "another computer's first news waits for nothing of the last one's");
        tx.send(Save::Soon((2, 25))).unwrap();
        drop(tx);
        assert_eq!(writes.recv_timeout(long), Ok(25));
        writer.join().unwrap();
    }

    #[test]
    fn a_chat_that_was_read_is_written_soon_and_new_unread_ones_wait_their_turn() {
        let (tx, rx) = std::sync::mpsc::channel();
        let (wrote, writes) = std::sync::mpsc::channel();
        let ms = Duration::from_millis;
        let long = Duration::from_secs(10);
        type Ids = &'static [&'static str];
        let unread = |(ids, _): &(Ids, bool)| ids.iter().map(|id| id.to_string()).collect();
        let writer = std::thread::spawn(move || write_apart(&rx, ms(20), Duration::from_secs(600), unread, |(_, (ids, works))| wrote.send(ids).is_ok() && works));
        let say = |ids: Ids, works: bool| tx.send(Save::Soon((1, (ids, works)))).unwrap();
        for works in [false, true] {
            say(&["a", "b"], works);
            assert_eq!(writes.recv_timeout(long).unwrap(), ["a", "b"], "a first write that failed is tried again soon");
        }
        say(&["a", "b", "c"], true);
        assert!(writes.recv_timeout(ms(100)).is_err(), "another unread chat is ordinary news");
        say(&["b", "c"], false);
        assert_eq!(writes.recv_timeout(long).unwrap(), ["b", "c"], "a read one is not left looking unread");
        say(&["b", "c"], true);
        assert_eq!(writes.recv_timeout(long).unwrap(), ["b", "c"], "a write that failed is tried again soon");
        say(&["b", "c"], true);
        assert!(writes.recv_timeout(ms(100)).is_err(), "and the wait is back to normal");
        drop(tx);
        writer.join().unwrap();
    }
}
