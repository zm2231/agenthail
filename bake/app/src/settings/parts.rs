use feed::prefs::Failure;
use rune::{El, ScrollSpec, Tx, col, el, row, text};
use agenthail_ui::menu::Select;
use rune_kit::{Button, ButtonSkin, Kit, SegmentedControl, SelectAppearance, Switch};

use agenthail_ui::form;
use agenthail_ui::theme::{self, BODY, META, TITLE};
use super::{Prefs, toggle_select};
use crate::shell::beside;

const WORDS: f32 = 160.0;

pub fn gutter() -> f32 {
    match (form::touch(), form::compact()) {
        (false, _) => theme::space::S32,
        (true, true) => theme::space::S16,
        (true, false) => theme::space::S24,
    }
}

pub fn spread(row: El) -> El {
    if form::touch() { row.flex_wrap() } else { row }
}

pub fn told(words: El) -> El {
    if form::touch() { words.wrap_anywhere().min_w(0.0).shrink() } else { words }
}

pub fn wrapped(words: El) -> El {
    if form::touch() { words.wrap_anywhere() } else { words.wrap() }
}

pub fn lead(words: El) -> El {
    let words = words.grow(1.0).min_w(0.0);
    if form::touch() { words.flex_basis(WORDS) } else { words }
}

pub fn room() -> Option<f32> {
    let shape = form::shape();
    let shape = shape.fold.map_or(shape, |fold| crate::shell::narrow::half(shape, fold).1);
    let [_, right, _, left] = shape.safe;
    form::compact().then(|| shape.size.0 - left - right + form::beside_clock() - 2.0 * (gutter() + theme::space::S16))
}

pub fn segments(control: SegmentedControl, in_card: bool, k: &Kit) -> SegmentedControl {
    let Some(room) = room() else {
        return control.fit();
    };
    let held = control.width(Some(if in_card { room } else { room + 2.0 * theme::space::S16 }));
    let even = Kit { segments_fit_labels: false, ..k.clone() };
    if held.labels_fit(&even) { held.fit() } else { held }
}

pub fn page_room() -> f32 {
    let shape = form::shape();
    let [_, right, _, left] = shape.safe;
    match (form::touch(), room()) {
        (false, _) => f32::INFINITY,
        (_, Some(room)) => room,
        _ => {
            let whole = match shape.fold {
                Some(fold) if fold.across => shape.size.0 - right - left,
                Some(fold) => shape.size.0 - right - fold.to,
                None => shape.size.0 - right - left - super::touch::side_width(),
            };
            whole - 2.0 * (gutter() + theme::space::S16)
        }
    }
}

pub fn card_room(padding: f32) -> f32 {
    page_room() + 2.0 * (theme::space::S16 - padding)
}

pub fn field(width: f32) -> f32 {
    room().unwrap_or((width * form::text_scale()).min(page_room()))
}

pub fn here(words: &str) -> String {
    if !form::touch() {
        return words.to_string();
    }
    let name = crate::pairing::here();
    words.replace("this Mac", &name).replace("this computer", &name)
}

pub fn own() -> &'static str {
    if form::touch() { "phone" } else { "computer" }
}

pub fn column() -> f32 {
    if form::touch() { f32::INFINITY } else { agenthail_ui::page::metrics().settings_width }
}

pub fn scroll(page: El) -> El {
    scroll_as("settings-scroll", true, page)
}

pub fn scroll_as(key: &str, to_the_end: bool, page: El) -> El {
    let under = if to_the_end { under() } else { 0.0 };
    beside::scrolls_in::<Prefs>(key, None, scroller(), 0.0).child(col().w_full().px(gutter()).pt(24.0).pb(32.0 + under).child(page.w_full().max_w(column())))
}

pub fn button(label: impl Into<String>) -> Button {
    Button::new(label).skin_with(secondary)
}

pub fn secondary(s: ButtonSkin) -> ButtonSkin {
    skin(s, theme::ink())
}

pub fn danger(s: ButtonSkin) -> ButtonSkin {
    skin(s, theme::fail())
}

fn skin(s: ButtonSkin, ink: rune::Color) -> ButtonSkin {
    ButtonSkin { fill: theme::selected(), sheen: None, shadows: Vec::new(), ring: None, hover: theme::hover(), pressed: theme::selected(), ink, icon: ink, ..s }
}

pub fn page() -> El {
    col().gap(24.0)
}

pub struct Blocks {
    pub first: Option<El>,
    pub gap: f32,
    pub rest: Vec<El>,
}

impl Blocks {
    pub fn new(first: Option<El>, rest: Vec<El>) -> Blocks {
        Blocks { first, gap: theme::space::S24, rest }
    }

    pub fn under(mut self, note: Option<El>) -> Blocks {
        if let Some(note) = note {
            let gap = if form::beside_clock() > 0.0 { theme::space::S8 } else { theme::space::S24 };
            self.first = Some(col().w_full().gap(gap).child(note).children(self.first));
        }
        self
    }
}

impl From<El> for Blocks {
    fn from(page: El) -> Blocks {
        Blocks::new(None, vec![page.w_full()])
    }
}

pub fn led(title: &str, mut rows: Vec<El>, k: &Kit) -> Blocks {
    let rest = if form::beside_clock() > 0.0 && rows.len() > 1 { rows.split_off(1) } else { Vec::new() };
    let first = Some(section(title, rows, None, k));
    if rest.is_empty() { Blocks::new(first, Vec::new()) } else { Blocks { gap: theme::space::S8, ..Blocks::new(first, vec![section("", rest, None, k)]) } }
}

