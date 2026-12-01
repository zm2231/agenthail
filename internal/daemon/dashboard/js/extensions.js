import { $ } from "./dom.js";
import { responseError } from "./http.js";
import { toast } from "./feedback.js";
import { load } from "./dashboard-state.js";
import { selectSession } from "./session-selection.js";
import { SharedEventSource } from "./shared-stream.js";

const state = { selected: "", view: null, head: "", fullscreen: false, history: null, patches: new Map() };

async function readChanges(query) {
  const response = await fetch(`/api/v1/extensions/history?${new URLSearchParams(query)}`, { credentials: "same-origin" });
  if (!response.ok) throw await responseError(response);
  return (await response.json()).changes ?? [];
}

async function readExtensions() {
  const response = await fetch("/api/v1/extensions", { credentials: "same-origin" });
  if (!response.ok) throw await responseError(response);
  return response.json();
}

async function postExtensions(body) {
  const response = await fetch("/api/v1/extensions", {
    method: "POST",
    credentials: "same-origin",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(body),
  });
  if (!response.ok) throw await responseError(response);
  return response.json();
}

function element(tag, props = {}, children = []) {
  const node = document.createElement(tag);
  Object.assign(node, props);
  for (const child of children) node.append(child);
  return node;
}

// A rebuilt node loses a click aimed at the one it replaced, so each part is
// rebuilt only when what it shows changed.
function show(node, key, build) {
  if (node.dataset.shown === key) return;
  node.dataset.shown = key;
  node.replaceChildren(...build());
}

function button(text, onClick, className = "soft-button") {
  const node = element("button", { type: "button", className, textContent: text });
  node.addEventListener("click", onClick);
  return node;
}

function mountURL(mount, where = location) {
  return `${where.protocol}//${where.hostname}:${mount.port}${mount.entry}`;
}

function portOpens(target, where = location) {
  return target.port > 0 && (where.protocol !== "https:" || target.published);
}

const portWords = { open: "Open", failed: "Failed", "no port": "Not serving yet", "not on tailnet": "This computer only" };

function portState(target, where = location) {
  if (target.error) return "failed";
  if (!(target.port > 0)) return "no port";
  return portOpens(target, where) ? "open" : "not on tailnet";
}

function served(target, running, state, stateText, where) {
  const status = running ? portState(target, where) : state;
  return { status, statusText: running ? portWords[status] : stateText, src: status === "open" ? mountURL(target, where) : "" };
}

function launcherRows(view, where = location) {
  const rows = [];
  for (const ext of view?.extensions ?? []) {
    const own = [];
    if (ext.page) {
      own.push({ key: `page:${ext.id}`, ext, title: ext.app?.label || ext.name, detail: ext.description ?? "", badge: ext.badge ?? "", order: ext.app?.order ?? 0, ...served(ext.page, ext.state === "loaded", ext.state, ext.stateText, where) });
    }
    for (const mount of ext.mounts ?? []) {
      own.push({ key: `mount:${ext.id}/${mount.name}`, ext, title: mount.app?.label || mount.displayName, detail: ext.name, badge: mount.badge ?? "", order: mount.app?.order ?? 0, ...served(mount, mount.state === "serving", mount.state, mount.stateText, where) });
    }
    if (!own.length) own.push({ key: `ext:${ext.id}`, ext, title: ext.name, detail: ext.description ?? "", badge: ext.badge ?? "", order: ext.app?.order ?? 0, status: ext.state === "loaded" && failing(ext) ? "error" : ext.state, statusText: ext.stateText, src: "" });
    rows.push(...own);
  }
  return rows.sort((a, b) => a.order - b.order);
}

function statusClass(status) {
  if (status === "open" || status === "loaded") return "open";
  if (status === "pending") return "pending";
  if (status === "failed" || status === "error" || status === "invalid") return "dead";
  return "";
}

