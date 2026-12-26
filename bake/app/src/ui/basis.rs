use agenthail_ui::dialog::Dialog;
use feed::basis::{Basis, BasisView};
use feed::catalog::OpenRequest;

use super::*;
use crate::views::Key;

fn heading(label: &str, k: &Kit) -> El {
    text(label.to_string()).font(k.text(CAPTION)).color(ink2())
}

fn para(body: &str, k: &Kit) -> El {
    text(body.trim().to_string()).font(k.text(BODY)).color(theme::ink()).wrap()
}

fn note(body: String, k: &Kit) -> El {
    text(body).font(k.text(META)).color(ink3()).wrap()
}

fn anchor(request: &str, quote: &str, k: &Kit) -> El {
    let (request, quote) = (request.to_string(), quote.trim().chars().take(500).collect::<String>());
    row()
        .key(format!("basis-anchor-{}", quote.len()))
        .gap(4.0)
        .items_center()
        .px(6.0)
        .py(2.0)
        .radius(6.0)
        .hover(hover())
        .child(text("Comment on this".to_string()).font(k.text(META)).color(ink3()))
        .on_press(move |s: &mut App| {
            s.asks.quotes.insert(request.clone(), quote.clone());
        })
}

fn part(request: &str, title: &str, body: El, quote: &str, k: &Kit) -> El {
    col()
        .w_full()
        .gap(4.0)
        .child(row().w_full().gap(8.0).items_center().child(heading(title, k).grow(1.0).min_w(0.0)).child(anchor(request, quote, k)))
        .child(body)
}

fn bullets(items: &[String], k: &Kit) -> El {
    col().w_full().gap(3.0).children(items.iter().map(|i| text(format!("• {}", i.trim())).font(k.text(BODY)).color(theme::ink()).wrap()))
}

fn view_el(s: &App, request: &str, view: &BasisView, k: &Kit) -> El {
    let key = Key::on_card(s, &view.session_id, &view.name, view.version, request);
    let height = s.views.height(&key, 360);
    let live = if view.live { " · live" } else { "" };
    let title = view.shown_title().to_string();
    let pin = view.pin();
    let (request_id, chosen) = (request.to_string(), s.asks.comment_views.get(request) == Some(&pin));
    let on = row()
        .key(format!("basis-view-on-{}-{}", view.name, view.version))
        .px(6.0)
        .py(2.0)
        .radius(6.0)
        .hover(hover())
        .child(text(if chosen { "Commenting on this".to_string() } else { "Comment on this".to_string() }).font(k.text(META)).color(if chosen { theme::accent() } else { ink3() }))
        .on_press(move |s: &mut App| {
            if s.asks.comment_views.get(&request_id) == Some(&pin) {
                s.asks.comment_views.remove(&request_id);
            } else {
                s.asks.comment_views.insert(request_id.clone(), pin.clone());
            }
        });
    let big = (view.clone(), key.clone());
    let enlarged = s.asks.enlarged.as_ref().is_some_and(|(_, shown)| *shown == key);
    let enlarge = row()
        .key(format!("basis-view-enlarge-{}-{}", view.name, view.version))
        .px(6.0)
        .py(2.0)
        .radius(6.0)
        .hover(hover())
        .child(text("Enlarge".to_string()).font(k.text(META)).color(ink3()))
        .on_press(move |s: &mut App| s.asks.enlarged = Some(big.clone()));
    let shown = if enlarged {
        placeholder(&key, "Shown enlarged", k)
    } else if s.views.is_live(&key) || s.views.slot(&key).is_some() && !s.views.is_parked(&key) {
        // One in a panel that's closing keeps it as it slides away.
        crate::ui::panel::frame(s, &key, Some(height), k)
    } else if !s.views.is_parked(&key) {
        placeholder(&key, "Loading the view…", k)
    } else {
        let ask = key.clone();
        placeholder(&key, "Show the view", k).hover(hover()).on_press(move |s: &mut App| s.views.ask(&ask))
    };
    col()
        .key(format!("basis-view-{}-{}", view.name, view.version))
        .w_full()
        .gap(6.0)
        .child(row().w_full().gap(8.0).items_center().child(icon(&icons::VIEW, k.text_size(13.0)).color(ink3())).child(text(format!("{title} · version {}{live}", view.version)).font(k.text(CAPTION)).color(ink2()).truncate().grow(1.0).min_w(0.0)).children(s.views.is_live(&key).then_some(enlarge)).child(on))
        .child(shown)
}

