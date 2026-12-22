use std::cell::Cell;

use rune::{El, TextStyle};

pub struct Page {
    pub title: Option<El>,
    pub actions: Option<El>,
    pub body: El,
    pub detail: Option<Detail>,
}

pub struct Detail {
    pub head: El,
    pub body: El,
}

impl Page {
    pub fn new(body: El) -> Page {
        Page { title: None, actions: None, body, detail: None }
    }

    pub fn title(mut self, title: El) -> Page {
        self.title = Some(title);
        self
    }

    pub fn actions(mut self, actions: impl Into<Option<El>>) -> Page {
        self.actions = actions.into();
        self
    }

    pub fn detail(mut self, detail: Option<Detail>) -> Page {
        self.detail = detail;
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TypeScale {
    pub caption: TextStyle,
    pub meta: TextStyle,
    pub body: TextStyle,
    pub body_strong: TextStyle,
    pub title: TextStyle,
    pub page: TextStyle,
    pub read: TextStyle,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub ty: TypeScale,
    pub column_max: f32,
    pub centre_min: f32,
    pub settings_width: f32,
}

impl Metrics {
    pub const DESKTOP: Metrics = Metrics {
        ty: TypeScale {
            caption: TextStyle::new(11.0, 500.0).lh(14.0),
            meta: TextStyle::new(12.0, 450.0).lh(16.0),
            body: TextStyle::new(13.5, 430.0).lh(19.0),
            body_strong: TextStyle::new(13.5, 600.0).lh(19.0),
            title: TextStyle::new(15.0, 620.0).lh(20.0),
            page: TextStyle::new(22.0, 650.0).lh(28.0).tracking(-0.22),
            read: TextStyle::new(14.5, 420.0).lh(22.0),
        },
        column_max: 780.0,
        centre_min: 640.0,
        settings_width: 560.0,
    };
}

thread_local! {
    static METRICS: Cell<Metrics> = const { Cell::new(Metrics::DESKTOP) };
}

pub fn set_metrics(m: Metrics) {
    METRICS.set(m);
}

pub fn metrics() -> Metrics {
    METRICS.get()
}
