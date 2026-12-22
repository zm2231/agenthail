use std::cell::Cell;
use std::time::Instant;

use feed::source::{Batch, Message};
use feed::wire::Event;

use agenthail_ui::nav::Route;

use super::*;

thread_local! {
    static VIEWS: Cell<u64> = const { Cell::new(0) };
    static POLL_TRUE: Cell<u64> = const { Cell::new(0) };
    static POLL_MS: Cell<f64> = const { Cell::new(0.0) };
}

fn counted_view(s: &App, cx: &mut rune::Cx<App>) -> rune::El {
    VIEWS.set(VIEWS.get() + 1);
    crate::ui::view(s, cx)
}

fn counted_poll(s: &mut App, t: f64, tx: &mut rune::Tx) -> bool {
    let at = Instant::now();
    let changed = crate::poll(s, t, tx);
    POLL_MS.set(POLL_MS.get() + at.elapsed().as_secs_f64() * 1e3);
    POLL_TRUE.set(POLL_TRUE.get() + changed as u64);
    changed
}

fn probe_runtime(app: App) -> Runtime<App> {
    let size = (1440.0, 900.0);
    let spec = AppSpec::<App> { poll: Some(counted_poll), on_key: Some(crate::on_key), fonts: rune_theme_opencode::FONTS, families: rune_theme_opencode::FAMILIES, ..AppSpec::new("Agenthail", size, crate::init, counted_view) };
    let mut rt = rune::App::new(spec).init(move || app).headless_runtime(size, Env { system_dark: true, scale: 1.0 });
    rt.frame(DT);
    rt.frame(DT);
    rt
}

const COLS: [&str; 10] = ["frame_ms", "view_ms", "commit_ms", "layout_ms", "text_ms", "paint_ms", "apply_ms", "view_runs", "poll_ms", "poll_true"];

fn step(rt: &mut Runtime<App>) -> [f64; 10] {
    let (v, p, t) = (VIEWS.get(), POLL_MS.get(), POLL_TRUE.get());
    let at = Instant::now();
    rt.frame(DT);
    let ms = at.elapsed().as_secs_f64() * 1e3;
    let ph = rune::take_frame_phases();
    [ms, ph[0], ph[1], ph[2], ph[3], ph[4], ph[5], (VIEWS.get() - v) as f64, POLL_MS.get() - p, (POLL_TRUE.get() - t) as f64]
}

fn med(v: &[f64]) -> f64 {
    let mut v = v.to_vec();
    v.sort_by(f64::total_cmp);
    if v.is_empty() { 0.0 } else { v[v.len() / 2] }
}

fn summary(rows: &[[f64; 10]]) -> String {
    let col = |i: usize| rows.iter().map(|r| r[i]).collect::<Vec<_>>();
    let mut out = format!("n={}", rows.len());
    for (i, name) in COLS.iter().enumerate() {
        let c = col(i);
        if i == 7 || i == 9 {
            out += &format!(" {name}_sum={:.0}", c.iter().sum::<f64>());
        } else {
            out += &format!(" {name}_med={:.3}", med(&c));
        }
    }
    out += &format!(" frame_ms_max={:.3} frame_ms_sum={:.1}", col(0).iter().cloned().fold(0.0, f64::max), col(0).iter().sum::<f64>());
    out
}

fn say(line: String) {
    use std::io::Write;
    let Some(path) = std::env::var_os("AGENTHAIL_PERF_OUT") else { return };
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path).unwrap();
    writeln!(f, "{line}").unwrap();
}

fn quiet(rt: &mut Runtime<App>) {
    for _ in 0..12 {
        rt.settle_all();
        rt.frame(DT);
    }
    rune::take_frame_phases();
}

fn bench(n: usize, mut f: impl FnMut()) -> f64 {
    let mut v = Vec::with_capacity(n);
    for _ in 0..n {
        let at = Instant::now();
        f();
        v.push(at.elapsed().as_secs_f64() * 1e6);
    }
    med(&v)
}

