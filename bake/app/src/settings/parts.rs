use feed::prefs::Failure;
use rune::{El, ScrollSpec, Tx, col, el, row, text};
use agenthail_ui::menu::Select;
use rune_kit::{Button, ButtonSkin, Kit, SelectAppearance, Switch};

use agenthail_ui::theme::{self, BODY, META, TITLE};
use super::{Prefs, toggle_select};

pub fn scroll(page: El) -> El {
    col().key("settings-scroll").w_full().grow(1.0).min_w(0.0).scroll(ScrollSpec { stick_bottom: false }).child(col().w_full().px(theme::space::S32).pt(24.0).pb(32.0).child(page.w_full().max_w(agenthail_ui::page::metrics().settings_width)))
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
        out = out.child(text(title.to_string()).font(k.text(TITLE)).color(theme::ink()));
    }
    out = out.child(card);
    if let Some(footer) = footer {
        out = out.child(text(footer).font(k.text(META)).color(theme::ink2()).wrap());
    }
    out
}

pub fn line(label: &str, detail: Option<String>, control: El, k: &Kit) -> El {
    let mut words = col().gap(2.0).grow(1.0).min_w(0.0).child(text(label.to_string()).font(k.text(BODY)).color(theme::ink()).wrap());
    if let Some(detail) = detail.filter(|d| !d.is_empty()) {
        words = words.child(text(detail).font(k.text(META)).color(theme::ink2()).wrap());
    }
    row().w_full().gap(16.0).items_center().px(16.0).py(12.0).child(words).child(control)
}

pub fn fact(label: &str, value: String, k: &Kit) -> El {
    row().w_full().gap(16.0).items_center().px(16.0).py(8.0).child(text(label.to_string()).font(k.text(BODY)).color(theme::ink()).grow(1.0)).child(text(value).font(k.text(BODY)).color(theme::ink2()))
}

pub fn words(value: impl Into<String>, k: &Kit) -> El {
    row().w_full().px(16.0).py(12.0).child(text(value.into()).font(k.text(META)).color(theme::ink2()).wrap().grow(1.0))
}

pub fn problem(value: impl Into<String>, k: &Kit) -> El {
    row().w_full().px(16.0).py(12.0).child(text(value.into()).font(k.text(META)).color(theme::fail()).wrap().grow(1.0))
}

pub fn failure(s: &Prefs, f: &Failure, k: &Kit) -> El {
    let f = &super::explain(s, f);
    let color = if f.denied || f.uncertain { theme::you() } else { theme::fail() };
    text(f.message.clone()).font(k.text(META)).color(color).wrap()
}

pub fn reading(what: &str, k: &Kit) -> El {
    text(format!("Reading {what}…")).font(k.text(META)).color(theme::ink3())
}

pub fn switch(key: &str, label: &str, on: bool, disabled: bool, flip: impl Fn(&mut Prefs) + 'static, k: &Kit) -> El {
    Switch::new(on).label(label.to_string()).hide_label().disabled(disabled).on_toggle(flip).build(k).key(format!("settings-{key}"))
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
        .width(220.0)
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
