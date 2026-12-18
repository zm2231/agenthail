import { app } from "./state.js";
import { $ } from "./dom.js";
import { escape, timeAgo } from "./format.js";
import { displayName } from "./session-labels.js";
import { postAction } from "./actions.js";
import { toast } from "./feedback.js";
import { answeredMark as mark, decisionGroups, decisionKey, recommended, shownDecisions } from "./decisions.js";

export { recommended, shownDecisions };
import { inboxStops } from "./inbox-stops.js";
import { renderQuestionCard } from "./question-pager.js";
import { bindQuestionPager } from "./question-pager-events.js";
import { renderReviewBatch, sendReview } from "./review-card.js";
import { decisionOf, openComments, renderDecisionBasis, renderDecisionComposer } from "./decision-basis.js";

export const decisionCard = { question: "decision-question", respond: "decision-respond" };

export function acceptsRecommended(event) {
  return event.key === "Enter" && event.shiftKey && !event.metaKey && !event.ctrlKey && !event.altKey;
}

export function currentStops() {
  return inboxStops({ replacements: app.state.leadReplacements || [], decisions: shownDecisions() });
}

export function selectedDecision() {
  const decisions = shownDecisions();
  return decisions.find((item) => decisionKey(item) === app.decisionSelected) || decisions[0] || null;
}

function nameOf(id) {
  const session = (app.state.sessions || []).find((item) => item.id === id);
  return session ? displayName(session) : id;
}

function projectName(item) {
  return item.projectName || (app.state.projects || []).find((entry) => entry.id === item.projectId)?.displayName || "";
}

function titleOf(item) {
  return item.kind === "review" ? projectName(item) || "Reviews" : nameOf(item.sessionId);
}

function summary(item) {
  const requests = item.requests || [];
  if (requests.length < 2) return item.reason;
  return requests.every((request) => request.kind === "question" || request.kind === "ask") ? `${requests.length} questions` : `${requests.length} requests`;
}

export function renderDecisionList() {
  const decisions = shownDecisions();
  const selected = selectedDecision();
  const row = (item) => `<button class="session${selected && decisionKey(item) === decisionKey(selected) ? " active" : ""}" type="button" data-decision-select="${escape(decisionKey(item))}"><div class="session-name"><span>${escape(titleOf(item))}</span></div><div class="session-detail"><span>${escape(summary(item))}</span>${item.holdsUp?.length ? `<span class="decision-holds">Holds up ${item.holdsUp.length}</span>` : ""}</div></button>`;
  const groups = decisionGroups.map(([key, title]) => {
    const items = decisions.filter((item) => item.group === key);
    return items.length ? `<div class="filter-summary">${escape(title)} · ${items.length}</div>${items.map(row).join("")}` : "";
  }).join("");
  const inbox = app.decisions || { unreachable: [], outdated: [] };
  const notes = [
    ...(inbox.unreachable || []).map((name) => `<p class="decision-note">${escape(name)} isn't answering. Its decisions aren't shown.</p>`),
    ...(inbox.outdated || []).map((name) => `<p class="decision-note">Update Agenthail on ${escape(name)} to see its decisions here.</p>`),
  ].join("");
  const body = groups + notes;
  return body || `<div class="empty-state compact"><p>${app.decisions ? "Nothing needs you." : "Looking for decisions."}</p></div>`;
}

function renderApproval(item, request) {
  const title = request.title || `Claude wants to use ${request.tool}`;
  const input = request.input && Object.keys(request.input).length ? `<pre>${escape(JSON.stringify(request.input, null, 2))}</pre>` : "";
  const detail = [request.description, request.reason, request.blockedPath && `Path: ${request.blockedPath}`].filter(Boolean).map((line) => `<p>${escape(line)}</p>`).join("");
  const button = (choice, label, kind) => `<button class="${kind}" type="button" data-decision-respond="${choice}" data-request-id="${escape(request.id)}">${label}</button>`;
  return `<div class="request-card"><h3>${escape(title)}</h3>${detail}${input}<div class="request-actions">${request.noAllow ? "" : button("allow", "Allow", "primary-button")}${request.alwaysAllow && !request.noAllow ? button("always", "Always allow", "soft-button") : ""}${button("deny", "Deny", "soft-button")}</div></div>`;
}