fn transition(rt: &mut Runtime<App>, name: &str, n: usize, a: &dyn Fn(&mut App), b: &dyn Fn(&mut App)) {
    quiet(rt);
    for (leg, which) in [("there", 0), ("back", 1)] {
        let (mut hand, mut first, mut after, mut after_views, mut after_ms, mut upd_views) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for i in 0..n * 2 {
            let go = if i % 2 == 0 { a } else { b };
            let v = VIEWS.get();
            let at = Instant::now();
            rt.update(|s, _| go(s));
            let took = at.elapsed().as_secs_f64() * 1e3;
            let ran = (VIEWS.get() - v) as f64;
            let one = step(rt);
            let rows: Vec<[f64; 10]> = (0..24).map(|_| step(rt)).collect();
            if i % 2 == which {
                hand.push(took);
                upd_views.push(ran);
                first.push(one);
                after_views.push(rows.iter().map(|r| r[7]).sum::<f64>());
                after_ms.push(rows.iter().map(|r| r[0]).sum::<f64>());
                after.extend(rows);
            }
            quiet(rt);
        }
        say(format!("TRANSITION {name} ({leg}): handler_ms_med={:.3} view_runs_in_update_med={:.0} | first frame: {} | next 24 frames: view_runs_med={:.0} total_ms_med={:.2} | per frame: {}", med(&hand), med(&upd_views), summary(&first), med(&after_views), med(&after_ms), summary(&after)));
    }
}

fn scroll(rt: &mut Runtime<App>, name: &str, key: &str) {
    quiet(rt);
    let Some(([x, y, w, h], _)) = rt.presented(key) else {
        say(format!("SCROLL {name}: {key} is not on screen"));
        return;
    };
    for dy in [-30.0f32, 30.0, -30.0] {
        let rows: Vec<[f64; 10]> = (0..60)
            .map(|_| {
                rt.wheel(x + w * 0.5, y + h * 0.5, dy);
                step(rt)
            })
            .collect();
        say(format!("SCROLL {name} dy={dy}: {}", summary(&rows)));
        quiet(rt);
    }
}

fn history(n: usize) -> Vec<Event> {
    let rows: Vec<serde_json::Value> = (0..n)
        .map(|i| {
            if i % 2 == 0 {
                json!({"id": format!("u{i}"), "kind": "message", "role": "user", "text": format!("Question {i}: please look at the export path and tell me what changed since the last run.")})
            } else {
                let body = "The export path now reads rows in **batches**. See `export.rs` and the notes:\n\n- rows are read once\n- the writer flushes at the end\n- errors are reported per row\n\n```rust\nfn export(rows: &[Row]) -> Result<()> {\n    for row in rows { write(row)?; }\n    Ok(())\n}\n```\n";
                json!({"id": format!("a{i}"), "kind": "message", "role": "assistant", "text": format!("Answer {i}.\n\n{body}")})
            }
        })
        .collect();
    let items: Vec<feed::Item> = serde_json::from_value(json!(rows)).unwrap();
    items.into_iter().map(Event::Upsert).collect()
}

