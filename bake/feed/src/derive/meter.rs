use time::OffsetDateTime;

use super::world::Meter;
use crate::catalog::parse_time;

#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub who: String,
    pub percent: f64,
    pub until: String,
}

fn span(minutes: i64) -> String {
    match minutes {
        0..=59 => format!("{minutes}m"),
        60..=1439 => format!("{}h {}m", minutes / 60, minutes % 60),
        _ => format!("{}d {}h", minutes / 1440, (minutes % 1440) / 60),
    }
}

fn ago(hours: i64) -> String {
    if hours >= 24 { format!("{}d", hours / 24) } else { format!("{}h", hours.max(1)) }
}

impl Meter {
    fn short_window(&self) -> Option<String> {
        let k = self.kind.as_str();
        let timed = k.len() > 1 && (k.ends_with('m') || k.ends_with('h')) && k[..k.len() - 1].chars().all(|c| c.is_ascii_digit());
        match k {
            "session" => Some("5h".into()),
            "" if !self.label.contains("week") => Some("5h".into()),
            _ if timed => Some(k.to_string()),
            _ => None,
        }
    }

    pub fn window(&self) -> String {
        if let Some(w) = self.short_window() {
            return w;
        }
        match self.scope.as_deref().map(str::trim).filter(|s| !s.is_empty() && self.kind == "weekly_scoped") {
            Some(scope) => format!("{scope} wk"),
            None => "wk".into(),
        }
    }

    pub fn who(&self) -> String {
        let owner = match &self.name {
            Some(n) if !n.is_empty() && n != "default" => n.clone(),
            _ => {
                let mut c = self.provider.chars();
                c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
            }
        };
        format!("{owner} {}", self.window())
    }

    pub fn until_text(&self, now: OffsetDateTime) -> String {
        if let Some(at) = self.as_of.as_deref().and_then(parse_time).filter(|_| self.aged) {
            return format!("read {} ago", ago((now - at).whole_hours()));
        }
        if let Some(at) = self.resets_at.as_deref().and_then(parse_time) {
            let left = (at - now).whole_seconds();
            return if left > 0 { span((left + 30) / 60) } else { String::new() };
        }
        if self.short_window().is_some() && self.percent.unwrap_or(0.0) == 0.0 { "not started".into() } else { String::new() }
    }

    pub fn current(&self, now: OffsetDateTime) -> bool {
        self.until.as_deref().and_then(parse_time).is_none_or(|end| now < end)
    }

    pub fn shown(&self, now: OffsetDateTime) -> Shown {
        Shown { who: self.who(), percent: self.percent.unwrap_or(0.0), until: self.until_text(now) }
    }
}

pub fn shown(meters: &[Meter], now: OffsetDateTime) -> Vec<Shown> {
    meters.iter().filter(|m| m.current(now)).map(|m| m.shown(now)).collect()
}

#[cfg(test)]
#[path = "meter_tests.rs"]
mod tests;
