use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{RecvTimeoutError, Sender};
use std::time::Duration;

use agenthail_ui::wake::to_thread;
use feed::catalog::Client;
use feed::computers::{self, Introduced};

use super::{Done, Joining, LOOPBACK};
use crate::Bg;

const FIRST: Duration = Duration::from_secs(30);
const MOST: Duration = Duration::from_secs(300);

pub fn start(client: Client, out: feed::wake::Sender<Bg>) -> Sender<()> {
    let (poke, poked) = to_thread();
    std::thread::spawn(move || {
        let mut refused = HashSet::new();
        let mut said = HashMap::new();
        let mut wait = FIRST;
        loop {
            let waiting = match round(&client, &out, &mut refused, &mut said) {
                Ok(waiting) => waiting,
                Err(()) => return,
            };
            wait = if waiting { wait } else { MOST };
            match poked.recv_timeout(wait) {
                Ok(()) => wait = FIRST,
                Err(RecvTimeoutError::Timeout) => wait = (wait * 2).min(MOST),
                Err(RecvTimeoutError::Disconnected) => return,
            }
            while poked.try_recv().is_ok() {}
        }
    });
    poke
}

fn round(client: &Client, out: &feed::wake::Sender<Bg>, refused: &mut HashSet<String>, said: &mut HashMap<String, Joining>) -> Result<bool, ()> {
    let mut tell = |host: &str, now: Joining| {
        if said.insert(host.to_string(), now.clone()).as_ref() == Some(&now) {
            return Ok(());
        }
        out.send(Bg::Pairing(Done::Joining(host.to_string(), now))).map_err(|_| ())
    };
    let Ok(members) = client.network_members() else { return Ok(true) };
    out.send(Bg::Pairing(Done::Members(members.clone()))).map_err(|_| ())?;
    let mut waiting = false;
    for member in members {
        let paired = computers::with(|b| b.get(&member.id).is_some()).unwrap_or(true);
        if paired || refused.contains(&member.id) {
            continue;
        }
        let known = tell(&member.id, Joining::Now);
        known?;
        let now = match client.introduce(&member.id, LOOPBACK) {
            Introduced::Invite(invite) => match super::add(&invite) {
                Ok(_) => Joining::Joined,
                Err(no) if no.unreachable => Joining::Asleep,
                Err(no) => Joining::Refused(no.message),
            },
            Introduced::Asleep => Joining::Asleep,
            Introduced::Refused(why) => Joining::Refused(why),
        };
        waiting |= now == Joining::Asleep;
        if matches!(now, Joining::Refused(_)) {
            refused.insert(member.id.clone());
        }
        tell(&member.id, now)?;
    }
    Ok(waiting)
}