fn placeholder(key: &Key, label: &str, k: &Kit) -> El {
    col()
        .key(format!("basis-view-parked-{}-{:?}", key.name, key.place))
        .w_full()
        .h(64.0)
        .items_center()
        .justify_center()
        .radius(10.0)
        .border(1.0, line())
        .child(text(label.to_string()).font(k.text(META)).color(ink3()))
}

pub(crate) fn enlarged_dialog(s: &App, layer: &mut Vec<El>, k: &Kit) {
    let Some((view, key)) = &s.asks.enlarged else { return };
    let body = if s.views.is_live(key) { crate::ui::panel::frame_on_top(s, key, Some(640.0), k) } else { placeholder(key, "This decision is no longer open", k) };
    Dialog::new("basis-view-enlarged", format!("{} · version {}", view.shown_title(), view.version))
        .description("The version this decision rests on.")
        .open(true)
        .width(960.0)
        .on_close(|s: &mut App| s.asks.enlarged = None)
        .child(col().w_full().px(16.0).pb(16.0).child(body))
        .build(k, layer);
}

fn intent_el(request: &str, basis: &Basis, k: &Kit) -> Vec<El> {
    let Some(intent) = &basis.intent else { return Vec::new() };
    let mut out = Vec::new();
    let said: Vec<String> = intent.words.iter().map(|w| w.text.clone()).chain(intent.clauses.iter().cloned()).collect();
    if !said.is_empty() {
        let quote = said.join(" ");
        out.push(part(request, "What you asked for", col().w_full().gap(3.0).px(10.0).py(6.0).radius(8.0).fill(agenthail_ui::theme::tone(0.04)).children(said.iter().map(|w| para(w, k))), &quote, k));
    }
    if !intent.preserves.is_empty() {
        out.push(part(request, "What must not change", bullets(&intent.preserves, k), &intent.preserves.join("; "), k));
    }
    if !intent.examples.is_empty() {
        let lines: Vec<String> = intent
            .examples
            .iter()
            .map(|e| {
                let mut line = e.text.clone();
                if !e.expected.is_empty() {
                    line.push_str(&format!(" → {}", e.expected));
                }
                for r in &e.readings {
                    line.push_str(&format!("; if {} then {}", r.reading, r.predicts));
                }
                if e.proposed {
                    line.push_str(" (proposed, not adopted)");
                }
                line
            })
            .collect();
        out.push(part(request, "Examples", bullets(&lines, k), &lines.join("; "), k));
    }
    out
}

fn scoping_el(request: &str, basis: &Basis, k: &Kit) -> Vec<El> {
    let mut out = Vec::new();
    if let Some(work) = basis.work.as_ref().filter(|w| !w.scope_missing.is_empty()) {
        out.push(text(format!("Scoping still misses: {}", work.scope_missing.join(", "))).font(k.text(META)).color(you()).wrap());
    }
    for (title, body) in basis.sections() {
        out.push(part(request, &title, para(&body, k), &body, k));
    }
    if let Some(work) = basis.work.as_ref().filter(|w| !w.assumptions.is_empty()) {
        let lines: Vec<String> = work
            .assumptions
            .iter()
            .map(|a| format!("{}{}: {} (check: {})", if a.status.is_empty() { "open" } else { &a.status }, if a.kill { ", worthless if false" } else { "" }, a.claim, a.check))
            .collect();
        out.push(part(request, "Assumptions", bullets(&lines, k), &lines.join("; "), k));
    }
    out
}

fn history_el(basis: &Basis, k: &Kit) -> Option<El> {
    let lines: Vec<String> = basis.revisions.iter().filter(|r| r.revision > 1).map(|r| format!("Revision {}: {}", r.revision, r.changed)).collect();
    (!lines.is_empty()).then(|| col().w_full().gap(4.0).child(heading("What changed", k)).child(bullets(&lines, k)))
}

fn comments_el(basis: &Basis, k: &Kit) -> Option<El> {
    if basis.comments.is_empty() {
        return None;
    }
    let lines: Vec<String> = basis
        .comments
        .iter()
        .map(|c| {
            let mut line = String::new();
            if c.resolved {
                line.push_str("answered · ");
            }
            if !c.quote.is_empty() {
                line.push_str(&format!("“{}” ", c.quote));
            }
            line.push_str(&c.text);
            if let Some(v) = &c.view {
                line.push_str(&format!(" (on {} v{})", v.name, v.version));
            }
            line
        })
        .collect();
    Some(col().w_full().gap(4.0).child(heading(&format!("Your comments · {} open", basis.open_comments()), k)).child(bullets(&lines, k)))
}

