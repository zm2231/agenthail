use std::sync::mpsc::Receiver;

use feed::voice::{Call, Effect, Failure, Job, Req, State, Trail};

const CONFIRM_SECS: f64 = 20.0;
const SAVE_RETRY_SECS: f64 = 5.0;

pub const MICROPHONE: &str = "microphone";

pub trait Device {
    fn send(&mut self, job: Job, within: Option<f64>);
    fn ask(&mut self, attempt: &str);
    fn start(&mut self, attempt: &str, name: &str);
    fn answer(&mut self, attempt: &str, sdp: &str);
    fn mute(&mut self, attempt: &str, muted: bool);
    fn end(&mut self);
    fn finishing(&mut self, finishing: bool);
    fn save(&mut self, trail: &mut Trail) -> bool;
}

pub enum Said {
    Replied(Job, Result<State, Failure>),
    Heard { attempt: String, kind: String, value: String },
}

pub struct Line<D> {
    pub call: Call,
    pub computer: String,
    pub name: String,
    device: D,
    ended: Option<f64>,
    finishing: bool,
    save_after: f64,
    read: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Strip {
    Call(String),
    Failed,
}

impl<D: Device> Line<D> {
    pub fn new(target: &str, name: &str, computer: &str, trail: Trail, device: D) -> Line<D> {
        let mut call = Call::new(target);
        call.name(target, name);
        call.computer = computer.into();
        call.trail = trail;
        call.peer("ready", "", 0.0);
        call.visible = false;
        Line { call, computer: computer.into(), name: name.into(), device, ended: None, finishing: false, save_after: 0.0, read: None }
    }

    pub fn device(&mut self) -> &mut D {
        &mut self.device
    }

    pub fn strip(&self) -> Option<Strip> {
        if self.call.visible {
            return None;
        }
        if self.call.has_local_call() {
            return Some(Strip::Call(self.call.title()));
        }
        (self.call.error.is_some() && self.call.error != self.read).then_some(Strip::Failed)
    }

    fn called(&self) -> String {
        let named = if self.call.routed() { Some(self.name.clone()).filter(|n| !n.trim().is_empty()) } else { None };
        self.call.route_name().or(named).unwrap_or_else(|| "Orchestrator".into())
    }

    pub fn talking(&mut self, now: f64) -> bool {
        self.call.expire(now);
        self.call.has_local_call()
    }

    pub fn put_down(mut self) -> Trail {
        self.device.finishing(false);
        self.call.trail
    }

    pub fn show(&mut self, shown: bool) {
        self.call.visible = shown;
    }

    pub fn act(&mut self, action: impl FnOnce(&mut Call) -> Vec<Effect>, now: f64) {
        let effects = action(&mut self.call);
        self.run(effects, now);
    }

    pub fn hear(&mut self, said: Said, now: f64) {
        let effects = match said {
            Said::Replied(job, result) => self.call.reply(job, result, now),
            Said::Heard { attempt, kind, value } if kind == MICROPHONE => self.call.mic(&attempt, value == "granted"),
            Said::Heard { attempt, kind, value } => self.call.heard(&attempt, &kind, &value, now),
        };
        self.run(effects, now);
    }

    pub fn turn(&mut self, now: f64) -> Option<f64> {
        self.call.expire(now);
        if self.call.visible {
            self.read = self.call.error.clone();
        }
        if self.wanted(now) {
            let effects = self.call.tick(now);
            self.run(effects, now);
        }
        let wanted = self.wanted(now);
        let finishing = self.call.hangup_pending && self.confirming(now);
        if finishing != self.finishing {
            self.finishing = finishing;
            self.device.finishing(finishing);
        }
        if self.call.trail.changed && now >= self.save_after {
            if self.device.save(&mut self.call.trail) {
                self.call.trail.changed = false;
            } else {
                self.save_after = now + SAVE_RETRY_SECS;
            }
        }
        let next = self.call.next_due().filter(|_| wanted);
        let over = self.call.hangup_over_at();
        let given_up = self.ended.filter(|_| finishing).map(|at| at + CONFIRM_SECS);
        let save = self.call.trail.changed.then_some(self.save_after);
        [next, over, given_up, save].into_iter().flatten().min_by(f64::total_cmp)
    }

    fn wanted(&mut self, now: f64) -> bool {
        if self.call.has_local_call() || !self.call.active() {
            self.ended = None;
        } else {
            self.ended.get_or_insert(now);
        }
        self.call.visible || self.call.has_local_call() || self.call.hangup_pending && self.confirming(now)
    }

    fn confirming(&self, now: f64) -> bool {
        self.ended.is_some_and(|at| now - at < CONFIRM_SECS)
    }

    fn within(&self, req: &Req, now: f64) -> Option<f64> {
        let left = self.ended.map(|at| at + CONFIRM_SECS - now).filter(|left| *left > 0.0);
        (!matches!(req, Req::Start(_))).then(|| left.unwrap_or(CONFIRM_SECS))
    }

    fn run(&mut self, effects: Vec<Effect>, now: f64) {
        for effect in effects {
            let attempt = self.call.attempt().unwrap_or_default();
            match effect {
                Effect::Fetch(job) => {
                    let within = self.within(&job.req, now);
                    self.device.send(job, within);
                }
                Effect::AskMic(attempt) => self.device.ask(&attempt),
                Effect::PeerStart(attempt) => {
                    let name = self.called();
                    self.device.start(&attempt, &name);
                }
                Effect::PeerAnswer(sdp) => self.device.answer(attempt, &sdp),
                Effect::PeerMute(muted) => self.device.mute(attempt, muted),
                Effect::PeerEnd => self.device.end(),
                Effect::Note(note) => eprintln!("voice: {note}"),
            }
        }
    }
}

pub fn see_off(inbox: Receiver<Said>, carry: impl Fn(&Job)) {
    for said in inbox {
        if let Said::Replied(job, _) = said {
            job.left_behind().iter().for_each(&carry);
        }
    }
}

#[cfg(test)]
#[path = "line_tests.rs"]
mod tests;