function renderRequest(item, request) {
  if (request.kind === "question") return renderQuestionCard(request, "", "Claude asks", decisionCard);
  if (request.kind === "ask") return renderQuestionCard(request, "", `${nameOf(item.sessionId)} asks: ${request.title || ""}`, decisionCard);
  if (request.kind === "input") return `<div class="request-card"><h3>${escape(request.title || "An MCP server asks for input")}</h3><p>Open the session to fill in this form.</p></div>`;
  return renderApproval(item, request);
}

export function renderDecisionPane() {
  const pane = $("#decision-pane");
  if (!pane) return;
  pruneDrafts();
  const item = selectedDecision();
  if (!item) {
    pane.innerHTML = `<div class="empty-state"><p>${app.decisions ? "Nothing needs you." : "Looking for decisions."}</p></div>`;
    return;
  }
  const failure = app.decisionFailure ? `<p class="decision-note" role="alert">${escape(app.decisionFailure)}</p>` : "";
  if (item.kind === "review") {
    pane.innerHTML = `<header class="decision-card-head"><p class="decision-group-name">${escape(decisionGroups.find(([key]) => key === item.group)?.[1] || "")}</p><h2>${escape(titleOf(item))}</h2><p>${escape([item.reason, item.since ? timeAgo(item.since) : ""].filter(Boolean).join(" · "))}</p></header>${failure}${renderReviewBatch(item, nameOf)}`;
    return;
  }
  const project = item.projectId ? projectName(item) : "";
  const holds = item.holdsUp?.length ? `<p class="decision-holds">Holds up: ${escape(item.holdsUp.map(nameOf).join(", "))}</p>` : "";
  const work = item.workItem ? `<p class="decision-note">${escape([item.workItem, item.workTitle].filter(Boolean).join(": "))}</p>` : "";
  const request = item.answerable ? (item.requests || [])[0] : null;
  const count = request && item.requests.length > 1 ? `<p class="decision-note">1 of ${item.requests.length}</p>` : "";
  const accept = request && recommended(request) && !openComments(request) ? `<button class="soft-button" type="button" data-decision-accept="${escape(request.id)}" title="Shift+Enter">Accept recommended</button>` : "";
  pane.innerHTML = `<header class="decision-card-head"><p class="decision-group-name">${escape(decisionGroups.find(([key]) => key === item.group)?.[1] || "")}</p><h2>${escape(nameOf(item.sessionId))}</h2><p>${escape([project, item.since ? timeAgo(item.since) : ""].filter(Boolean).join(" · "))}</p><p>${escape(item.reason)}</p>${work}${holds}</header>${count}${request ? renderDecisionBasis(request) + renderRequest(item, request) + renderDecisionComposer(request, draftFor(request)) : item.requestError ? `<p class="decision-note">${escape(item.requestError)}</p>` : ""}${failure}<div class="request-actions">${accept}<button class="soft-button" type="button" data-session="${escape(item.sessionId)}">Open session</button><button class="soft-button" type="button" data-decision-dismiss>${dismissLabel(item)}</button></div>`;
}

export function renderInboxScope() {
  $("#session-list").innerHTML = renderDecisionList();
  renderDecisionPane();
}

export async function respondDecision(requestId, decision, { reload } = {}) {
  const item = selectedDecision();
  if (!item || app.decisionAnswering) return;
  app.decisionAnswering = true;
  app.decisionFailure = "";
  let drop = false;
  try {
    await postAction({ action: "respond", sessionId: item.sessionId, requestId, decision }, crypto.randomUUID());
    drop = true;
    toast("Answered.");
  } catch (error) {
    drop = /already answered or has expired|may have reached the session/.test(error.message);
    app.decisionFailure = /already answered or has expired/.test(error.message) ? "That request was already answered or has expired." : error.message;
  } finally {
    app.decisionAnswering = false;
  }
  if (drop) {
    app.decisionsAnswered = new Set([...(app.decisionsAnswered || []), mark(item.sessionId, requestId)]);
    if (!shownDecisions().some((shown) => decisionKey(shown) === decisionKey(item))) {
      const order = shownDecisions();
      app.decisionSelected = order[0] ? decisionKey(order[0]) : null;
    }
  }
  if (app.scope === "inbox") renderInboxScope();
  app.decisionsKey = undefined;
  if (reload) await reload();
}

