use super::*;

pub(crate) fn take(s: &mut App, message: Bg, tx: &mut Tx, arrived: &mut bool) -> bool {
    match message {
        Bg::Snapshot(at, epoch, seq, sessions, touched) => {
            ui::new_session::connected(s);
            snapshot(s, &at, &epoch, seq, sessions, touched)
        }
        Bg::Touched(ids) => {
            live(s);
            rows_touched(s, Some(ids))
        }
        Bg::Changed(wants) => changed_elsewhere(s, wants),
        Bg::Reopened => {
            reopened(s);
            true
        }
        Bg::LedgerChanged(key, at) => {
            ui::ready::ledger_changed(s, &key);
            let moved = items_changed(s, Some(&key));
            over::worksearch::ledger_changed(s, Some(&key));
            ask_overview(s, Ask::Ledger(key, at));
            moved
        }
        Bg::LedgersReopened => {
            ui::ready::reopened(s);
            items_changed(s, None);
            over::worksearch::ledger_changed(s, None);
            ask_overview(s, Ask::Reopened);
            true
        }
        Bg::SessionNews => {
            ask_overview(s, Ask::Refresh);
            over::listing::news(s);
            over::worktrees::changed(s);
            false
        }
        Bg::SessionsMoved => {
            over::listing::news(s);
            false
        }
        Bg::Removed(gone) => {
            over::search::removed(s, &gone);
            follow_rekeys(s, gone.iter().filter_map(|r| Some((r.id.clone(), r.rekeyed_to.clone()?))));
            gone.iter().filter(|r| !r.unlisted && r.rekeyed_to.is_none()).for_each(|r| ui::answers::forget_chat(s, &r.id));
            over::earlier::removed(s, &gone);
            over::listing::removed(s, &gone);
            over::worktrees::changed(s);
            true
        }
        Bg::Item(id, seq, item) => {
            if s.item_reads.1.get(&id) != Some(&seq) {
                return false;
            }
            s.item_reads.1.remove(&id);
            match item {
                Some(item) => differs::put(&mut s.items, id, item),
                None => s.items.remove(&id).is_some(),
            }
        }
        Bg::Overview(fetched) => {
            *arrived = true;
            overview(s, fetched)
        }
        Bg::Tail(id, last_active, result, at) => {
            s.ov.live.take_tail(&id, last_active, result, at);
            kept::save(s);
            fetch_tails(s);
            false
        }
        Bg::Names(named) => {
            if s.ov.live.take_names(named) {
                kept::save(s);
            }
            false
        }
        Bg::Ledger(project, started, result) => {
            if s.ov.live.take_ledger(&project, started, result) {
                kept::save(s);
            }
            false
        }
        Bg::OverviewError(error, timed_out) => {
            let failure = format!("{OVERVIEW_FAILED}{error}");
            let before = (s.ov.notice.clone(), s.ov.overview_timeout.clone(), s.ov.timeout_due);
            if timed_out {
                (s.ov.overview_timeout, s.ov.timeout_due) = (Some(failure), true);
            } else {
                s.ov.notice = Some(failure);
                (s.ov.overview_timeout, s.ov.timeout_due) = (None, false);
            }
            before != (s.ov.notice.clone(), s.ov.overview_timeout.clone(), s.ov.timeout_due)
        }
        Bg::SendSettings(busy, rekeyed, queue) => send_settings(s, &busy, rekeyed, queue),
        Bg::DecisionsRev(rev) => {
            over::inbox::rev_seen(s, &rev);
            false
        }
        Bg::LeadReplacements(list) => ui::notice::take_replacements(s, list),
        Bg::Requests(id, requests, fetched_at) => {
            let id = feed::composer::current(&s.rekeyed, &id).to_string();
            ui::answers::tried(s, &id, fetched_at, None) | take_requests(s, id, requests, true, fetched_at)
        }
        Bg::RequestsUnread(id, why, at) => ui::answers::tried(s, &id, at, Some(why)),
        Bg::RequestsInPart(id, requests, fetched_at) => {
            let id = feed::composer::current(&s.rekeyed, &id).to_string();
            ui::answers::tried(s, &id, fetched_at, Some("Its agent didn't say in time.".into())) | take_requests(s, id, requests, false, fetched_at)
        }
        Bg::Queue(id, asked, result) => ui::queue::take(s, id, asked, result),
        Bg::Crew(done) => ui::subagents::done(s, done),
        Bg::Notice(done) => acted(|| ui::notice::take(s, done)),
        Bg::Link(found) => acted(|| link::found(s, found)),
        Bg::Pairing(done) => acted(|| pairing::take(s, done)),
        Bg::Sent(id, pending, retry, result) => acted(|| take_sent(s, id, pending, retry, result)),
        Bg::Saved(id, pending, retry, result) => acted(|| saved(s, &id, pending, retry, result, tx)),
        Bg::Stopped(id, result) => acted(|| stopped(s, &id, result)),
        Bg::Answered(id, request, result) => acted(|| answered(s, id, request, result)),
        Bg::NewSession(loaded) => acted(|| ui::new_session::take(s, loaded)),
        Bg::QueueDone(id, queue_id, done) => acted(|| ui::queue::done(s, id, queue_id, done)),
        Bg::Recovered(back) => acted(|| ui::queue::restore(s, back)),
        Bg::Older(id, generation, result) => acted(|| history::take_older(s, id, generation, result)),
        Bg::Body(id, generation, item, version, result) => acted(|| history::take_body(s, tx, id, generation, item, version, result)),
        Bg::BodyDue(id, generation, item) => acted(|| history::body_due(s, tx, id, generation, item)),
        Bg::Attach(done) => acted(|| ui::attach::done(s, done, tx)),
        Bg::Complete(done) => acted(|| ui::complete::done(s, done)),
        Bg::Down(problem) => acted(|| ui::connect::down(s, problem)),
        Bg::Started(result) => acted(|| ui::connect::started(s, result)),
        Bg::OpenAgain => acted(|| ui::connect::open_again(s)),
        Bg::Looked(id, seq, result) => ui::gone::looked(s, &id, seq, result),
        Bg::Fixed(id, seq, fix, result) => acted(|| ui::gone::fixed(s, &id, seq, fix, result)),
    }
}

