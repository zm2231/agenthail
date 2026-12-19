use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use time::OffsetDateTime;

use crate::catalog::{Client, RespondError, Session, parse_time};
use crate::settings::AccountSetting;

#[derive(Deserialize, Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageLimit {
    #[serde(default)]
    pub resets_at: Option<String>,
}

#[derive(Deserialize, Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SwitchOffer {
    #[serde(default)]
    pub account: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub reason: Option<String>,
}

impl SwitchOffer {
    pub fn name(&self) -> String {
        if self.label.is_empty() { self.account.clone() } else { self.label.clone() }
    }
}

#[derive(Deserialize, Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LimitResume {
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub refused_at: Option<String>,
    #[serde(default)]
    pub resets_at: Option<String>,
    #[serde(default)]
    pub switch_to: Option<SwitchOffer>,
}

#[derive(Deserialize, Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SessionRoot {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub root: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stop {
    pub label: String,
    pub waiting: bool,
    pub held: bool,
    pub offer: Option<SwitchOffer>,
    pub since: String,
}

pub fn span(minutes: i64) -> String {
    match minutes {
        ..=0 => "now".into(),
        1..=59 => format!("{minutes}m"),
        60..=1439 if minutes % 60 == 0 => format!("{}h", minutes / 60),
        60..=1439 => format!("{}h {}m", minutes / 60, minutes % 60),
        _ => format!("{}d {}h", minutes / 1440, (minutes % 1440) / 60),
    }
}

fn minutes_until(at: Option<&str>, now: OffsetDateTime) -> Option<i64> {
    let at = parse_time(at?)?;
    Some(((at - now).whole_seconds() as f64 / 60.0).ceil() as i64)
}

impl Session {
    pub fn deadlines(&self) -> impl Iterator<Item = OffsetDateTime> + '_ {
        let reset = self.usage_limit.as_ref().and_then(|l| l.resets_at.as_deref());
        let resume = self.limit_resume.as_ref().and_then(|r| r.resets_at.as_deref());
        [reset, resume].into_iter().flatten().filter_map(parse_time)
    }

    pub fn limit(&self, now: OffsetDateTime) -> Option<Stop> {
        let outranked = !matches!(self.display.kind.as_str(), "" | "limited") || self.attention.as_ref().is_some_and(|a| a.kind != "usageLimit");
        if outranked {
            return None;
        }
        if let Some(stop) = self.limit_resume.as_ref().filter(|s| s.state != "released") {
            let waiting = stop.state == "waiting";
            let label = match (waiting, minutes_until(stop.resets_at.as_deref(), now)) {
                (false, _) => "Stopped by usage limit".into(),
                (true, None) => "Usage limit reached".into(),
                (true, Some(m)) if m <= 0 => "Usage limit, resetting now".into(),
                (true, Some(m)) => format!("Usage limit, resets in {}", span(m)),
            };
            return Some(Stop { label, waiting, held: true, offer: stop.switch_to.clone().filter(|o| !o.account.is_empty()), since: stop.refused_at.clone().unwrap_or_default() });
        }
        let limit = self.usage_limit.as_ref()?;
        let label = match minutes_until(limit.resets_at.as_deref(), now) {
            Some(m) if m <= 0 => return None,
            Some(m) => format!("Usage limit, resets in {}", span(m)),
            None => "Usage limit reached".into(),
        };
        Some(Stop { label, waiting: false, held: false, offer: None, since: limit.resets_at.clone().unwrap_or_default() })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub account: String,
    pub name: String,
    pub detail: Option<String>,
    pub full: bool,
    pub offered: bool,
}

pub fn targets(stop: &Stop, setting: &AccountSetting) -> Vec<Target> {
    let mut out = Vec::new();
    let room = |account: &str| setting.options.iter().find(|o| o.account == account).is_none_or(|o| o.room);
    if let Some(offer) = &stop.offer {
        out.push(Target { account: offer.account.clone(), name: offer.name(), detail: offer.reason.clone().filter(|r| !r.is_empty()), full: !room(&offer.account), offered: true });
    }
    let offered = stop.offer.as_ref().map(|o| o.account.as_str());
    let current = Some(setting.current.account.as_str()).filter(|a| !a.is_empty());
    for option in setting.options.iter().filter(|o| Some(o.account.as_str()) != current && Some(o.account.as_str()) != offered) {
        let name = if option.label.is_empty() { option.account.clone() } else { option.label.clone() };
        out.push(Target { account: option.account.clone(), name, detail: None, full: !option.room, offered: false });
    }
    out
}

impl Client {
    pub fn limit_switch(&self, session: &str, account: Option<&str>) -> Result<(), RespondError> {
        let mut payload = json!({"sessionId": session});
        if let Some(account) = account {
            payload["account"] = Value::String(account.into());
        }
        self.action("limit-switch", payload).map(drop).map_err(not_switched)
    }
}