export function dismissals(item) {
  if (item.kind === "parked") return (item.covers?.length ? item.covers : [item]).filter((entry) => entry.workItem).map((entry) => ({ sessionId: item.sessionId, workItem: entry.workItem, host: entry.hostId || item.hostId || "" }));
  if (item.answerable && item.requests?.length) return item.requests.map((request) => ({ sessionId: item.sessionId, requestId: request.id }));
  return [{ sessionId: item.sessionId }];
}

function dismissLabel(item) {
  const count = dismissals(item).filter((target) => target.requestId).length;
  return count > 1 ? `Dismiss all ${count}` : "Dismiss";
}

function setDraft(requestId, change) {
  const drafts = { ...(app.decisionDrafts || {}) };
  if (change) drafts[requestId] = { ...(drafts[requestId] || {}), ...change };
  else delete drafts[requestId];
  app.decisionDrafts = drafts;
}

function pruneDrafts() {
  if (!app.decisionDrafts || !app.decisions || app.decisions.unreachable?.length || app.decisions.outdated?.length) return;
  const open = new Set(shownDecisions().flatMap((item) => (item.requests || []).map((request) => request.id)));
  app.decisionDrafts = Object.fromEntries(Object.entries(app.decisionDrafts).filter(([id]) => open.has(id)));
}

function draftFor(request) {
  return (app.decisionDrafts || {})[request.id] || {};
}

function keepDraft(event) {
  const field = event.target;
  if (!field?.matches?.("[data-decision-comment-text], [data-decision-comment-view]")) return;
  const requestId = document.querySelector("[data-decision-comment]")?.dataset.decisionComment || "";
  if (!requestId) return;
  setDraft(requestId, field.matches("[data-decision-comment-text]") ? { text: field.value } : { view: field.value });
}

function decisionReason(targets) {
  if (!targets.some((target) => decisionOf(decisionRequest(target.requestId)))) return { ok: true, message: "" };
  const message = (document.querySelector("[data-decision-comment-text]")?.value || "").trim();
  return { ok: Boolean(message), message };
}

async function commentDecision(requestId, reload) {
  const item = selectedDecision();
  const text = (document.querySelector("[data-decision-comment-text]")?.value || "").trim();
  if (!item || !text || app.decisionAnswering) {
    if (!text) app.decisionFailure = "Write the comment first.";
    if (app.scope === "inbox") renderInboxScope();
    return;
  }
  const view = document.querySelector("[data-decision-comment-view]")?.value || "";
  app.decisionAnswering = true;
  app.decisionFailure = "";
  try {
    await postAction({ action: "decision-comment", sessionId: item.sessionId, requestId, message: text, quote: draftFor({ id: requestId }).quote || "", ...(view ? { view: JSON.parse(view) } : {}) }, crypto.randomUUID());
    setDraft(requestId, null);
    toast("Commented. The asker revises it.");
  } catch (error) {
    app.decisionFailure = error.message;
  } finally {
    app.decisionAnswering = false;
  }
  if (app.scope === "inbox") renderInboxScope();
  app.decisionsKey = undefined;
  if (reload) await reload();
}

function trackQuote() {
  const selection = document.getSelection();
  const basis = document.querySelector("[data-decision-basis]");
  const quote = selection && !selection.isCollapsed && basis?.contains(selection.anchorNode) && basis.contains(selection.focusNode) ? selection.toString().trim().slice(0, 500) : "";
  if (!quote) return;
  const requestId = document.querySelector("[data-decision-comment]")?.dataset.decisionComment || "";
  if (!requestId) return;
  setDraft(requestId, { quote });
  const shown = document.querySelector("[data-decision-quote]");
  if (shown) {
    shown.hidden = false;
    shown.textContent = `On: “${quote}”`;
  }
}