function problems(ext) {
  const lines = [];
  if (ext.error) lines.push(element("p", { className: "extension-error", textContent: ext.error }));
  if (ext.page?.error) lines.push(element("p", { className: "extension-error", textContent: `Page: ${ext.page.error}` }));
  const pending = [...(ext.pendingCapabilityWords ?? []), ...(ext.mounts ?? []).filter((mount) => mount.state === "pending").map((mount) => `${mount.displayName} (${mount.upstream})`)];
  if (pending.length) {
    lines.push(element("p", { className: "extension-notice-row" }, [element("span", { textContent: `Waits for your approval: ${pending.join(", ")}` }), button("Approve", () => act({ action: "approve", id: ext.id }))]));
  }
  for (const mount of ext.mounts ?? []) {
    if (mount.error) lines.push(element("p", { className: "extension-error", textContent: `${mount.displayName}: ${mount.error}` }));
    else if (mount.signin && !mount.key && mount.state === "serving") lines.push(element("p", { textContent: `${mount.displayName} signs in once you name its key: agenthail extensions key ${ext.id} ${mount.name} --key-file <path>` }));
  }
  for (const [name, job] of Object.entries(ext.jobs ?? {})) {
    if (job.lastError) lines.push(element("p", { className: "extension-error", textContent: `Job ${name} failed: ${job.lastError}` }));
  }
  if (ext.lastEventError) lines.push(element("p", { className: "extension-error", textContent: `Event handler failed: ${ext.lastEventError}` }));
  return lines;
}

function failing(ext) {
  return Boolean(ext.error || ext.page?.error || ext.lastEventError || (ext.mounts ?? []).some((mount) => mount.error) || Object.values(ext.jobs ?? {}).some((job) => job.lastError));
}

function hasProblem(ext) {
  return failing(ext) || Boolean(ext.pendingCapabilities?.length || (ext.mounts ?? []).some((mount) => mount.state === "pending"));
}

function renderRail(rows) {
  const view = state.view;
  const key = JSON.stringify([view && [view.host, view.hostError], rows.map((row) => [row.key, row.title, row.detail, row.badge, row.status, row.statusText, hasProblem(row.ext)]), state.selected]);
  show($("#extensions-list"), key, () => railItems(view, rows));
}

function railItems(view, rows) {
  if (!view) return [element("p", { className: "extensions-rail-note", textContent: "Reading extensions." })];
  const items = [];
  if (view.host !== "running") items.push(element("p", { className: "extensions-rail-note extension-error", textContent: hostProblem(view) }));
  if (!rows.length) items.push(element("p", { className: "extensions-rail-note", textContent: "No extensions yet. Each one is a folder in ~/.agenthail/extensions." }));
  for (const row of rows) {
    const marks = [element("span", { className: `status-pill ${statusClass(row.status)}`, textContent: row.statusText })];
    if (row.badge) marks.unshift(element("span", { className: "extension-badge", textContent: row.badge }));
    if (hasProblem(row.ext)) marks.unshift(element("span", { className: "extension-alert", title: "Needs attention", textContent: "!" }));
    const item = element("button", { type: "button", className: `extension-row${row.key === state.selected ? " active" : ""}` }, [
      element("span", { className: "extension-row-text" }, [element("strong", { textContent: row.title }), ...(row.detail ? [element("small", { textContent: row.detail })] : [])]),
      element("span", { className: "extension-row-marks" }, marks),
    ]);
    item.dataset.key = row.key;
    if (row.key === state.selected) item.setAttribute("aria-current", "page");
    item.addEventListener("click", () => {
      if (state.selected === row.key) return;
      state.selected = row.key;
      render();
    });
    items.push(item);
  }
  return items;
}

function hostProblem(view) {
  if (view.host === "off") return "Extensions are off on this computer.";
  if (view.hostError) return `The extension host can't run: ${view.hostError}`;
  return "The extension host isn't running.";
}

function problemsKey(ext) {
  return [ext.id, ext.error, ext.page?.error, ext.pendingCapabilityWords, (ext.mounts ?? []).map((mount) => [mount.name, mount.displayName, mount.upstream, mount.state, mount.error, mount.signin, mount.key]), Object.entries(ext.jobs ?? {}).map(([name, job]) => [name, job.lastError]), ext.lastEventError];
}

