use std::rc::Rc;

use rune::{El, Spring, Transition, Tx, TxHandler, col, el, icon, row, text};
use rune_kit::Kit;

use crate::form::{self, Fold, Shape, TARGET};
use crate::theme::{self, BODY, PAGE, space};

const SHADE: f32 = 0.45;
const RADIUS: f32 = 16.0;
const WIDEST: f32 = 520.0;

pub fn room(shape: Shape) -> [f32; 4] {
    let [top, right, bottom, left] = shape.safe;
    let keys = shape.keyboard;
    match shape.fold {
        Some(Fold { across: true, from, .. }) if keys > 0.0 => [top, right, keys.max(shape.size.1 - from), left],
        Some(Fold { across: true, to, .. }) => [to, right, bottom, left],
        Some(Fold { across: false, to, .. }) => [top, right, keys.max(bottom), to],
        None => [top + space::S24, right, keys.max(bottom), left],
    }
}

pub fn over(key: &str, title: &str, close: Option<&TxHandler>, body: El, k: &Kit) -> Vec<El> {
    sheet(key, title, close, None, body, k)
}

pub fn full(key: &str, title: &str, close: &TxHandler, top: El, body: El, k: &Kit) -> Vec<El> {
    sheet(key, title, Some(close), Some(top), body, k)
}

fn sheet(key: &str, title: &str, close: Option<&TxHandler>, fixed: Option<El>, body: El, k: &Kit) -> Vec<El> {
    let shape = form::shape();
    let [top, right, bottom, left] = room(shape);
    let shade = el().key(format!("{key}-shade")).pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).fill(rune::Color::BLACK.alpha(SHADE)).a11y_hidden();
    let x = |close: &TxHandler| row().key(format!("{key}-close")).size(TARGET, TARGET).shrink_by(0.0).center().radius(theme::radius::CONTROL).hover(theme::hover()).role("button").label("Close").on_press(close.clone()).child(icon(&rune_theme_opencode::icons::CLOSE, k.text_size(18.0)).color(theme::ink2()));
    let head = row().w_full().min_h(TARGET).pl(space::S16).pr(space::S4).py(space::S4).items_center().child(text(title.to_string()).font(k.text(PAGE)).color(theme::ink()).wrap().grow(1.0).min_w(0.0));
    let head = head.children(close.map(|c| if fixed.is_some() { x(c) } else { x(c).autofocus() }));
    let tall = fixed.is_some();
    let scroll = col().key(format!("{key}-body")).w_full().shrink().min_h(0.0).scroll(rune::ScrollSpec { stick_bottom: false }).child(body);
    let sheet = col()
        .key(key.to_string())
        .role("dialog")
        .label(title.to_string())
        .w_full()
        .max_w(WIDEST)
        .shrink()
        .min_h(0.0)
        .radius(RADIUS)
        .clip_soft(0.0)
        .fill(theme::raised())
        .border(1.0, theme::line())
        .pb(space::S8)
        .child(head)
        .children(fixed)
        .child(scroll);
    let sheet = if tall { sheet.h_full() } else { sheet };
    let sheet = match close {
        Some(close) => sheet.modal_handler(true, close.clone()),
        None => sheet.modal_trap(),
    };
    let spring = Spring::new(0.32, 0.0);
    let area = col()
        .key(format!("{key}-area"))
        .pin(Some(left + space::S8), Some(top), Some(right + space::S8), Some(bottom + space::S8))
        .items_center()
        .justify_end()
        .child(sheet)
        .transition(Transition::offset(0.0, space::S48))
        .transition_motion(spring, spring);
    vec![shade, area]
}

type Desktop = Box<dyn FnOnce(rune_kit::Dialog) -> rune_kit::Dialog>;

pub struct Dialog {
    key: String,
    title: String,
    description: Option<String>,
    open: bool,
    width: f32,
    close: Option<(TxHandler, Desktop)>,
    body: Vec<El>,
}

impl Dialog {
    pub fn new(key: impl Into<String>, title: impl Into<String>) -> Dialog {
        Dialog { key: key.into(), title: title.into(), description: None, open: false, width: WIDEST, close: None, body: Vec::new() }
    }

    pub fn description(mut self, about: impl Into<String>) -> Dialog {
        self.description = Some(about.into());
        self
    }

    pub fn open(mut self, open: bool) -> Dialog {
        self.open = open;
        self
    }

    pub fn width(mut self, width: f32) -> Dialog {
        self.width = width;
        self
    }

    pub fn on_close<S: 'static>(mut self, close: impl Fn(&mut S) + 'static) -> Dialog {
        let close = Rc::new(close);
        let tapped = close.clone();
        self.close = Some((TxHandler::new(move |s: &mut S, _: &mut Tx| tapped(s)), Box::new(move |dialog| dialog.on_close(move |s: &mut S| close(s)))));
        self
    }

    pub fn child(mut self, child: El) -> Dialog {
        self.body.push(child);
        self
    }

    pub fn build(self, k: &Kit, layer: &mut Vec<El>) {
        if form::touch() {
            if self.open {
                let about = self.description.filter(|d| !d.trim().is_empty()).map(|d| text(d).font(k.text(BODY)).color(theme::ink2()).wrap().px(space::S16).pb(space::S12));
                layer.extend(over(&self.key, &self.title, self.close.as_ref().map(|(tapped, _)| tapped), col().w_full().children(about).children(self.body), k));
            }
            return;
        }
        let mut dialog = rune_kit::Dialog::new(self.key, self.title).open(self.open).fit().width(self.width);
        if let Some(about) = self.description {
            dialog = dialog.description(about);
        }
        if let Some((_, close)) = self.close {
            dialog = close(dialog);
        }
        self.body.into_iter().fold(dialog, rune_kit::Dialog::child).build(k, layer);
    }
}
