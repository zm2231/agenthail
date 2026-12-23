use super::*;

pub(super) fn agent_el(cx: &Cx, block: &str, entry: &AgentEntry, k: &Kit) -> El {
    use agenthail_ui::theme::{BODY_STRONG, hover, ink, ink2, ink3, line, raised};
    let incoming = entry.agent.is_incoming();
    let who = crate::ui::peers::who(cx.app, cx.session, &entry.agent);
    let expandable = entry.opens();
    let key = format!("agent:{}", entry.item.id);
    let expanded = expandable && cx.open.contains(&key);
    let body = expanded.then(|| text(entry.full_text()).font(k.text(META)).color(ink()).wrap().selectable(true));
    let said = if incoming { format!("From {}", who.shown) } else { format!("To {}", who.shown) };
    let mut head = row()
        .w_full()
        .gap(space::S8)
        .items_center()
        .child(icon(if incoming { &icons::CORNER } else { &icons::ARROW_RIGHT }, k.text_size(12.0)).color(ink3()))
        .child(text(said.clone()).font(k.text(rune::TextStyle { weight: BODY_STRONG.weight, ..META })).color(ink()).truncate().shrink().min_w(0.0))
        .children(who.computer.as_ref().map(|c| text(format!("on {c}")).font(k.text(META)).color(ink3()).truncate().shrink().min_w(0.0)));
    let summary = (!expanded).then(|| text(first_line(&entry.agent.summary, 400)).key(format!("agent-summary-{}", entry.item.id)).font(k.text(META)).color(ink2()).truncate().min_w(0.0));
    let (summary, below) = if form::touch() { (None, summary.map(El::w_full)) } else { (summary.map(|s| s.grow(1.0)), None) };
    head = head.children(summary);
    if form::touch() && !expanded {
        head = head.child(el().grow(1.0));
    }
    if entry.failed() {
        head = head.child(text("failed").font(k.text(META)).color(agenthail_ui::theme::fail()));
    }
    if expanded {
        head = head.child(el().grow(1.0)).child(text("Show less").font(k.text(META)).color(ink2()));
    } else if expandable && entry.long() {
        head = head.child(text("Show more").font(k.text(META)).color(ink2()));
    }
    if expandable {
        head = head.child(icon(if expanded { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT }, k.text_size(12.0)).color(ink3()));
    }
    if expanded {
        head = head.key(format!("agent-less-{}", entry.item.id)).on_press(toggle_in(key.clone(), block.to_string()));
    }
    let tools = expanded.then(|| body_tools_copying(cx, &entry.item, row().gap(space::S8).items_center(), entry.full_text(), k));
    let spoken = if incoming { format!("From {}", who.spoken()) } else { format!("To {}", who.spoken()) };
    let card = row()
        .key(format!("agent-{}", entry.item.id))
        .w_full()
        .gap(space::S12)
        .px(space::S12)
        .py(if expanded { space::S8 } else { 6.0 })
        .radius(radius::CARD)
        .fill(raised())
        .border(1.0, line())
        .label(format!("{spoken}: {}", first_line(&entry.agent.summary, 400)))
        .child(crate::ui::peers::badge(&who, k.text_size(if expanded { 22.0 } else { 18.0 })).key(format!("agent-badge-{}", entry.item.id)))
        .child(col().grow(1.0).min_w(0.0).gap(space::S2).child(head).children(below).children(body).children(tools));
    let card = if expanded { card.items_start() } else { card.items_center() };
    if expandable && !expanded { card.hover(hover()).on_press(toggle_in(key, block.to_string())) } else { card }
}