pub(crate) fn not_switched(error: RespondError) -> RespondError {
    if error.code == "account_not_switched" { RespondError { maybe_delivered: false, ..error } } else { error }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn at(ts: &str) -> OffsetDateTime {
        parse_time(ts).unwrap()
    }

    fn session(extra: Value) -> Session {
        let mut base = json!({"id": "s1", "name": "s1"});
        base.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        crate::reply::parse(base).unwrap()
    }

    #[test]
    fn a_stop_the_computer_holds_reads_as_the_native_app_shows_it() {
        let now = at("2026-11-26T10:00:00Z");
        let waiting = session(json!({"limitResume": {"state": "waiting", "refusedAt": "2026-11-26T09:00:00Z", "resetsAt": "2026-11-26T12:30:00Z", "switchTo": {"account": "claude-b.json", "label": "b@example.com", "reason": "most room"}}}));
        let stop = waiting.limit(now).unwrap();
        assert_eq!(stop.label, "Usage limit, resets in 2h 30m");
        assert!(stop.waiting && stop.held);
        assert_eq!(stop.offer.as_ref().map(|o| (o.account.as_str(), o.name())), Some(("claude-b.json", "b@example.com".to_string())));
        let unlabeled = session(json!({"limitResume": {"state": "waiting", "switchTo": {"account": "claude-b.json"}}}));
        assert_eq!(unlabeled.limit(now).unwrap().offer.map(|o| o.name()).as_deref(), Some("claude-b.json"));
        let unknown = session(json!({"limitResume": {"state": "waiting"}}));
        assert_eq!(unknown.limit(now).unwrap().label, "Usage limit reached");
        assert_eq!(session(json!({"limitResume": {"state": "released"}})).limit(now), None);
    }

    #[test]
    fn a_limit_without_a_held_stop_offers_nothing_and_ends_at_its_reset() {
        let now = at("2026-11-26T10:00:00Z");
        let limited = session(json!({"usageLimit": {"resetsAt": "2026-11-26T10:20:00Z"}}));
        let stop = limited.limit(now).unwrap();
        assert_eq!((stop.label.as_str(), stop.held, stop.offer), ("Usage limit, resets in 20m", false, None));
        assert_eq!(limited.limit(at("2026-11-26T10:20:00Z")), None);
        assert_eq!(session(json!({"usageLimit": {}})).limit(now).unwrap().label, "Usage limit reached");
        assert_eq!(session(json!({})).limit(now), None);
    }

    #[test]
    fn a_limited_rows_summary_is_its_limit_not_the_attention_reason() {
        let x = session(json!({"attention": {"kind": "usageLimit", "reason": "Its account is out of usage"}, "limitResume": {"state": "waiting"}}));
        assert_eq!(x.summary(), "Usage limit reached");
        let lifted = session(json!({"attention": {"kind": "stopped", "reason": "API error"}, "usageLimit": {"resetsAt": "2020-01-01T00:00:00Z"}}));
        assert_eq!(lifted.summary(), "API error");
    }

    #[test]
    fn what_the_daemon_ranks_above_a_limit_hides_it() {
        let now = at("2026-11-26T10:00:00Z");
        let stop = json!({"state": "waiting", "resetsAt": "2026-11-26T12:00:00Z"});
        assert!(session(json!({"display": {"kind": "limited"}, "attention": {"kind": "usageLimit"}, "limitResume": stop})).limit(now).is_some());
        for display in ["working", "waiting", "unavailable"] {
            assert_eq!(session(json!({"display": {"kind": display}, "limitResume": stop})).limit(now), None, "{display}");
        }
        let asked = session(json!({"display": {"kind": "limited"}, "attention": {"kind": "ask", "reason": "Which branch?"}, "limitResume": stop}));
        assert_eq!((asked.limit(now), asked.summary()), (None, "Which branch?".to_string()));
    }

    #[test]
    fn a_stop_is_known_by_when_it_began() {
        let now = at("2026-11-26T10:00:00Z");
        let x = session(json!({"limitResume": {"state": "waiting", "refusedAt": "2026-11-26T09:00:00Z"}}));
        assert_eq!(x.limit(now).unwrap().since, "2026-11-26T09:00:00Z");
    }

    #[test]
    fn spans_read_like_the_status_bar() {
        assert_eq!([span(0), span(1), span(60), span(61), span(1440 + 90)], ["now", "1m", "1h", "1h 1m", "1d 1h"]);
    }

    fn setting(value: Value) -> AccountSetting {
        crate::reply::parse(value).unwrap()
    }

    #[test]
    fn the_daemons_pick_comes_first_and_the_current_account_is_left_out() {
        let offer = SwitchOffer { account: "b".into(), label: "b@example.com".into(), reason: Some("most room".into()) };
        let stop = Stop { label: String::new(), waiting: true, held: true, offer: Some(offer), since: String::new() };
        let proxy = setting(json!({"provider": "claude", "proxy": "forge", "current": {"account": "a", "label": "a@example.com", "source": "session"}, "options": [
            {"account": "a", "label": "a@example.com", "room": false},
            {"account": "b", "label": "b@example.com", "room": true},
            {"account": "c", "label": "c@example.com", "room": false},
            {"account": "d", "label": "", "room": true}
        ]}));
        let got = targets(&stop, &proxy);
        assert_eq!(got.iter().map(|t| (t.account.as_str(), t.name.as_str(), t.offered, t.full)).collect::<Vec<_>>(), [("b", "b@example.com", true, false), ("c", "c@example.com", false, true), ("d", "d", false, false)]);
        assert_eq!(got[0].detail.as_deref(), Some("most room"));
        let mut spent = proxy.clone();
        spent.options[1].room = false;
        assert!(targets(&stop, &spent)[0].full, "a suggested account that has run out can't be picked");
        let auto = setting(json!({"provider": "claude", "proxy": "forge", "current": {"source": "session"}, "options": [{"account": "a", "room": true}]}));
        assert_eq!(targets(&Stop { offer: None, ..stop }, &auto).iter().map(|t| t.account.as_str()).collect::<Vec<_>>(), ["a"], "a session the proxy routes lists every account");
    }
}
