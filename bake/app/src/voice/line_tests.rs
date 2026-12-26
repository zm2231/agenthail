use std::collections::VecDeque;

use feed::voice::MIC_DENIED;
use serde_json::json;

use super::*;

#[derive(Default)]
struct Phone {
    jobs: VecDeque<(Job, Option<f64>)>,
    said: VecDeque<Said>,
    microphone_refused: bool,
    audio_refused: bool,
    unwritable: bool,
    asked: usize,
    started: usize,
    audio: bool,
    silent: bool,
    finishing: bool,
    saves: usize,
}

impl Phone {
    fn say(&mut self, attempt: &str, kind: &str, value: &str) {
        self.said.push_back(Said::Heard { attempt: attempt.into(), kind: kind.into(), value: value.into() });
    }
}

impl Device for Phone {
    fn send(&mut self, job: Job, within: Option<f64>) {
        self.jobs.push_back((job, within));
    }

    fn ask(&mut self, attempt: &str) {
        self.asked += 1;
        self.say(attempt, MICROPHONE, if self.microphone_refused { "denied" } else { "granted" });
    }

    fn start(&mut self, attempt: &str, _: &str) {
        self.started += 1;
        self.audio = !self.audio_refused;
        if self.audio_refused { self.say(attempt, "error", "iOS refused to start the call (2).") } else { self.say(attempt, "offer", "v=0 offer") }
    }

    fn answer(&mut self, attempt: &str, _: &str) {
        self.say(attempt, "connection", "connected");
        self.say(attempt, "channel", "open");
    }

    fn mute(&mut self, _: &str, muted: bool) {
        self.silent = muted;
    }

    fn end(&mut self) {
        self.audio = false;
    }

    fn finishing(&mut self, finishing: bool) {
        self.finishing = finishing;
    }

