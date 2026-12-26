use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use feed::catalog::Client;

use crate::Bg;

#[derive(Default)]
struct Running {
    seq: u64,
    reads: HashMap<String, (u64, bool)>,
    #[cfg(test)]
    asked: usize,
    #[cfg(test)]
    wanted: usize,
}

#[derive(Clone, Default)]
pub struct Reads(Arc<Mutex<Running>>);

struct Held(Reads, String, u64);

impl Drop for Held {
    fn drop(&mut self) {
        let mut running = self.0.0.lock().unwrap_or_else(|e| e.into_inner());
        if running.reads.get(&self.1).is_some_and(|(seq, _)| *seq == self.2) {
            running.reads.remove(&self.1);
        }
    }
}

impl Reads {
    fn begin(&self, id: &str) -> Option<Held> {
        let mut running = self.0.lock().unwrap_or_else(|e| e.into_inner());
        #[cfg(test)]
        {
            running.asked += 1;
        }
        if let Some((_, again)) = running.reads.get_mut(id) {
            *again = true;
            return None;
        }
        running.seq += 1;
        let seq = running.seq;
        running.reads.insert(id.to_string(), (seq, false));
        Some(Held(self.clone(), id.to_string(), seq))
    }

    fn again(&self, held: &Held) -> bool {
        let mut running = self.0.lock().unwrap_or_else(|e| e.into_inner());
        match running.reads.get_mut(&held.1) {
            Some((seq, again)) if *seq == held.2 && *again => {
                *again = false;
                true
            }
            Some((seq, _)) if *seq == held.2 => {
                running.reads.remove(&held.1);
                false
            }
            _ => false,
        }
    }

    /// Reads a session's open requests after each delay; a read asked for while one is under way runs once when it lands.
    pub fn fetch(&self, client: Client, tx: feed::wake::Sender<Bg>, id: String, delays_ms: &'static [u64]) {
        #[cfg(test)]
        {
            self.0.lock().unwrap_or_else(|e| e.into_inner()).wanted += delays_ms.len();
        }
        let reads = self.clone();
        let start = Instant::now();
        std::thread::spawn(move || {
            for at in delays_ms {
                std::thread::sleep((start + Duration::from_millis(*at)).saturating_duration_since(Instant::now()));
                let Some(held) = reads.begin(&id) else { continue };
                loop {
                    let fetched_at = Instant::now();
                    let landed = match client.requests(&id) {
                        Ok(read) if read.whole => Bg::Requests(id.clone(), read.open, fetched_at),
                        Ok(read) => Bg::RequestsInPart(id.clone(), read.open, fetched_at),
                        Err(why) => Bg::RequestsUnread(id.clone(), why.to_string(), fetched_at),
                    };
                    let _ = tx.send(landed);
                    if !reads.again(&held) {
                        break;
                    }
                }
            }
        });
    }
}

#[cfg(test)]
impl Reads {
    /// How many reads have begun, each on a thread of its own and so a little after the app asks.
    pub fn asked(&self) -> usize {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).asked
    }

    /// How many the app has asked for.
    pub fn wanted(&self) -> usize {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).wanted
    }
}