async function dismissDecision(item, targets, reload) {
  if (app.decisionAnswering) return;
  const reason = decisionReason(targets);
  if (!reason.ok) {
    app.decisionFailure = "Say why you dismiss it in the box below; the asker is told.";
    if (app.scope === "inbox") renderInboxScope();
    return;
  }
  app.decisionAnswering = true;
  app.decisionFailure = "";
  try {
    for (const target of targets) {
      try {
        await postAction({ action: "dismiss-decision", ...target, ...(reason.message ? { message: reason.message } : {}) }, crypto.randomUUID());
      } catch (error) {
        if (!/already answered or has expired|not found/.test(error.message)) throw error;
      }
    }
    toast("Dismissed.");
    for (const target of targets) if (target.requestId) setDraft(target.requestId, null);
    const order = shownDecisions().filter((shown) => decisionKey(shown) !== decisionKey(item));
    app.decisionSelected = order[0] ? decisionKey(order[0]) : null;
  } catch (error) {
    app.decisionFailure = error.message;
  } finally {
    app.decisionAnswering = false;
  }
  if (app.scope === "inbox") renderInboxScope();
  app.decisionsKey = undefined;
  if (reload) await reload();
}

function decisionRequest(id) {
  return (selectedDecision()?.requests || []).find((request) => request.id === id);
}

export function bindDecisionCard(reload) {
  bindQuestionPager((requestId, decision) => respondDecision(requestId, decision, { reload }), { card: decisionCard, lookup: decisionRequest });
  document.addEventListener("mouseup", trackQuote);
  document.addEventListener("input", keepDraft);
  document.addEventListener("change", keepDraft);
  document.addEventListener("click", async (event) => {
    const comment = event.target.closest("[data-decision-comment]");
    if (comment) {
      await commentDecision(comment.dataset.decisionComment, reload);
      return;
    }
    const select = event.target.closest("[data-decision-select]");
    if (select) {
      app.decisionSelected = select.dataset.decisionSelect;
      app.decisionFailure = "";
      renderInboxScope();
      return;
    }
    const review = selectedDecision();
    const approveOne = event.target.closest("[data-review-approve]");
    const approveAll = event.target.closest("[data-review-approve-all]");
    const sendBack = event.target.closest("[data-review-send-back]");
    if (review?.kind === "review" && (approveOne || approveAll || sendBack)) {
      if (approveAll) await sendReview(review, (review.reviews || []).map((entry) => entry.workItem), "approve", "", reload);
      else if (approveOne) await sendReview(review, [approveOne.dataset.reviewApprove], "approve", "", reload);
      else {
        const id = sendBack.dataset.reviewSendBack;
        const note = (document.querySelector(`[data-review-note="${CSS.escape(id)}"]`)?.value || "").trim();
        if (!note) app.decisionFailure = "Say what it still needs before you send it back.";
        else await sendReview(review, [id], "reject", note, reload);
      }
      if (app.scope === "inbox") renderInboxScope();
      return;
    }
    const dismiss = event.target.closest("[data-decision-dismiss]");
    const askDismiss = event.target.closest('[data-ask-dismiss][data-card="decision-respond"]');
    if (review && review.kind !== "review" && (dismiss || askDismiss)) {
      const targets = dismiss ? dismissals(review) : [{ sessionId: review.sessionId, requestId: askDismiss.dataset.askDismiss }];
      await dismissDecision(review, targets, reload);
      return;
    }
    const accept = event.target.closest("[data-decision-accept]");
    const choice = event.target.closest("[data-decision-respond]");
    if (accept) {
      const request = decisionRequest(accept.dataset.decisionAccept);
      const answer = recommended(request);
      if (answer) await respondDecision(request.id, answer, { reload });
    } else if (choice) {
      const value = choice.dataset.decisionRespond;
      await respondDecision(choice.dataset.requestId, { choices: [value] }, { reload });
    }
  });
  document.addEventListener("keydown", async (event) => {
    if (app.scope !== "inbox" || !acceptsRecommended(event) || event.target.matches?.("input, textarea, select")) return;
    const request = (selectedDecision()?.answerable && selectedDecision().requests?.[0]) || null;
    const answer = openComments(request) ? null : recommended(request);
    if (!answer) return;
    event.preventDefault();
    await respondDecision(request.id, answer, { reload });
  });
}
