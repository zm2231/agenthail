use std::cell::{Cell, RefCell};
use std::sync::atomic::Ordering;
use std::time::Duration;

use feed::catalog::Client;
use feed::host::Endpoint;
use feed::look::{self as fl, Look};
use feed::wake::Sender;
use feed::watch::Reconnect;

use super::{FOLLOWING, Got, SAMPLE_SIDE, SCREEN, ticket};

const SIGN_IN_WAIT: Duration = Duration::from_secs(10);
const FIRST_READ_RETRY: Duration = Duration::from_secs(10);

struct Reader {
    class: &'static str,
    device: String,
    decoded_at: u32,
    fetched: Vec<String>,
    tx: Sender<Got>,
}

pub(super) fn follow(tx: Sender<Got>, mine: u64) {
    let wanted = || FOLLOWING.load(Ordering::Acquire) == mine;
    let mut client = loop {
        match Endpoint::local().and_then(|e| e.client()) {
            Ok(client) => break client,
            Err(e) => {
                if tx.send(Got::Problem(Some(format!("Can't read appearance settings without Agenthail's sign-in ({e}); waiting for it.")))).is_err() {
                    return;
                }
                std::thread::sleep(SIGN_IN_WAIT);
            }
        }
    };
    let device = feed::platform::current().device_name();
    if tx.send(Got::Device(device.clone())).is_err() {
        return;
    }
    let reader = RefCell::new(Reader { class: feed::platform::current().device_class(), device, decoded_at: 0, fetched: Vec::new(), tx: tx.clone() });
    let mut cursor: Option<u64> = None;
    let mut reconnect = Reconnect::default();
    loop {
        if let Ok(fresh) = Endpoint::local().and_then(|e| e.client()) {
            client = fresh;
        }
        let after = match cursor {
            Some(after) => after,
            None => match client.base_settings() {
                Ok(base) => base.event_cursor,
                Err(f) => {
                    if tx.send(Got::Problem(Some(format!("Couldn't read appearance settings: {}", f.message)))).is_err() {
                        return;
                    }
                    std::thread::sleep(FIRST_READ_RETRY);
                    continue;
                }
            },
        };
        let (open, last, heard) = (Cell::new(true), Cell::new(after), Cell::new(false));
        let result = client.follow_events(
            after,
            || open.set(read(&client, &mut reader.borrow_mut())),
            wanted,
            |kind, id| {
                last.set(last.get().max(id));
                heard.set(true);
                if kind == "ui.changed" || kind == "stream.reset" {
                    open.set(read(&client, &mut reader.borrow_mut()));
                }
                open.get()
            },
        );
        if !open.get() || !wanted() {
            return;
        }
        cursor = Some(last.get());
        if heard.get() {
            reconnect.reset();
        }
        if let Err(e) = result
            && tx.send(Got::Problem(Some(format!("Can't follow appearance changes right now ({e}); reconnecting.")))).is_err()
        {
            return;
        }
        std::thread::sleep(reconnect.next());
    }
}

fn read(client: &Client, r: &mut Reader) -> bool {
    let ticket = ticket();
    let view = match client.ui_view(r.class, &r.device) {
        Ok(view) => view,
        Err(f) => return r.tx.send(Got::Problem(Some(format!("Couldn't read appearance settings: {}", f.message)))).is_ok(),
    };
    let paths = Look::from_view(&view).images();
    let side = SCREEN.load(Ordering::Relaxed);
    if side != r.decoded_at {
        r.decoded_at = side;
        r.fetched.clear();
    }
    r.fetched.retain(|p| paths.contains(p));
    if r.tx.send(Got::View(ticket, Box::new(view))).is_err() {
        return false;
    }
    for path in paths {
        if r.fetched.contains(&path) {
            continue;
        }
        let got = client.ui_background(&path).and_then(|data| fl::decode(&data, side, SAMPLE_SIDE));
        if got.is_ok() {
            r.fetched.push(path.clone());
        }
        if r.tx.send(Got::Image(path, side, got)).is_err() {
            return false;
        }
    }
    true
}
