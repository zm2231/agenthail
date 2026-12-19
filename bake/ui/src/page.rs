use std::cell::Cell;

use rune::{El, TextStyle};

pub struct Page {
    pub title: Option<El>,
    pub actions: Option<El>,
    pub body: El,
    pub detail: Option<El>,
}

impl Page {
    pub fn new(body: El) -> Page {
        Page { title: None, actions: None, body, detail: None }
    }

    pub fn title(mut self, title: El) -> Page {
        self.title = Some(title);
        self
    }

    pub fn actions(mut self, actions: El) -> Page {
        self.actions = Some(actions);
        self
    }

    pub fn detail(mut self, detail: Option<El>) -> Page {
        self.detail = detail;
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TypeScale {
    pub meta: TextStyle,
    pub meta_bold: TextStyle,
    pub body: TextStyle,
    pub body_bold: TextStyle,
    pub label: TextStyle,
    pub title: TextStyle,
    pub heading: TextStyle,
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
            meta: TextStyle::new(12.0, 450.0),
            meta_bold: TextStyle::new(12.0, 600.0),
            body: TextStyle::new(13.5, 420.0),
            body_bold: TextStyle::new(13.5, 600.0),
            label: TextStyle::new(10.5, 680.0),
            title: TextStyle::new(15.0, 650.0),
            heading: TextStyle::new(22.0, 680.0),
        },
        column_max: 780.0,
        centre_min: 640.0,
        settings_width: 600.0,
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