function renderStage(row) {
  const stage = $("#extensions-stage");
  const frame = $("#extensions-frame");
  stage.classList.toggle("fullscreen", state.fullscreen);
  stage.hidden = !row;
  const src = row?.src ?? "";
  if (frame.dataset.page !== src) {
    frame.dataset.page = src;
    frame.src = src || "about:blank";
  }
  frame.hidden = !src;
  if (!row) return;
  show($("#extensions-toolbar"), JSON.stringify([row.key, row.title, row.status, row.statusText, src, Boolean(state.history), state.fullscreen]), () => {
    const tools = [];
    if (src) tools.push(element("a", { className: "soft-button", href: src, target: "_blank", rel: "noopener", textContent: "Open in new tab" }));
    tools.push(button(state.history ? "Hide history" : "History", toggleHistory));
    if (src) tools.push(button(state.fullscreen ? "Exit fullscreen" : "Fullscreen", () => setFullscreen(!state.fullscreen)));
    return [
      element("div", { className: "extensions-toolbar-title" }, [element("h2", { textContent: row.title }), element("span", { className: `status-pill ${statusClass(row.status)}`, textContent: row.statusText })]),
      element("div", { className: "extensions-toolbar-actions" }, tools),
    ];
  });
  const quiet = src ? "" : emptyStage(row);
  const notices = $("#extensions-notices");
  show(notices, JSON.stringify([problemsKey(row.ext), quiet]), () => {
    const lines = problems(row.ext);
    if (quiet) lines.push(element("p", { className: "extension-quiet", textContent: quiet }));
    return lines;
  });
  notices.hidden = !notices.childElementCount;
  renderHistory();
}

function emptyStage(row) {
  if (row.key.startsWith("ext:")) return "This extension has no page. Its jobs and actions run in the background.";
  if (row.status === "not on tailnet") return "This page is not published on the tailnet yet; it opens from this machine.";
  if (row.status === "no port") return "This page isn't being served yet.";
  if (row.status === "pending") return "This page opens once you approve it.";
  return `This page can't open right now (${row.statusText}).`;
}

function setFullscreen(on) {
  state.fullscreen = on;
  render();
}

function toggleHistory() {
  const row = selectedRow();
  if (state.history || !row) {
    state.history = null;
    state.patches.clear();
    render();
    return;
  }
  state.history = { id: row.ext.id, changes: null };
  render();
  loadHistory();
}

async function loadHistory() {
  const history = state.history;
  if (!history) return;
  let changes;
  try {
    changes = await readChanges({ id: history.id, limit: 30 });
  } catch (error) {
    changes = error;
  }
  if (state.history?.id !== history.id) return;
  state.history.changes = changes;
  renderHistory();
}

async function togglePatch(rev) {
  if (state.patches.has(rev)) {
    state.patches.delete(rev);
  } else {
    let shown;
    try {
      const response = await fetch(`/api/v1/extensions/history/${encodeURIComponent(rev)}`, { credentials: "same-origin" });
      if (!response.ok) throw await responseError(response);
      shown = await response.json();
    } catch (error) {
      toast(error.message);
      return;
    }
    state.patches.set(rev, shown.patch + (shown.truncated ? "\n[cut: the change is larger than this view]" : ""));
  }
  renderHistory();
}

async function undoChange(rev) {
  try {
    const response = await fetch(`/api/v1/extensions/history/${encodeURIComponent(rev)}/undo`, {
      method: "POST",
      credentials: "same-origin",
    });
    if (!response.ok) throw await responseError(response);
  } catch (error) {
    toast(error.message);
  }
  await loadExtensions();
}

function renderHistory() {
  const drawer = $("#extensions-history");
  const history = state.history;
  drawer.hidden = !history;
  if (!history) return;
  const label = state.view?.extensions.find((ext) => ext.id === history.id)?.name ?? history.id;
  const changes = history.changes instanceof Error ? history.changes.message : history.changes?.map((change) => [change.rev, change.title, change.time, change.checks, change.root]);
  show(drawer, JSON.stringify([history.id, label, changes ?? null, [...state.patches.keys()]]), () => historyItems(history, label));
}

function historyItems(history, label) {
  const close = button("×", toggleHistory, "icon-button");
  close.setAttribute("aria-label", "Close history");
  const items = [element("header", {}, [element("h2", { textContent: `History of ${label}` }), close])];
  if (history.changes === null) items.push(element("p", { className: "extension-quiet", textContent: "Reading changes." }));
  else if (history.changes instanceof Error) items.push(element("p", { className: "extension-error", textContent: history.changes.message }));
  else if (!history.changes.length) items.push(element("p", { className: "extension-quiet", textContent: "No changes recorded yet." }));
  else {
    for (const change of history.changes) {
      const buttons = [button(state.patches.has(change.rev) ? "Hide" : "Show", () => togglePatch(change.rev))];
      if (!change.root) buttons.push(button("Undo", () => undoChange(change.rev)));
      const when = new Date(change.time).toLocaleString();
      const card = element("section", { className: "extension-change" }, [
        element("p", { className: "extension-change-title", textContent: change.title }),
        element("p", { className: "extension-quiet", textContent: [when, ...(change.checks ?? [])].join(" · ") }),
        element("div", { className: "extension-change-actions" }, buttons),
      ]);
      if (state.patches.has(change.rev)) card.append(element("pre", { className: "extension-change-patch", textContent: state.patches.get(change.rev) }));
      items.push(card);
    }
  }
  return items;
}