fn acted(apply: impl FnOnce()) -> bool {
    apply();
    true
}

fn snapshot(s: &mut App, at: &str, epoch: &str, seq: u64, sessions: Vec<Session>, touched: Option<Vec<String>>) -> bool {
    let taken = s.ov.live.take_sessions(at, epoch, seq, sessions);
    if taken {
        kept::save(s);
    }
    if taken && s.ov.live.stale() {
        s.sessions = s.ov.live.shared_sessions();
        feed::holders::pins().prune(&s.sessions);
        over::nav::catalog(s);
        fetch_tails(s);
        for project in s.ov.live.missing_ledgers() {
            fetch_ledger(s, &project);
        }
    }
    over::projects::catch_up(s);
    live(s);
    rows_touched(s, touched)
}

fn live(s: &mut App) {
    s.status = "live".into();
    ui::connect::up(s);
}

fn rows_touched(s: &mut App, touched: Option<Vec<String>>) -> bool {
    lead_requests_changed(s, touched.as_deref());
    let mut moved = false;
    for (w, id) in ui::follow::chats(s, ui::follow::ANY).into_iter().filter(|(_, id)| touched.as_ref().is_none_or(|t| t.contains(id))) {
        ui::window::within(s, w, |s| {
            moved |= selected_changed(s, &id);
            if touched.is_some() {
                selected_moved(s, &id);
            }
        });
    }
    moved
}

fn overview(s: &mut App, mut fetched: Box<Fetched>) -> bool {
    let before = (s.ov.notice.clone(), s.ov.overview_timeout.clone(), s.earlier.activity_missing);
    if s.ov.notice.as_deref().is_some_and(|n| n.starts_with(OVERVIEW_FAILED)) {
        s.ov.notice = None;
    }
    (s.ov.overview_timeout, s.ov.timeout_due) = (None, false);
    follow_rekeys(s, std::mem::take(&mut fetched.recorded.rekeyed));
    s.earlier.activity_missing = fetched.recorded.activity_missing;
    ui::ready::moved(s, &fetched.moved);
    s.ov.live.refresh(*fetched);
    kept::save(s);
    ui::connect::answered(s);
    s.sessions = s.ov.live.shared_sessions();
    feed::holders::pins().prune(&s.sessions);
    over::nav::catalog(s);
    fetch_tails(s);
    for project in s.ov.live.missing_ledgers() {
        fetch_ledger(s, &project);
    }
    before != (s.ov.notice.clone(), s.ov.overview_timeout.clone(), s.earlier.activity_missing)
}