    fn save(&mut self, _: &mut Trail) -> bool {
        self.saves += 1;
        !self.unwritable
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Reach {
    #[default]
    Up,
    Refused,
    Silent,
}

#[derive(Default)]
struct Computer {
    phase: String,
    attempt: Option<String>,
    reach: Reach,
    reads_stall: bool,
    starts_late: bool,
    late: Option<(Job, State)>,
    starts: usize,
    stops: usize,
    beats: Vec<f64>,
    heard_muted: Vec<bool>,
    asked: Vec<String>,
}

impl Computer {
    fn answer(&mut self, job: &Job, now: f64) -> Option<Result<State, Failure>> {
        self.asked.push(job.action.as_ref().map_or("read".into(), |a| a.action.clone()));
        match self.reach {
            Reach::Up => {}
            Reach::Refused => return Some(Err("connection refused".into())),
            Reach::Silent => return None,
        }
        if self.reads_stall && job.action.is_none() {
            return None;
        }
        if let Some(action) = &job.action {
            match action.action.as_str() {
                "start" => {
                    self.starts += 1;
                    self.phase = "negotiating".into();
                    self.attempt = action.attempt_id.clone();
                }
                "connected" => self.phase = "connected".into(),
                "heartbeat" => self.beats.push(now),
                "input-state" => self.heard_muted.extend(action.muted),
                "stop" => {
                    self.stops += 1;
                    self.phase = "ended".into();
                }
                _ => {}
            }
        }
        let sdp = self.attempt.as_ref().filter(|_| self.phase != "ended").map(|_| "v=0 answer");
        let state: State = serde_json::from_value(json!({"protocol": 1, "phase": self.phase, "attemptId": self.attempt, "sdp": sdp})).unwrap();
        if self.starts_late && matches!(job.req, Req::Start(_)) {
            self.late = Some((job.clone(), state));
            return None;
        }
        Some(Ok(state))
    }
}

struct Rig {
    line: Line<Phone>,
    computer: Computer,
    now: f64,
    timer: bool,
    last_worker: f64,
}

impl Rig {
    fn new(phone: Phone) -> Rig {
        let mut line = Line::new("", "Desk", "desk", Trail::default(), phone);
        line.show(true);
        let mut rig = Rig { line, computer: Computer { phase: "ready".into(), ..Computer::default() }, now: 0.0, timer: true, last_worker: 0.0 };
        rig.run(1.0);
        rig
    }

    fn connected() -> Rig {
        let mut rig = Rig::new(Phone::default());
        rig.act(Call::call);
        rig.run(5.0);
        assert!(rig.line.call.audio_connected && rig.line.device.audio, "{:?}", rig.line.call.error);
        rig
    }

    fn run(&mut self, seconds: f64) {
        let until = self.now + seconds;
        loop {
            let due = self.line.turn(self.now);
            if let Some(said) = self.line.device.said.pop_front() {
                self.line.hear(said, self.now);
                continue;
            }
            if let Some((job, within)) = self.line.device.jobs.pop_front() {
                self.last_worker = self.last_worker.max(self.now + within.unwrap_or(30.0));
                if let Some(result) = self.computer.answer(&job, self.now) {
                    self.line.hear(Said::Replied(job, result), self.now);
                }
                continue;
            }
            self.timer = due.is_some();
            match due {
                Some(at) if at <= until => self.now = at.max(self.now + 0.02),
                _ => break,
            }
        }
        self.now = until;
    }

    fn act(&mut self, action: fn(&mut Call) -> Vec<Effect>) {
        self.line.act(action, self.now);
    }

    fn away(&mut self) {
        self.line.show(false);
    }

    fn say(&mut self, kind: &str, value: &str) {
        let attempt = self.line.call.attempt().unwrap_or_default().to_string();
        self.line.device.say(&attempt, kind, value);
    }
}

#[test]
fn a_call_in_the_background_keeps_telling_the_computer_it_is_alive() {
    let mut rig = Rig::connected();
    rig.away();
    rig.computer.beats.clear();
    rig.run(180.0);
    let beats = &rig.computer.beats;
    assert!(beats.len() >= 17, "{beats:?}");
    assert!(beats.windows(2).all(|pair| pair[1] - pair[0] < 11.0), "{beats:?}");
    assert!(rig.line.call.audio_connected);
}

#[test]
fn every_way_a_call_ends_turns_off_the_audio_and_the_timer() {
    type End = fn(&mut Rig);
    let endings: [(&str, &str, End); 10] = [
        ("hung up in the app", "local_hangup", |rig| rig.act(Call::hangup)),
        ("hung up on the lock screen", "user_hangup", |rig| rig.say("ended", "user_hangup")),
        ("ended by iOS", "system_reset", |rig| rig.say("ended", "system_reset")),
        ("audio failed", "peer_failed", |rig| rig.say("connection", "failed")),
        ("audio lost and not back", "peer_disconnected", |rig| rig.say("connection", "disconnected")),
        ("audio library gave up", "audio_error", |rig| rig.say("error", "The call's connection closed.")),
        ("ended by the computer", "host_ended", |rig| rig.computer.phase = "ended".into()),
        ("stopping on the computer", "host_stopping", |rig| rig.computer.phase = "stopping".into()),
        ("computer refuses connections", "host_unreachable", |rig| rig.computer.reach = Reach::Refused),
        ("computer never answers", "host_unreachable", |rig| rig.computer.reach = Reach::Silent),
    ];
    for (name, cause, end) in endings {
        for away in [false, true] {
            let mut rig = Rig::connected();
            if away {
                rig.away();
            }
            end(&mut rig);
            rig.run(65.0);
            assert!(!rig.line.device.audio, "{name}: the audio is still on");
            assert!(!rig.line.device.finishing, "{name}: the app still asks iOS for time");
            assert_eq!(rig.line.call.attempt(), None, "{name}");
            assert_eq!(rig.line.call.trail.last().unwrap().cause.as_deref(), Some(cause), "{name}");
            rig.computer.asked.clear();
            rig.run(60.0);
            assert!(rig.computer.asked.iter().all(|asked| asked == "read"), "{name}: {:?}", rig.computer.asked);
            assert!(!away || !rig.timer, "{name}: the timer still runs with no call and no call screen");
            rig.away();
            rig.run(60.0);
            assert!(!rig.timer, "{name}: the timer still runs with no call and no call screen");
        }
    }
}

#[test]
fn a_lost_computer_ends_the_call_before_the_computer_gives_up_on_it() {
    let mut rig = Rig::connected();
    rig.away();
    rig.run(20.0);
    let last = *rig.computer.beats.last().unwrap();
    rig.computer.reach = Reach::Silent;
    rig.run(last + 29.0 - rig.now);
    assert!(rig.line.device.audio, "a short gap keeps the call");
    rig.computer.asked.clear();
    rig.run(3.0);
    assert!(!rig.line.device.audio);
    assert!(rig.computer.asked.iter().any(|asked| asked == "stop") && !rig.computer.asked.iter().any(|asked| asked == "heartbeat"), "{:?}", rig.computer.asked);
    assert!(rig.line.call.error.as_deref().unwrap().starts_with("The connection to desk was lost"));
}

#[test]
fn hanging_up_asks_ios_for_time_until_the_computer_confirms_and_no_longer_than_twenty_seconds() {
    let mut rig = Rig::connected();
    rig.away();
    rig.computer.reach = Reach::Silent;
    rig.act(Call::hangup);
    rig.run(1.0);
    assert!(!rig.line.device.audio && rig.line.device.finishing, "the audio stops at once, the goodbye is still on its way");
    rig.run(17.0);
    assert!(rig.line.device.finishing);
    rig.run(4.0);
    assert!(!rig.line.device.finishing && rig.timer, "iOS is let go; one more turn is due when the computer has dropped the call");
    rig.run(20.0);
    assert!(!rig.timer && !rig.line.call.active());

    let mut rig = Rig::connected();
    rig.away();
    rig.act(Call::hangup);
    rig.run(3.0);
    assert_eq!(rig.computer.stops, 1);
    assert!(!rig.line.device.finishing && !rig.timer);
}

#[test]
fn the_microphone_is_asked_for_only_by_a_call() {
    let mut rig = Rig::new(Phone::default());
    rig.run(30.0);
    assert_eq!((rig.line.device.asked, rig.line.device.started), (0, 0));
    rig.act(Call::call);
    rig.run(2.0);
    assert_eq!((rig.line.device.asked, rig.line.device.started), (1, 1));
}

#[test]
fn a_refused_microphone_starts_no_audio_and_no_call_on_the_computer() {
    let mut rig = Rig::new(Phone { microphone_refused: true, ..Phone::default() });
    rig.act(Call::call);
    rig.run(2.0);
    assert_eq!((rig.line.device.started, rig.computer.starts), (0, 0));
    assert_eq!(rig.line.call.error.as_deref(), Some(MIC_DENIED));
    rig.away();
    rig.run(2.0);
    assert!(!rig.timer);
}

#[test]
fn a_call_ios_refuses_never_reaches_the_computer() {
    let mut rig = Rig::new(Phone { audio_refused: true, ..Phone::default() });
    rig.act(Call::call);
    rig.run(2.0);
    assert_eq!((rig.line.device.started, rig.computer.starts), (1, 0));
    assert_eq!(rig.line.call.error.as_deref(), Some("iOS refused to start the call (2)."));
    assert!(rig.line.call.can_call(), "{:?}", rig.line.call.unavailable());
}

#[test]
fn a_held_call_is_reported_silent_and_comes_back_as_it_was() {
    let mut rig = Rig::connected();
    rig.say("held", "true");
    rig.run(1.0);
    assert_eq!((rig.computer.heard_muted.as_slice(), rig.line.call.title().as_str()), ([true].as_slice(), "On hold"));
    rig.say("held", "false");
    rig.run(1.0);
    assert_eq!(rig.computer.heard_muted, [true, false]);

    rig.act(Call::toggle_mute);
    rig.run(1.0);
    assert!(rig.line.device.silent);
    rig.say("held", "true");
    rig.run(1.0);
    rig.say("held", "false");
    rig.run(1.0);
    assert_eq!(rig.computer.heard_muted, [true, false, true], "a muted call stays muted through a hold");
    assert_eq!(rig.line.call.title(), "Microphone muted");
    rig.say("mute", "false");
    rig.run(1.0);
    assert_eq!(rig.computer.heard_muted, [true, false, true, false], "unmuting from the lock screen counts too");
}

#[test]
fn a_held_call_stays_alive_in_the_background() {
    let mut rig = Rig::connected();
    rig.away();
    rig.say("held", "true");
    rig.run(300.0);
    assert!(rig.line.device.audio && rig.line.call.held);
    assert!(rig.now - rig.computer.beats.last().unwrap() < 11.0);
}

#[test]
fn news_of_an_earlier_call_leaves_the_next_one_alone() {
    let mut rig = Rig::connected();
    let earlier = rig.line.call.attempt().unwrap().to_string();
    rig.act(Call::hangup);
    rig.run(3.0);
    rig.act(Call::call);
    rig.run(3.0);
    assert!(rig.line.call.audio_connected);
    for (kind, value) in [("ended", "user_hangup"), ("error", "late"), ("connection", "failed"), ("held", "true"), ("mute", "true"), (MICROPHONE, "denied")] {
        rig.line.device.say(&earlier, kind, value);
    }
    rig.run(3.0);
    assert!(rig.line.call.audio_connected && rig.line.device.audio);
    assert!(!rig.line.call.held && !rig.line.call.muted);
    assert_eq!(rig.line.call.error, None);
}

#[test]
fn a_call_log_that_could_not_be_saved_is_tried_again() {
    let mut rig = Rig::connected();
    rig.line.device.unwritable = true;
    rig.act(Call::hangup);
    rig.away();
    rig.run(4.0);
    assert!(rig.line.call.trail.changed && rig.timer);
    rig.line.device.unwritable = false;
    rig.run(6.0);
    assert!(!rig.line.call.trail.changed && !rig.timer);
}

#[test]
fn slow_reading_of_the_calls_lines_never_holds_up_its_heartbeats() {
    let mut rig = Rig::connected();
    rig.computer.reads_stall = true;
    rig.computer.beats.clear();
    rig.run(120.0);
    let beats = &rig.computer.beats;
    assert!(beats.len() >= 11 && beats.windows(2).all(|pair| pair[1] - pair[0] < 11.0), "{beats:?}");
    assert!(rig.line.call.audio_connected);
}

#[test]
fn no_request_outlives_the_twenty_seconds_a_hang_up_gets() {
    for before in [0.0, 7.5, 21.0] {
        let mut rig = Rig::connected();
        rig.away();
        rig.computer.reach = Reach::Silent;
        rig.run(before);
        rig.last_worker = rig.last_worker.min(rig.now + CONFIRM_SECS);
        let ended = rig.now;
        rig.act(Call::hangup);
        rig.run(65.0);
        assert!(rig.last_worker <= ended + CONFIRM_SECS, "{before}: {} after {ended}", rig.last_worker);
    }
}

#[test]
fn a_start_that_answers_after_the_app_gave_up_is_still_hung_up_on_the_computer() {
    let mut rig = Rig::new(Phone::default());
    rig.computer.starts_late = true;
    rig.act(Call::call);
    rig.run(2.0);
    let (start, answer) = rig.computer.late.take().expect("the start is waiting for its answer");
    rig.away();
    rig.act(Call::hangup);
    rig.run(25.0);
    assert!(!rig.timer && !rig.line.device.audio && !rig.line.device.finishing);
    let stops = rig.computer.stops;
    rig.line.hear(Said::Replied(start, Ok(answer)), rig.now);
    rig.run(5.0);
    assert_eq!(rig.computer.stops, stops + 1);
    assert!(!rig.timer && !rig.line.device.audio && !rig.line.device.finishing);
}

#[test]
fn a_start_keeps_its_own_limit_so_a_late_yes_is_still_answered_with_a_hang_up() {
    let rig = Rig::connected();
    assert_eq!(rig.line.within(&Req::Start("a1".into()), rig.now), None);
    assert_eq!(rig.line.within(&Req::Stop, rig.now), Some(CONFIRM_SECS));
}

#[test]
fn a_running_call_is_named_on_the_other_pages_and_a_failed_one_until_it_was_seen() {
    let mut rig = Rig::connected();
    assert_eq!(rig.line.strip(), None, "the call screen itself is open");
    rig.away();
    rig.run(1.0);
    assert!(matches!(rig.line.strip(), Some(Strip::Call(title)) if !title.is_empty()));

    rig.act(Call::hangup);
    rig.run(5.0);
    assert_eq!(rig.line.strip(), None, "a call that was hung up leaves nothing behind");

    rig.line.show(true);
    rig.act(Call::call);
    rig.run(5.0);
    rig.away();
    rig.computer.reach = Reach::Silent;
    rig.run(65.0);
    assert!(!rig.line.call.active() && rig.line.call.ended);
    assert_eq!(rig.line.strip(), Some(Strip::Failed));
    rig.line.show(true);
    rig.run(1.0);
    rig.away();
    rig.run(1.0);
    assert_eq!(rig.line.strip(), None, "the reason was read on the call screen");
}

#[test]
fn a_computer_that_went_away_mid_call_leaves_the_phone_free_to_call_from_another() {
    for away in [false, true] {
        let mut rig = Rig::connected();
        assert!(rig.line.talking(rig.now));
        if away {
            rig.away();
        }
        let last = *rig.computer.beats.last().unwrap();
        rig.computer.reach = Reach::Silent;
        rig.act(Call::hangup);
        assert!(!rig.line.talking(rig.now), "a hang-up nobody answered yet doesn't hold the phone");
        rig.run(last + 41.0 - rig.now);
        assert!(!rig.line.call.active(), "away {away}: the line's own timer ends it");
        assert!(!rig.line.talking(rig.now));
    }
}

#[test]
fn a_start_that_answers_after_its_line_was_replaced_is_hung_up_on_its_computer() {
    let mut rig = Rig::new(Phone::default());
    rig.computer.starts_late = true;
    rig.act(Call::call);
    rig.run(2.0);
    let (start, answer) = rig.computer.late.take().expect("the start is waiting for its answer");
    rig.act(Call::hangup);
    assert!(!rig.line.talking(rig.now));
    let attempt = start.action.as_ref().unwrap().attempt_id.clone();
    let (said, inbox) = std::sync::mpsc::channel();
    let late = said.clone();
    drop(said);
    let worker = std::thread::spawn(move || {
        let stops = std::cell::RefCell::new(Vec::new());
        see_off(inbox, |job| stops.borrow_mut().push(job.action.clone().unwrap()));
        stops.into_inner()
    });
    rig.line.put_down();
    late.send(Said::Replied(start, Ok(answer))).unwrap();
    drop(late);
    let stops = worker.join().unwrap();
    assert_eq!(stops.iter().map(|a| (a.action.as_str(), a.attempt_id.clone())).collect::<Vec<_>>(), [("stop", attempt)]);
}