function selectedRow() {
  return launcherRows(state.view).find((row) => row.key === state.selected);
}

function fitStage() {
  const stage = $("#extensions-stage");
  const layout = stage?.closest(".extensions-layout");
  if (!layout || !stage.offsetParent || state.fullscreen) return;
  const gap = Number.parseFloat(getComputedStyle(layout).getPropertyValue("--pane-gap"));
  const bottom = Number.isFinite(gap) ? gap : 16;
  const pageTop = stage.getBoundingClientRect().top + window.scrollY;
  layout.style.setProperty("--extensions-fit", `${Math.floor(window.innerHeight - pageTop - bottom)}px`);
}

function render() {
  if (!$("#extensions-list")) return;
  const rows = launcherRows(state.view);
  if (!rows.some((row) => row.key === state.selected)) state.selected = (rows.find((row) => row.src) ?? rows[0])?.key ?? "";
  const row = rows.find((candidate) => candidate.key === state.selected);
  if (!row?.src) state.fullscreen = false;
  if (!row) state.history = null;
  else if (state.history && state.history.id !== row.ext.id) {
    state.history = { id: row.ext.id, changes: null };
    state.patches.clear();
    queueMicrotask(loadHistory);
  }
  renderRail(rows);
  renderStage(row);
  fitStage();
}

async function act(body) {
  try {
    state.view = await postExtensions(body);
  } catch (error) {
    state.view = { host: "unavailable", hostError: error.message, extensions: state.view?.extensions ?? [] };
  }
  render();
}

export async function loadExtensions() {
  const [view, head] = await Promise.allSettled([readExtensions(), readChanges({ limit: 1 })]);
  state.view = view.status === "fulfilled" ? view.value : { host: "unavailable", hostError: view.reason.message, extensions: [] };
  state.head = head.status === "fulfilled" ? (head.value[0]?.rev ?? "") : state.head;
  render();
  await loadHistory();
}

// The shared stream replays recent events when it connects, so a frame is
// reloaded only when the folder's newest change actually moved.
async function extensionsChanged(event) {
  if ($("#extensions-view")?.classList.contains("hidden")) return;
  let changed = [];
  try {
    changed = JSON.parse(event.data).data?.extensions ?? [];
  } catch {
    changed = [];
  }
  const before = state.head;
  await loadExtensions();
  if (!before || state.head === before) return;
  const frame = $("#extensions-frame");
  if (frame?.dataset.page && changed.includes(selectedRow()?.ext.id)) frame.src = frame.dataset.page;
}

async function build(form) {
  const submit = form.querySelector('button[type="submit"]');
  const values = Object.fromEntries(new FormData(form).entries());
  form.dataset.key ||= crypto.randomUUID();
  submit.disabled = true;
  try {
    const response = await fetch("/api/v1/extensions/build", {
      method: "POST",
      credentials: "same-origin",
      headers: { "content-type": "application/json", "Idempotency-Key": form.dataset.key },
      body: JSON.stringify(values),
    });
    if (!response.ok) throw await responseError(response);
    const created = await response.json();
    delete form.dataset.key;
    form.reset();
    $("#extensions-new-dialog").close();
    toast("The builder started. Its changes take effect as it makes them; undo any of them from the extension's History.");
    await load(true);
    if (created.session?.id) await selectSession(created.session.id, true);
  } catch (error) {
    toast(error.message);
  } finally {
    submit.disabled = false;
  }
}

export function bindExtensions() {
  new SharedEventSource().addEventListener("extension.changed", extensionsChanged);
  $("#extensions-reload")?.addEventListener("click", () => act({ action: "reload" }));
  $("#extensions-new")?.addEventListener("click", () => {
    $("#extensions-new-dialog").showModal();
    $("#extensions-build-message").focus();
  });
  $("#extensions-new-close")?.addEventListener("click", () => $("#extensions-new-dialog").close());
  $("#extensions-build")?.addEventListener("input", (event) => delete event.currentTarget.dataset.key);
  $("#extensions-build")?.addEventListener("submit", (event) => {
    event.preventDefault();
    build(event.currentTarget);
  });
  window.addEventListener("resize", fitStage);
  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && state.fullscreen && !$("#extensions-new-dialog")?.open) setFullscreen(false);
  });
}