fn composer(s: &App, request: &OpenRequest, session: &str, busy: bool, k: &Kit) -> El {
    let id = super::answers::key(s, session, &request.id);
    let key = crate::over::inbox::comment_key(&id);
    let quote = s.asks.quotes.get(&id).cloned();
    let on_view = s.asks.comment_views.get(&id).map(|v| v.name.clone());
    let typed = s.typed.get(&key).is_some_and(|t| !t.text.trim().is_empty());
    let (session_id, request_id) = (session.to_string(), request.id.clone());
    // One that may be there already isn't sent again unasked, unless that can't post it twice.
    let again = super::answers::unsettled(s, session, &request.id).filter(|_| !busy);
    let send: Option<super::waiting::Submit> = (!busy && again != Some(false)).then(|| {
        let (session_id, request_id) = (session_id.clone(), request_id.clone());
        Box::new(move |s: &mut App, _: String| crate::over::inbox::comment(s, &session_id, &request_id)) as super::waiting::Submit
    });
    let button = Button::new(if again.is_some() { "Send again" } else { "Comment" }).variant(ButtonVariant::Neutral).build(k).key("basis-comment");
    let button = if busy || !typed { button.opacity(0.5) } else { button.on_press(move |s: &mut App| crate::over::inbox::comment_again(s, &session_id, &request_id)) };
    let mut c = col().w_full().gap(6.0).child(note("Comment on a part above, or write a general comment. An open comment holds the decision until the asker revises it. To dismiss it, write the reason here first.".into(), k));
    if let Some(q) = quote {
        let clear = id.clone();
        c = c.child(row().w_full().gap(8.0).items_center().child(text(format!("On: “{q}”")).font(k.text(META)).color(theme::accent()).truncate().grow(1.0).min_w(0.0)).child(text("Clear".to_string()).font(k.text(META)).color(ink3()).on_press(move |s: &mut App| {
            s.asks.quotes.remove(&clear);
        })));
    }
    if let Some(v) = on_view {
        c = c.child(note(format!("On the view {v}"), k));
    }
    let told = again.map(|once| if once { "This comment was sent, not confirmed. Sending it again can't post it twice." } else { "This comment was sent, not confirmed, so it may be there already. Sending it again can post it twice." });
    c = c.children(told.map(|t| note(t.into(), k).key("basis-comment-unsettled")));
    c.child(row().w_full().gap(8.0).items_center().child(col().grow(1.0).min_w(0.0).child(super::waiting::own_words(s, key, "Comment, or the reason you dismiss it", send, k))).child(button))
}

pub(crate) fn basis_el(s: &App, request: &OpenRequest, session: &str, busy: bool, k: &Kit) -> Option<El> {
    let basis = request.basis()?;
    let id = super::answers::key(s, session, &request.id);
    let id = id.as_str();
    let mut head = col()
        .w_full()
        .gap(4.0)
        .child(text(format!("{} · revision {}{}", basis.kind_label(), basis.revision, if basis.decider == "lead" { " · the lead decides" } else { "" })).font(k.text(CAPTION)).color(ink2()))
        ;
    let answered_below = request.questions.as_ref().is_some_and(|q| !q.is_empty());
    if !answered_below {
        head = head.child(text(basis.text.clone()).font(k.text(BODY_STRONG)).color(theme::ink()).wrap());
    }
    if !answered_below && !basis.recommendation.is_empty() {
        head = head.child(text(format!("Recommended: {}", basis.recommendation)).font(k.text(BODY)).color(theme::ink()).wrap());
    }
    let options: Vec<String> = basis.options.iter().map(|o| if o.does.is_empty() { o.label.clone() } else { format!("{}: {}", o.label, o.does) }).collect();
    if !answered_below && !options.is_empty() {
        head = head.child(bullets(&options, k));
    }
    if !basis.current {
        head = head.child(text(format!("This is revision {}; a newer one replaced it.", basis.revision)).font(k.text(META)).color(you()).wrap());
    }
    let body = col()
        .key(format!("basis-{}", request.id))
        .w_full()
        .gap(14.0)
        .child(head)
        .children(basis.views.iter().map(|v| view_el(s, id, v, k)))
        .children(intent_el(id, basis, k))
        .children(scoping_el(id, basis, k))
        .children(history_el(basis, k))
        .children(comments_el(basis, k))
        .child(composer(s, request, session, busy, k));
    Some(body)
}
