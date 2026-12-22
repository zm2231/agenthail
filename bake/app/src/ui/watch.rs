use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::time::Instant;

use feed::catalog::Client;
use feed::watch::{CatalogEvent, Ledgers, Opened, Stream, Wants, backoff, wants};

use crate::Bg;

const ENDED: u64 = u64::MAX;

pub struct EndsStreams(pub Arc<AtomicU64>);

impl Drop for EndsStreams {
    fn drop(&mut self) {
        self.0.store(ENDED, Ordering::Release);
    }
}

pub enum Feed {
    Poke,
    Changed,
    Confirm,
    Catalog(u64, CatalogEvent),
    Gap(u64),
}

pub fn events(client: Client, mut after: u64, tx: feed::wake::Sender<Bg>, generation: Arc<AtomicU64>, mine: u64) {
    let current = move || generation.load(Ordering::Acquire) == mine;
    std::thread::spawn(move || {
        let (mut failures, mut lost) = (0u32, false);
        while current() {
            let gone = Cell::new(false);
            let result = client.follow(
                after,
                || {
                    if lost && current() {
                        gone.set(tx.send(Bg::Reopened).is_err());
                    }
                },
                &current,
                |e| {
                    if e.id > 0 {
                        after = after.max(e.id);
                    }
                    let w = wants(&e);
                    if w != Wants::default() && tx.send(Bg::Changed(w)).is_err() {
                        gone.set(true);
                    }
                    !gone.get()
                },
            );
            if gone.get() {
                return;
            }
            failures = if result.is_ok() { 0 } else { failures + 1 };
            lost = true;
            std::thread::sleep(backoff(failures));
        }
    });
}

pub fn ledgers(client: Client, tx: feed::wake::Sender<Bg>, stream: Stream, generation: Arc<AtomicU64>) {
    let wanted = move || generation.load(Ordering::Acquire) != ENDED;
    std::thread::spawn(move || {
        let (mut seen, mut failures, mut lost) = (Ledgers::default(), 0u32, false);
        while wanted() {
            let gone = Cell::new(false);
            let result = client.follow_ledgers(
                || {
                    stream.open();
                    if lost && tx.send(Bg::LedgersReopened).is_err() {
                        gone.set(true);
                    }
                },
                &wanted,
                |e| {
                    if let Some(key) = seen.changed(&e, stream.settled())
                        && tx.send(Bg::LedgerChanged(key, Instant::now())).is_err()
                    {
                        gone.set(true);
                    }
                    !gone.get()
                },
            );
            stream.close();
            if gone.get() {
                return;
            }
            lost = true;
            failures = if result.is_ok() { 0 } else { failures + 1 };
            std::thread::sleep(backoff(failures));
        }
    });
}

pub fn catalog(client: Client, cursor: Arc<AtomicU64>, resume: Receiver<()>, tx: Sender<Feed>, generation: Arc<AtomicU64>, mine: u64) {
    let current = move || generation.load(Ordering::Acquire) == mine;
    std::thread::spawn(move || {
        let mut failures = 0u32;
        while current() {
            let mut gone = false;
            let result = client.follow_catalog(cursor.load(Ordering::Acquire), &current, |e| {
                let Some(event) = CatalogEvent::of(&e) else { return true };
                cursor.fetch_max(event.seq, Ordering::AcqRel);
                gone |= tx.send(Feed::Catalog(mine, event)).is_err();
                !gone
            });
            if gone || !current() {
                return;
            }
            match result {
                Ok(Opened::Gap) => {
                    if tx.send(Feed::Gap(mine)).is_err() || resume.recv().is_err() {
                        return;
                    }
                    failures = 0;
                    continue;
                }
                Ok(Opened::Stream) => failures = 0,
                Err(_) => failures += 1,
            }
            if failures == 1 && crate::pairing::on() && tx.send(Feed::Poke).is_err() {
                return;
            }
            std::thread::sleep(backoff(failures));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_keeps_reconnecting_to_a_computer_left_while_it_was_asleep() {
        let generation = Arc::new(AtomicU64::new(0));
        let (bg, _kept) = agenthail_ui::wake::channel();
        let (feed, _fed) = std::sync::mpsc::channel();
        let (_resume, resumed) = std::sync::mpsc::channel();
        let asleep = || Client::new("http://127.0.0.1:1", "sample");
        events(asleep(), 0, bg.clone(), generation.clone(), 0);
        ledgers(asleep(), bg, Stream::default(), generation.clone());
        catalog(asleep(), Arc::default(), resumed, feed, generation.clone(), 0);
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(Arc::strong_count(&generation) > 1);
        drop(EndsStreams(generation.clone()));
        let started = Instant::now();
        while Arc::strong_count(&generation) > 1 {
            assert!(started.elapsed() < std::time::Duration::from_secs(20), "a stream is still trying");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
}
