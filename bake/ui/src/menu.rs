use std::rc::Rc;

use rune::{El, Icon, Tx, TxHandler, col, el, icon, row, text};
use rune_kit::{Kit, Placement, SelectAppearance};

use crate::dialog::over;
use crate::form::{self, TARGET};
use crate::icons;
use crate::theme::{self, BODY, META, space};

type Wire<T> = Box<dyn FnOnce(T) -> T>;

fn handler<S: 'static>(f: &Rc<impl Fn(&mut S, &mut Tx) + 'static>) -> TxHandler {
    let f = f.clone();
    TxHandler::new(move |s: &mut S, tx: &mut Tx| f(s, tx))
}

struct Sub {
    items: Vec<MenuItem>,
    open: bool,
    turn: Option<(TxHandler, Wire<rune_kit::MenuItem>)>,
}

pub struct MenuItem {
    key: Option<String>,
    label: String,
    glyph: Option<&'static Icon>,
    shortcut: Option<String>,
    note: Option<String>,
    danger: bool,
    checked: Option<bool>,
    disabled: bool,
    select: Option<(TxHandler, Wire<rune_kit::MenuItem>)>,
    sub: Option<Sub>,
}

impl MenuItem {
    pub fn new(label: impl Into<String>) -> MenuItem {
        MenuItem { key: None, label: label.into(), glyph: None, shortcut: None, note: None, danger: false, checked: None, disabled: false, select: None, sub: None }
    }

    pub fn key(mut self, key: impl Into<String>) -> MenuItem {
        self.key = Some(key.into());
        self
    }

    pub fn icon(mut self, glyph: &'static Icon) -> MenuItem {
        self.glyph = Some(glyph);
        self
    }

    pub fn shortcut(mut self, keys: impl Into<String>) -> MenuItem {
        self.shortcut = Some(keys.into());
        self
    }

    pub fn description(mut self, note: impl Into<String>) -> MenuItem {
        self.note = Some(note.into());
        self
    }

    pub fn danger(mut self, on: bool) -> MenuItem {
        self.danger = on;
        self
    }

    pub fn checked(mut self, on: bool) -> MenuItem {
        self.checked = Some(on);
        self
    }

    pub fn disabled(mut self, on: bool) -> MenuItem {
        self.disabled = on;
        self
    }

    pub fn on_select<S: 'static>(self, f: impl Fn(&mut S) + 'static) -> MenuItem {
        self.on_select_tx(move |s: &mut S, _: &mut Tx| f(s))
    }

    pub fn on_select_tx<S: 'static>(mut self, f: impl Fn(&mut S, &mut Tx) + 'static) -> MenuItem {
        let f = Rc::new(f);
        self.select = Some((handler(&f), Box::new(move |item| item.on_select_tx(move |s: &mut S, tx: &mut Tx| f(s, tx)))));
        self
    }

    pub fn submenu(mut self, items: Vec<MenuItem>, open: bool) -> MenuItem {
        self.sub = Some(Sub { items, open, turn: None });
        self
    }

    pub fn on_submenu<S: 'static>(mut self, f: impl Fn(&mut S, bool) + 'static) -> MenuItem {
        if let Some(sub) = &mut self.sub {
            let (f, open) = (Rc::new(f), sub.open);
            let turned = f.clone();
            sub.turn = Some((TxHandler::new(move |s: &mut S, _: &mut Tx| turned(s, !open)), Box::new(move |item| item.on_submenu(move |s: &mut S, open| f(s, open)))));
        }
        self
    }

    fn window(self) -> rune_kit::MenuItem {
        let mut item = rune_kit::MenuItem::new(self.label).danger(self.danger).disabled(self.disabled);
        if let Some(key) = self.key {
            item = item.key(key);
        }
        if let Some(glyph) = self.glyph {
            item = item.icon(glyph);
        }
        if let Some(keys) = self.shortcut {
            item = item.shortcut(keys);
        }
        if let Some(note) = self.note {
            item = item.description(note);
        }
        if let Some(on) = self.checked {
            item = item.checked(on);
        }
        if let Some((_, wire)) = self.select {
            item = wire(item);
        }
        if let Some(sub) = self.sub {
            item = item.submenu(sub.items.into_iter().map(|i| rune_kit::MenuEntry::item(i.window())).collect(), sub.open);
            if let Some((_, wire)) = sub.turn {
                item = wire(item);
            }
        }
        item
    }

    fn rows(self, key: String, inset: f32, k: &Kit) -> Vec<El> {
        let ink = if self.danger { theme::fail() } else { theme::ink() };
        let words = col().grow(1.0).min_w(0.0).py(space::S8).child(text(self.label.clone()).font(k.text(BODY)).color(ink).wrap()).children(self.note.map(|n| text(n).font(k.text(META)).color(theme::ink3()).wrap()));
        let mark = |glyph| icon(glyph, k.text_size(14.0)).color(theme::ink2());
        let (press, end, below) = match self.sub {
            Some(sub) => {
                let below = if sub.open { sub.items.into_iter().enumerate().flat_map(|(i, item)| item.rows(format!("{key}-{i}"), inset + space::S24, k)).collect() } else { Vec::new() };
                (sub.turn.map(|(turn, _)| turn), Some(mark(if sub.open { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT })), below)
            }
            None => (self.select.map(|(select, _)| select), self.checked.unwrap_or_default().then(|| mark(&icons::CHECK)), Vec::new()),
        };
        let mut line = row()
            .key(self.key.unwrap_or(key))
            .w_full()
            .min_h(TARGET)
            .pl(space::S16 + inset)
            .pr(space::S16)
            .gap(space::S12)
            .items_center()
            .role("button")
            .label(self.label)
            .children(self.glyph.map(|glyph| icon(glyph, k.text_size(16.0)).color(if self.danger { theme::fail() } else { theme::ink2() }).shrink_by(0.0)))
            .child(words)
            .children(end.map(|e| e.shrink_by(0.0)));
        if let Some(on) = self.checked {
            line = line.a11y_selected(on);
        }
        line = match press.filter(|_| !self.disabled) {
            Some(press) => line.hover(theme::hover()).on_press(press),
            None => line.disabled(true).layer_opacity(0.45),
        };
        std::iter::once(line).chain(below).collect()
    }
}