fn send_settings(s: &mut App, busy: &str, rekeyed: HashMap<String, String>, queue: Vec<feed::catalog::QueueRow>) -> bool {
    s.snapshots += 1;
    let mut moved = s.snapshots == 1 || !s.queued.is_empty() || ui::complete::goals_waiting(s);
    moved |= differs::set(&mut s.queue_rows, queue);
    moved |= differs::set(&mut s.busy_default, Busy::parse(busy));
    moved |= follow_rekeys(s, rekeyed);
    moved |= ui::complete::goals_moved(s);
    let (rows, keys, seen) = (&s.queue_rows, &s.rekeyed, s.snapshots);
    let mut left = Vec::new();
    for (id, receipts) in s.queued.iter_mut() {
        let before = receipts.len();
        receipts.retain(|(at, receipt)| feed::composer::queued_note(rows, keys, id, receipt, seen >= at + 2).is_some());
        if receipts.len() < before {
            left.push(id.clone());
        }
    }
    s.queued.retain(|_, receipts| !receipts.is_empty());
    for id in &left {
        ui::complete::refresh(s, id);
    }
    moved || !left.is_empty()
}

fn take_requests(s: &mut App, id: String, mut requests: Vec<OpenRequest>, whole: bool, fetched_at: std::time::Instant) -> bool {
    ui::answers::heard(s, &id, &requests, whole, fetched_at);
    ui::answers::sighted(s, &id, &requests, false, fetched_at);
    if s.requests_at.get(&id).is_some_and(|newest| *newest > fetched_at) {
        return false;
    }
    let led = over::request_led(s, &id);
    s.requests_at.insert(id.clone(), fetched_at);
    requests.retain(|r| !ui::answers::closed(s, &id, &r.id));
    let reopened = s.reopen_undelivered(&id, &requests, fetched_at);
    // What this one leaves out stays, unless that means it's closed.
    let held: Vec<OpenRequest> = s.requests.get(&id).into_iter().flatten().filter(|r| !requests.iter().any(|n| n.id == r.id) && !ui::answers::closed(s, &id, &r.id)).cloned().collect();
    requests.extend(held);
    let mut moved = reopened || over::request_led(s, &id) != led;
    if requests.iter().any(|r| !ui::answers::settled(s, &id, &r.id) && ui::answers::status(s, &id, &r.id).is_none()) && s.status_line.get(&id).is_some_and(|l| s.answer_status.values().any(|a| a == l)) {
        moved |= s.status_line.remove(&id).is_some();
    }
    moved |= differs::put(&mut s.requests, id.clone(), requests);
    if moved {
        let focused = over::focused_need(s);
        over::requested_needs(s, focused);
        settings::sessions_changed(&s.sessions, &s.ov.needs, over::needs_count(s));
    }
    over::inbox::card_read(s, &id);
    moved
}

fn stopped(s: &mut App, id: &str, result: Result<feed::composer::Stop, feed::catalog::RespondError>) {
    let id = feed::composer::current(&s.rekeyed, id).to_string();
    s.stopping.remove(&id);
    let status = match result {
        Ok(stop) => stop.note().to_string(),
        Err(error) if error.maybe_delivered => format!("Stop sent, not confirmed: {}", error.message),
        Err(error) => format!("Couldn't stop: {}", error.message),
    };
    note(s, &id, status);
}

fn answered(s: &mut App, id: String, request: String, result: Result<(), feed::catalog::RespondError>) {
    let sent = s.answering.take().unwrap_or_default();
    let retired = feed::composer::current(&s.rekeyed, &id) != id;
    let id = feed::composer::current(&s.rekeyed, &id).to_string();
    let key = ui::answers::key(s, &id, &request);
    if let Some(done_at) = s.settled.get_mut(&key) {
        *done_at = Some(ui::answers::now());
    }
    if result.as_ref().err().is_none_or(|e| e.maybe_delivered) {
        ui::answers::took(s, &sent.words);
        ui::secret::sent(s, &key);
    } else {
        ui::secret::refused(s, &key);
    }
    let status = match result {
        Ok(()) => {
            ui::answers::answered(s, &id, &request);
            "Answered".to_string()
        }
        Err(error) if error.maybe_delivered => {
            ui::answers::unknown(s, &key, sent.since);
            ui::answers::not_confirmed(s, &id, &request, &error.message);
            format!("Sent, not confirmed: {}", error.message)
        }
        Err(error) => {
            s.settled.remove(&key);
            ui::answers::refused(s, &key, &error, retired, sent.since);
            format!("Not answered: {}", error.message)
        }
    };
    note(s, &id, status.clone());
    if status != "Answered" {
        ui::answers::tell_of(s, None, &id, &status);
    }
    s.answer_status.insert(key, status);
    fetch_requests_at(s, &id, &[0, 2000, 6000, 9000]);
    over::inbox::answered(s, &id);
}