pub fn blocks(told: Option<El>, blocks: Blocks) -> El {
    let key = "settings-scroll";
    let Blocks { first, gap, rest } = blocks;
    let rest = (!rest.is_empty()).then(|| page().w_full().children(rest));
    if form::beside_clock() <= 0.0 {
        return scroll(col().gap(gap).children(first).children(rest));
    }
    let above = theme::space::S4;
    let head = beside::head(key, above, col().w_full().gap(theme::space::S4).children(told).children(first));
    let page = col().w_full().gap(gap).px(gutter()).pt(above).pb(32.0 + under()).child(head).children(rest);
    beside::scrolls_headed_in::<Prefs>(key, scroller(), 0.0).child(page)
}

fn scroller() -> El {
    col().w_full().grow(1.0).min_w(0.0).scroll(ScrollSpec { stick_bottom: false })
}

fn under() -> f32 {
    let above_the_crease = form::shape().fold.is_some_and(|fold| fold.across);
    if form::touch() && form::shape().keyboard == 0.0 && !above_the_crease { form::shape().safe[2] } else { 0.0 }
}

pub fn section(title: &str, rows: Vec<El>, footer: Option<String>, k: &Kit) -> El {
    let mut card = col().w_full().radius(theme::radius::CARD).fill(theme::raised());
    for (i, r) in rows.into_iter().enumerate() {
        if i > 0 {
            card = card.child(row().w_full().pl(16.0).child(el().w_full().h(1.0).fill(theme::line())));
        }
        card = card.child(r);
    }
    let mut out = col().w_full().gap(8.0);
    if !title.is_empty() {
        out = out.child(told(text(title.to_string()).font(k.text(TITLE)).color(theme::ink())));
    }
    out = out.child(card);
    if let Some(footer) = footer {
        out = out.child(wrapped(text(here(&footer)).font(k.text(META)).color(theme::ink2())));
    }
    out
}

pub fn line(label: &str, detail: Option<String>, control: El, k: &Kit) -> El {
    let mut words = lead(col().gap(2.0)).child(text(label.to_string()).font(k.text(BODY)).color(theme::ink()).wrap());
    if let Some(detail) = detail.filter(|d| !d.is_empty()) {
        words = words.child(wrapped(text(here(&detail)).font(k.text(META)).color(theme::ink2())));
    }
    beside(words, control)
}

pub fn beside(words: El, control: El) -> El {
    if form::touch() {
        return row().w_full().flex_wrap().gaps(0.0, 16.0).items_center().px(16.0).py(6.0).child(words.py(6.0)).child(control.max_w_full());
    }
    row().w_full().gap(16.0).items_center().px(16.0).py(12.0).child(words).child(control)
}

pub fn easy_to_tap(switch: El) -> El {
    if form::touch() { switch.min_w(form::TARGET).min_h(form::TARGET).justify_end() } else { switch }
}

pub fn fact(label: &str, value: String, k: &Kit) -> El {
    spread(row().w_full().gap(16.0).items_center().px(16.0).py(8.0)).child(text(label.to_string()).font(k.text(BODY)).color(theme::ink()).grow(1.0)).child(told(text(value).font(k.text(BODY)).color(theme::ink2())))
}

pub fn words(value: impl Into<String>, k: &Kit) -> El {
    row().w_full().px(16.0).py(12.0).child(wrapped(text(here(&value.into())).font(k.text(META)).color(theme::ink2())).grow(1.0))
}

pub fn problem(value: impl Into<String>, k: &Kit) -> El {
    row().w_full().px(16.0).py(12.0).child(wrapped(text(here(&value.into())).font(k.text(META)).color(theme::fail())).grow(1.0))
}

pub fn failure(s: &Prefs, f: &Failure, k: &Kit) -> El {
    let f = &super::explain(s, f);
    let color = match f.denied || f.uncertain {
        true if form::touch() => theme::ink2(),
        true => theme::you(),
        false => theme::fail(),
    };
    wrapped(text(here(&f.message)).font(k.text(META)).color(color))
}

pub fn reading(what: &str, k: &Kit) -> El {
    text(here(&format!("Reading {what}…"))).font(k.text(META)).color(theme::ink3())
}

pub fn switch(key: &str, label: &str, on: bool, disabled: bool, flip: impl Fn(&mut Prefs) + 'static, k: &Kit) -> El {
    easy_to_tap(Switch::new(on).label(label.to_string()).hide_label().disabled(disabled).on_toggle(flip).build(k).key(format!("settings-{key}")))
}

pub struct Picker<'a> {
    pub key: &'static str,
    pub label: &'a str,
    pub disabled: bool,
}

pub fn select(s: &Prefs, Picker { key, label, disabled }: Picker<'_>, choices: Vec<(String, String)>, current: &str, layer: &mut Vec<El>, choose: impl Fn(&mut Prefs, String) + Clone + 'static, k: &Kit) -> El {
    let labels: Vec<&str> = choices.iter().map(|(label, _)| label.as_str()).collect();
    let picked = choices.iter().find(|(_, value)| value == current).map(|(label, _)| label.as_str());
    let values = choices.clone();
    Select::new(key, &labels)
        .appearance(SelectAppearance::Field)
        .width(field(220.0))
        .current(picked)
        .placeholder("Choose…")
        .label(label.to_string())
        .disabled(disabled)
        .open(s.open_select == Some(key))
        .on_toggle(move |s: &mut Prefs| toggle_select(s, key))
        .on_close(|s: &mut Prefs| s.open_select = None)
        .on_choose(move |s: &mut Prefs, label: &str, _: &mut Tx| {
            s.open_select = None;
            if let Some((_, value)) = values.iter().find(|(l, _)| l == label) {
                choose(s, value.clone());
            }
        })
        .build(k, layer)
}