enum Entry {
    Item(MenuItem),
    Separator,
    Label(String),
}

pub struct Menu {
    key: String,
    title: Option<String>,
    open: bool,
    min_width: Option<f32>,
    placement: Option<Placement>,
    at: Option<(f32, f32)>,
    close: Option<(TxHandler, Wire<rune_kit::Menu>)>,
    entries: Vec<Entry>,
}

impl Menu {
    pub fn new(key: impl Into<String>) -> Menu {
        Menu { key: key.into(), title: None, open: false, min_width: None, placement: None, at: None, close: None, entries: Vec::new() }
    }

    pub fn title(mut self, title: impl Into<String>) -> Menu {
        self.title = Some(title.into());
        self
    }

    pub fn open(mut self, open: bool) -> Menu {
        self.open = open;
        self
    }

    pub fn min_width(mut self, width: f32) -> Menu {
        self.min_width = Some(width);
        self
    }

    pub fn placement(mut self, placement: Placement) -> Menu {
        self.placement = Some(placement);
        self
    }

    pub fn at(mut self, x: f32, y: f32) -> Menu {
        self.at = Some((x, y));
        self
    }

    pub fn on_close<S: 'static>(mut self, f: impl Fn(&mut S) + 'static) -> Menu {
        let f = Rc::new(f);
        let tapped = f.clone();
        self.close = Some((TxHandler::new(move |s: &mut S, _: &mut Tx| tapped(s)), Box::new(move |menu| menu.on_close(move |s: &mut S| f(s)))));
        self
    }

    pub fn group_label(mut self, label: impl Into<String>) -> Menu {
        self.entries.push(Entry::Label(label.into()));
        self
    }

    pub fn separator(mut self) -> Menu {
        self.entries.push(Entry::Separator);
        self
    }

    pub fn item(mut self, item: MenuItem) -> Menu {
        self.entries.push(Entry::Item(item));
        self
    }

    pub fn build(self, k: &Kit, layer: &mut Vec<El>) {
        if form::touch() {
            if self.open {
                layer.extend(self.sheet(k));
            }
            return;
        }
        let mut menu = rune_kit::Menu::new(self.key).open(self.open);
        if let Some(width) = self.min_width {
            menu = menu.min_width(width);
        }
        if let Some(placement) = self.placement {
            menu = menu.placement(placement);
        }
        if let Some((x, y)) = self.at {
            menu = menu.at(x, y);
        }
        if let Some((_, wire)) = self.close {
            menu = wire(menu);
        }
        for entry in self.entries {
            menu = match entry {
                Entry::Item(item) => menu.item(item.window()),
                Entry::Separator => menu.separator(),
                Entry::Label(label) => menu.group_label(label),
            };
        }
        let _ = menu.build(k, layer);
    }

    fn sheet(mut self, k: &Kit) -> Vec<El> {
        let title = match (self.title.take(), self.entries.first()) {
            (Some(title), _) => title,
            (None, Some(Entry::Label(label))) => {
                let label = label.clone();
                self.entries.remove(0);
                label
            }
            (None, _) => "Actions".into(),
        };
        let mut body = col().w_full();
        for (i, entry) in self.entries.into_iter().enumerate() {
            body = match entry {
                Entry::Item(item) => body.children(item.rows(format!("{}-{i}", self.key), 0.0, k)),
                Entry::Separator => body.child(el().key(format!("line-{i}")).w_full().h(1.0).my(space::S4).fill(theme::line()).a11y_hidden()),
                Entry::Label(label) => body.child(text(label).key(format!("label-{i}")).font(k.text(META)).color(theme::ink3()).px(space::S16).pt(space::S8).pb(space::S4)),
            };
        }
        over(&format!("{}-sheet", self.key), &title, self.close.as_ref().map(|(close, _)| close), body, k)
    }
}