#[test]
fn transitions() {
    let (Some(snap_path), Some(_)) = (std::env::var_os("AGENTHAIL_PERF_SNAPSHOT"), std::env::var_os("AGENTHAIL_PERF_OUT")) else { return };
    if !isolated("perf_probe::transitions") {
        return;
    }
    let text = std::fs::read_to_string(snap_path).unwrap();
    let snap: serde_json::Value = serde_json::from_str(&text).unwrap();
    let mut rows = snap["sessions"].as_array().cloned().unwrap_or_default();
    let scale: usize = std::env::var("AGENTHAIL_PERF_SCALE").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
    let base = rows.clone();
    for k in 1..scale {
        for r in &base {
            let mut r = r.clone();
            r["id"] = json!(format!("{}-x{k}", r["id"].as_str().unwrap_or_default()));
            if let Some(alias) = r["alias"].as_str().map(str::to_string) {
                r["alias"] = json!(format!("{alias}-x{k}"));
            }
            rows.push(r);
        }
    }
    let parse_sessions = |rows: &[serde_json::Value]| -> Vec<Session> { feed::reply::parse(serde_json::Value::Array(rows.to_vec())).unwrap() };
    let mut raw = json!({"projects": snap["projects"], "usage": [], "hosts": []});
    for key in ["updatedAt", "hostEpoch", "catalogSeq", "tileOrder", "rekeyed"] {
        if let Some(v) = snap.get(key) {
            raw[key] = v.clone();
        }
    }
    let mut recorded: Recorded = feed::reply::parse(raw).unwrap();
    recorded.sessions = parse_sessions(&rows);
    let mut by_project: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, r) in rows.iter().enumerate() {
        if r["open"] == json!(true) && r["status"] == json!("idle") {
            by_project.entry(r["project"]["id"].as_str().unwrap_or_default().to_string()).or_default().push(i);
        }
    }
    let (project, members) = by_project.into_iter().filter(|(k, _)| !k.is_empty()).max_by_key(|(_, v)| v.len()).unwrap();
    assert!(members.len() >= 2, "the busiest project has two idle open sessions");
    let id_of = |i: usize| rows[i]["id"].as_str().unwrap_or_default().to_string();
    let (a_ix, b_ix) = (members[0], members[1]);
    let (a, b) = (id_of(a_ix), id_of(b_ix));

    let dir = Dir::new("perf-probe");
    let mut app = crate::empty(Overview::recorded(recorded), false);
    app.sessions = app.ov.d.sessions.clone();
    app.now = app.ov.d.now;
    app.fixtures = Some(Fixtures { dir: dir.path(), streams: HashMap::new(), speed: 1.0 });
    app.status = "fixtures".into();
    let stream_a = streaming(&mut app, &a);
    let stream_b = streaming(&mut app, &b);
    let hidden: Vec<(String, feed::wake::Sender<Message>)> = (0..rows.len()).filter(|i| *i != a_ix && *i != b_ix).take(5).map(|i| {
        let id = id_of(i);
        let stream = streaming(&mut app, &id);
        (id, stream)
    }).collect();
    let mut rt = probe_runtime(app);
    let mut real = 0;
    let first = match std::env::var_os("AGENTHAIL_PERF_STREAM") {
        Some(path) => {
            let (mut sse, mut rebuild, mut events) = (feed::wire::Sse::default(), feed::wire::Rebuild::default(), Vec::new());
            for line in std::fs::read_to_string(path).unwrap().lines() {
                if line == ": live" {
                    break;
                }
                let Some(json) = sse.line(line) else { continue };
                let Ok(wire) = feed::reply::parse_str::<feed::wire::Wire>(&json) else { continue };
                if let feed::wire::Outcome::Events(_, more) = rebuild.apply(wire) {
                    events.extend(more);
                }
            }
            let keep: usize = std::env::var("AGENTHAIL_PERF_STREAM_KEEP").ok().and_then(|v| v.parse().ok()).unwrap_or(usize::MAX);
            let skip = events.len().saturating_sub(keep);
            let events: Vec<Event> = events.into_iter().skip(skip).collect();
            real = events.len();
            events
        }
        None => history(200),
    };
    stream_a.send(Message::Batch(Batch { seq: 1, events: first })).unwrap();
    stream_a.send(Message::CaughtUp).unwrap();
    stream_b.send(Message::Batch(Batch { seq: 1, events: history(40) })).unwrap();
    stream_b.send(Message::CaughtUp).unwrap();
    for (_, stream) in &hidden {
        stream.send(Message::Batch(Batch { seq: 1, events: history(40) })).unwrap();
        stream.send(Message::CaughtUp).unwrap();
    }
    quiet(&mut rt);
    say(format!("WORLD real-stream-events={real} pane-a-blocks={} scale={scale} sessions={} projects={} open={} busiest-project-idle-open={} needs={}", rt.state.panes.get(&a).map_or(0, |p| p.blocks.len()), rows.len(), snap["projects"].as_array().map_or(0, Vec::len), rows.iter().filter(|r| r["open"] == json!(true)).count(), members.len(), rt.state.ov.needs.len()));

    let mut lines = Vec::new();
    rt.update(|s, _| {
        lines.push(format!("BENCH rebuild(s) (world derive + needs): {:.1} us median of 100", bench(100, || {
            s.ov.live.touch();
            crate::rebuild(s);
        })));
        let last = s.sessions.last().map(|x| x.id.clone()).unwrap_or_default();
        lines.push(format!("BENCH session(s, last id): {:.3} us median of 5000", bench(5000, || {
            std::hint::black_box(crate::session(s, &last).is_some());
        })));
        s.ov.persist = true;
        lines.push(format!("BENCH over::layout::save(s) with nothing changed: {:.1} us median of 300", bench(300, || crate::over::layout::save(s))));
        s.ov.persist = false;
        let panes: Vec<(&str, &[feed::Item], Option<u64>)> = s.panes.iter().map(|(id, p)| (id.as_str(), p.transcript.items(), p.read_through.then_some(p.transcript.seq))).collect();
        let some = s.ov.live.keep("http://daemon", &panes).is_some();
        lines.push(format!("BENCH ov.live.keep() (built by kept::save): {:.1} us median of 100, returned Some={some}", bench(100, || {
            std::hint::black_box(s.ov.live.keep("http://daemon", &panes).is_some());
        })));
        lines.push(format!("BENCH ov.digests() after world_changed: {:.1} us median of 50", bench(50, || {
            s.ov.world_changed();
            std::hint::black_box(s.ov.digests().len());
        })));
    });
    lines.drain(..).for_each(say);
    quiet(&mut rt);

    let clock = rt.state.clock + DT;
    let mut drew = 0;
    let idle = bench(500, || {
        drew += rt.update_if(|s, tx| crate::poll(s, clock, tx)) as u32;
    });
    say(format!("BENCH poll with nothing to drain: {idle:.1} us median of 500, returned true {drew} times"));

    let key = project.clone();
    let (a1, b1) = (a.clone(), b.clone());
    let to_now = |s: &mut App| crate::over::nav::go(s, Route::Home);
    let to_sessions = |s: &mut App| crate::over::nav::go(s, Route::Sessions { filter: Default::default(), project: None });
    let to_project = move |s: &mut App| crate::over::nav::go(s, Route::Project { key: key.as_str().into(), view: agenthail_ui::nav::ProjectView::Overview });
    let to_a = move |s: &mut App| crate::over::nav::go(s, agenthail_ui::nav::Route::session(a1.clone()));
    let to_b = move |s: &mut App| crate::over::nav::go(s, agenthail_ui::nav::Route::session(b1.clone()));
    let screens: [(&str, &dyn Fn(&mut App)); 5] = [("Now", &to_now), ("Sessions", &to_sessions), ("Project", &to_project), ("Session(200 items)", &to_a), ("Session(40 items)", &to_b)];
    for (name, go) in screens {
        rt.update(|s, _| go(s));
        quiet(&mut rt);
        let rows: Vec<[f64; 10]> = (0..60)
            .map(|_| {
                rt.update(|_, _| {});
                step(&mut rt)
            })
            .collect();
        say(format!("REDRAW state change with nothing different, on {name}: {}", summary(&rows)));
        let rows: Vec<[f64; 10]> = (0..60).map(|_| step(&mut rt)).collect();
        say(format!("IDLE frames on {name}: {}", summary(&rows)));
    }

    transition(&mut rt, "Now <-> Project", 8, &to_now, &to_project);
    transition(&mut rt, "Now <-> Sessions", 8, &to_now, &to_sessions);
    transition(&mut rt, "Now <-> Session(200 items)", 8, &to_now, &to_a);
    transition(&mut rt, "Project <-> Session(40 items)", 8, &to_project, &to_b);
    transition(&mut rt, "Session(200) <-> Session(40) by select", 8, &to_a, &to_b);
    rt.update(|s, _| {
        to_now(s);
        to_project(s);
        to_a(s);
    });
    transition(&mut rt, "back <-> forward (Session(200) <-> Project)", 8, &|s| {
        crate::over::nav::back(s);
    }, &|s| {
        crate::over::nav::forward(s);
    });

    let at = snap["updatedAt"].as_str().unwrap_or_default().to_string();
    let epoch = snap["hostEpoch"].as_str().unwrap_or_default().to_string();
    let mut seq = snap["catalogSeq"].as_u64().unwrap_or(0);
    let variant = |ix: usize, status: &str| {
        let mut r = rows.clone();
        r[ix]["status"] = json!(status);
        parse_sessions(&r)
    };
    let (busy, idle_rows) = (variant(b_ix, "busy"), variant(b_ix, "idle"));
    for (name, go) in [("Session(200 items) screen, sidebar row of another session flips busy/idle", screens[3].1), ("Now", screens[0].1), ("Project", screens[2].1), ("Sessions", screens[1].1)] {
        rt.update(|s, _| go(s));
        quiet(&mut rt);
        let (mut first, mut after) = (Vec::new(), Vec::new());
        for i in 0..40 {
            seq += 1;
            send(&rt, Bg::Snapshot(at.clone(), epoch.clone(), seq, if i % 2 == 0 { busy.clone() } else { idle_rows.clone() }, Some(vec![b.clone()])));
            first.push(step(&mut rt));
            after.extend((0..8).map(|_| step(&mut rt)));
        }
        say(format!("UPSERT one background session changes, on {name}: frame that takes it: {} | 8 frames after, per frame: {}", summary(&first), summary(&after)));
        quiet(&mut rt);
    }
    rt.update(|s, _| to_a(s));
    quiet(&mut rt);
    let same: Vec<[f64; 10]> = (0..40)
        .map(|_| {
            seq += 1;
            send(&rt, Bg::Snapshot(at.clone(), epoch.clone(), seq, idle_rows.clone(), None));
            step(&mut rt)
        })
        .collect();
    say(format!("UPSERT snapshot identical to the last, on Session: {}", summary(&same)));
    let touched: Vec<[f64; 10]> = (0..40)
        .map(|_| {
            send(&rt, Bg::Touched(vec![a.clone()]));
            step(&mut rt)
        })
        .collect();
    say(format!("TOUCH an unchanged row for the open session, as the watcher now sends it: {}", summary(&touched)));
    let asked: Vec<[f64; 10]> = (0..40)
        .map(|_| {
            send(&rt, Bg::Requests(a.clone(), Vec::new(), Instant::now()));
            step(&mut rt)
        })
        .collect();
    say(format!("REQUESTS an empty requests read for the open session (nothing visible changes): {}", summary(&asked)));
    let item: Vec<[f64; 10]> = (0..40)
        .map(|_| {
            send(&rt, Bg::SessionsMoved);
            step(&mut rt)
        })
        .collect();
    say(format!("NEWS Bg::SessionsMoved with nothing listed: {}", summary(&item)));
    let round: Vec<[f64; 10]> = (0..40)
        .map(|_| {
            seq += 1;
            send(&rt, Bg::SendSettings("queue".into(), HashMap::new(), Vec::new()));
            send(&rt, Bg::DecisionsRev("r1".into()));
            send(&rt, Bg::LeadReplacements(Vec::new()));
            send(&rt, Bg::Snapshot(at.clone(), epoch.clone(), seq, idle_rows.clone(), Some(vec![a.clone()])));
            step(&mut rt)
        })
        .collect();
    say(format!("ROUND a catalog round that changes nothing, touching the open session: {}", summary(&round)));
    let wants: Vec<[f64; 10]> = (0..40)
        .map(|_| {
            send(&rt, Bg::Changed(feed::watch::Wants { session: Some(a.clone()), ..Default::default() }));
            step(&mut rt)
        })
        .collect();
    say(format!("EVENT a session event for the open session: {}", summary(&wants)));

    for (name, id, ix, stream) in [("Session(200 items)", &a, a_ix, &stream_a), ("Session(40 items)", &b, b_ix, &stream_b)] {
        rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session(id.clone())));
        seq += 1;
        send(&rt, Bg::Snapshot(at.clone(), epoch.clone(), seq, variant(ix, "busy"), Some(vec![id.clone()])));
        quiet(&mut rt);
        let rows: Vec<[f64; 10]> = (0..60).map(|_| step(&mut rt)).collect();
        say(format!("WORKING idle frames while the open session is busy, {name}: {}", summary(&rows)));
        let mut text = String::from("Here is what I found.\n\n");
        let mut out = Vec::new();
        for i in 0..240u64 {
            text.push_str("The export reads rows in batches ");
            if i % 12 == 11 {
                text.push_str("\n\n");
            }
            let items: Vec<feed::Item> = serde_json::from_value(json!([{"id": "live-1", "kind": "message", "role": "assistant", "text": text}])).unwrap();
            stream.send(Message::Batch(Batch { seq: 10 + i, events: items.into_iter().map(Event::Upsert).collect() })).unwrap();
            out.push(step(&mut rt));
        }
        say(format!("STREAM one growing reply, {name}, batches 1-60 (reply up to 2 KB): {}", summary(&out[..60])));
        say(format!("STREAM one growing reply, {name}, batches 181-240 (reply 6-8 KB): {}", summary(&out[180..])));
        if ix == a_ix {
            for turn in [100usize, 400] {
                let mut long = vec![json!({"id": format!("lu{turn}"), "kind": "message", "role": "user", "text": "Run the long job."})];
                for i in 0..turn {
                    long.push(json!({"id": format!("lc{turn}-{i}"), "kind": "toolCall", "title": "exec_command", "text": "{\"cmd\":\"ls -la src\"}"}));
                    long.push(json!({"id": format!("lr{turn}-{i}"), "kind": "toolResult", "text": "total 12\nmain.rs\nlib.rs\n"}));
                }
                let items: Vec<feed::Item> = serde_json::from_value(json!(long)).unwrap();
                let first = 1000 * turn as u64;
                stream.send(Message::Batch(Batch { seq: first, events: items.into_iter().map(Event::Upsert).collect() })).unwrap();
                quiet(&mut rt);
                let mut text = String::from("Done so far.\n\n");
                let out: Vec<[f64; 10]> = (0..60u64)
                    .map(|i| {
                        text.push_str("The export reads rows in batches ");
                        let items: Vec<feed::Item> = serde_json::from_value(json!([{"id": format!("long-{turn}"), "kind": "message", "role": "assistant", "text": text}])).unwrap();
                        stream.send(Message::Batch(Batch { seq: first + 1 + i, events: items.into_iter().map(Event::Upsert).collect() })).unwrap();
                        step(&mut rt)
                    })
                    .collect();
                say(format!("STREAM growing reply after {turn} tool calls in the same turn, {name}: {}", summary(&out)));
            }
        }
        seq += 1;
        send(&rt, Bg::Snapshot(at.clone(), epoch.clone(), seq, variant(ix, "idle"), Some(vec![id.clone()])));
        let rows: Vec<[f64; 10]> = (0..10).map(|_| step(&mut rt)).collect();
        say(format!("SETTLE the open session goes busy -> idle, {name}, 10 frames: {}", summary(&rows)));
        quiet(&mut rt);
    }

    rt.update(|s, _| to_a(s));
    quiet(&mut rt);
    let grow = |text: &mut String, id: &str| -> Vec<Event> {
        text.push_str("The export reads rows in batches ");
        let items: Vec<feed::Item> = serde_json::from_value(json!([{"id": id, "kind": "message", "role": "assistant", "text": text}])).unwrap();
        items.into_iter().map(Event::Upsert).collect()
    };
    let mut next = 900_000u64;
    for (name, open, others) in [("the open chat only", true, false), ("the open chat and 5 chats not shown", true, true), ("5 chats not shown only", false, true)] {
        let mut texts = vec![String::from("Working.\n\n"); hidden.len() + 1];
        let out: Vec<[f64; 10]> = (0..60)
            .map(|_| {
                next += 1;
                if open {
                    stream_a.send(Message::Batch(Batch { seq: next, events: grow(&mut texts[0], "vis") })).unwrap();
                }
                if others {
                    for (k, (_, stream)) in hidden.iter().enumerate() {
                        stream.send(Message::Batch(Batch { seq: next, events: grow(&mut texts[k + 1], "hid") })).unwrap();
                    }
                }
                step(&mut rt)
            })
            .collect();
        say(format!("HIDDEN streaming into {name}: {}", summary(&out)));
        quiet(&mut rt);
    }
    scroll(&mut rt, "transcript (200 items)", &format!("transcript-{a}"));
    scroll(&mut rt, "sidebar", "sidebar-scroll");
    rt.update(|s, _| to_sessions(s));
    scroll(&mut rt, "Sessions list", "sessions");
    rt.update(|s, _| to_now(s));
    scroll(&mut rt, "Now (now-a)", "now-a");
    scroll(&mut rt, "Now (now-b)", "now-b");
    rt.update(|s, _| to_project(s));
    scroll(&mut rt, "Project board", "board");

    let mut lines = Vec::new();
    rt.update(|s, _| {
        to_a(s);
        let w = crate::ui::window::open(s, &b);
        lines.push(format!("BENCH window::within(other window, no-op) = two enter() swaps: {:.3} us median of 5000", bench(5000, || crate::ui::window::within(s, w, |_| {}))));
        crate::ui::paste::set_composer(s, &"a draft of some length ".repeat(200));
        lines.push(format!("BENCH window::within with a 4.6 KB draft in the composer: {:.3} us median of 5000", bench(5000, || crate::ui::window::within(s, w, |_| {}))));
    });
    lines.drain(..).for_each(say);
    let mut lines = Vec::new();
    let same = parse_sessions(&rows);
    rt.update(|s, _| {
        let mut took = Vec::new();
        for _ in 0..20 {
            seq += 1;
            let list = same.clone();
            let t = Instant::now();
            std::hint::black_box(s.ov.live.take_sessions(&at, &epoch, seq, list));
            took.push(t.elapsed().as_secs_f64() * 1e6);
        }
        lines.push(format!("BENCH ov.live.take_sessions with an identical list: {:.1} us median of 20", med(&took)));
        lines.push(format!("BENCH drop of one cloned session list: {:.1} us median of 20", bench(20, || drop(std::hint::black_box(same.clone())))));
        lines.push(format!("BENCH one session list clone only: {:.1} us median of 20", bench(20, || std::mem::forget(std::hint::black_box(same.clone())))));
        lines.push(format!("BENCH session list == session list: {:.1} us median of 20", bench(20, || {
            std::hint::black_box(same == *s.sessions);
        })));
        lines.push(format!("BENCH fetch_tails(s): {:.1} us median of 20", bench(20, || crate::fetch_tails(s))));
        lines.push(format!("BENCH over::projects::catch_up(s): {:.1} us median of 20", bench(20, || crate::over::projects::catch_up(s))));
        lines.push(format!("BENCH kept::save(s): {:.1} us median of 20", bench(20, || crate::kept::save(s))));
    });
    lines.drain(..).for_each(say);
    say("DONE".into());
}