fn reads(field: El, whole: Option<String>) -> El {
    match whole {
        Some(whole) => field.a11y_value(whole),
        None => field,
    }
}

type Choose = Rc<dyn Fn(String) -> TxHandler>;

pub struct Select {
    key: String,
    title: Option<String>,
    /// What each is known by, and what it says.
    options: Vec<(String, String)>,
    current: Option<String>,
    closed_as: bool,
    open: bool,
    field: rune_kit::Select,
    close: Option<TxHandler>,
    choose: Option<Choose>,
}

impl Select {
    pub fn new<T: AsRef<str>>(key: impl Into<String>, options: &[T]) -> Select {
        let key = key.into();
        let field = rune_kit::Select::new(key.clone(), options);
        Select::made(key, field, options.iter().map(|o| (o.as_ref().to_string(), o.as_ref().to_string())).collect())
    }

    /// Options that may say the same. `current` and `on_choose` go by what each is known by, which comes first.
    pub fn known(key: impl Into<String>, options: Vec<(String, String)>) -> Select {
        let key = key.into();
        let field = rune_kit::Select::options(key.clone(), options.iter().map(|(id, label)| rune_kit::SelectOption::new(id.clone(), label.clone())));
        Select::made(key, field, options)
    }

    fn made(key: String, field: rune_kit::Select, options: Vec<(String, String)>) -> Select {
        Select { field, options, key, title: None, current: None, closed_as: false, open: false, close: None, choose: None }
    }

    fn field(mut self, change: impl FnOnce(rune_kit::Select) -> rune_kit::Select) -> Select {
        self.field = change(self.field);
        self
    }

    pub fn title(mut self, title: impl Into<String>) -> Select {
        self.title = Some(title.into());
        self
    }

    pub fn appearance(self, appearance: SelectAppearance) -> Select {
        self.field(|f| f.appearance(appearance))
    }

    pub fn width(self, width: f32) -> Select {
        self.field(|f| f.width(width))
    }

    pub fn placeholder(self, words: &str) -> Select {
        self.field(|f| f.placeholder(words))
    }

    pub fn label(mut self, label: String) -> Select {
        self.title.get_or_insert_with(|| label.clone());
        self.field(|f| f.label(label))
    }

    pub fn disabled(self, on: bool) -> Select {
        self.field(|f| f.disabled(on))
    }

    pub fn current(mut self, current: Option<&str>) -> Select {
        self.current = current.map(String::from);
        self.field(|f| f.current(current))
    }

    pub fn closed_as(mut self, words: Option<&str>) -> Select {
        self.closed_as = words.is_some();
        self.field(|f| f.current_label(words))
    }

    pub fn open(mut self, open: bool) -> Select {
        self.open = open;
        self.field(|f| f.open(open))
    }

    pub fn on_toggle<S: 'static>(self, f: impl Fn(&mut S) + 'static) -> Select {
        self.field(|field| field.on_toggle(f))
    }

    pub fn on_close<S: 'static>(mut self, f: impl Fn(&mut S) + 'static) -> Select {
        let f = Rc::new(f);
        let tapped = f.clone();
        self.close = Some(TxHandler::new(move |s: &mut S, _: &mut Tx| tapped(s)));
        self.field(|field| field.on_close(move |s: &mut S| f(s)))
    }

    pub fn on_choose<S: 'static>(mut self, f: impl Fn(&mut S, &str, &mut Tx) + 'static) -> Select {
        let f = Rc::new(f);
        let tapped = f.clone();
        self.choose = Some(Rc::new(move |value: String| {
            let f = tapped.clone();
            TxHandler::new(move |s: &mut S, tx: &mut Tx| f(s, &value, tx))
        }));
        self.field(|field| field.on_choose(move |s: &mut S, value: &str, tx: &mut Tx| f(s, value, tx)))
    }

    pub fn build(self, k: &Kit, layer: &mut Vec<El>) -> El {
        let whole = self.current.clone().filter(|_| self.closed_as);
        if !form::touch() {
            let field = self.field.build(k, layer);
            return reads(field, whole);
        }
        if self.open {
            let rows = self.options.iter().enumerate().flat_map(|(i, (id, option))| {
                let mut item = MenuItem::new(option.clone()).checked(self.current.as_ref() == Some(id));
                item.select = self.choose.as_ref().map(|choose| (choose(id.clone()), Box::new(|item| item) as Wire<rune_kit::MenuItem>));
                item.rows(format!("{}-{i}", self.key), 0.0, k)
            });
            let body = col().w_full().children(rows);
            layer.extend(over(&format!("{}-sheet", self.key), self.title.as_deref().unwrap_or("Choose"), self.close.as_ref(), body, k));
        }
        reads(self.field.trigger(k).min_h(TARGET), whole)
    }
}
