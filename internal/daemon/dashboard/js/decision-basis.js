import { escape, timeAgo } from "./format.js";

export const decisionKinds = {
  spending: "Spending",
  "user-facing": "Changes how you use it",
  feature: "New feature",
  intent: "What you meant",
  routine: "Routine",
};

const sectionOrder = [
  ["problem", "The problem"],
  ["current-behavior", "How it works now"],
  ["before-after", "Before and after"],
  ["method", "Method"],
  ["dataset", "Dataset"],
  ["pilot", "Pilot"],
  ["cost", "Cost"],
  ["alternatives", "Alternatives"],
  ["prior-art", "Prior art"],
  ["authority", "Authority"],
  ["preserve", "What must not change"],
  ["examples", "Examples"],
  ["splitting-example", "Where two readings disagree"],
];

export function decisionOf(request) {
  return request?.ask?.decision || null;
}

function block(title, body) {
  return body ? `<section class="decision-basis-part"><h4>${escape(title)}</h4>${body}</section>` : "";
}

function paragraphs(text) {
  return String(text || "").split(/\n{2,}/).filter((part) => part.trim()).map((part) => `<p>${escape(part.trim())}</p>`).join("");
}

function list(items, render) {
  return items?.length ? `<ul>${items.map((item) => `<li>${render(item)}</li>`).join("")}</ul>` : "";
}

function views(decision) {
  return (decision.views || []).map((view) => `<figure class="decision-view"><figcaption>${escape(view.title || view.name)} <span class="decision-note">version ${view.version}${view.live ? " · live" : ""}</span></figcaption><iframe title="${escape(view.title || view.name)}" sandbox="allow-scripts" loading="lazy" src="${escape(view.url)}"></iframe></figure>`).join("");
}

function example(entry) {
  const readings = list(entry.readings, (reading) => `${escape(reading.reading)} → ${escape(reading.predicts)}`);
  const expected = entry.expected ? `<div>Expected: ${escape(entry.expected)}</div>` : "";
  return `${escape(entry.text)}${entry.proposed ? ' <span class="decision-note">proposed, not adopted</span>' : ""}${expected}${readings}`;
}

function intent(decision) {
  const words = decision.intent?.words || [];
  const said = words.length ? `<blockquote>${words.map((word) => `<p>${escape(word.text)}</p>`).join("")}</blockquote>` : "";
  return block("What you asked for", said + list(decision.intent?.clauses, escape)) +
    block("What must not change", list(decision.intent?.preserves, escape)) +
    block("Examples", list(decision.intent?.examples, example));
}

function scoping(decision) {
  const sections = decision.work?.sections || {};
  const known = new Set(sectionOrder.map(([key]) => key));
  const ordered = [...sectionOrder, ...Object.keys(sections).filter((key) => !known.has(key)).map((key) => [key, key.replace(/-/g, " ")])];
  const parts = ordered.filter(([key]) => sections[key]).map(([key, title]) => block(title, paragraphs(sections[key]))).join("");
  const assumptions = block("Assumptions", list(decision.work?.assumptions, (entry) => `<strong>${escape(entry.status || "open")}</strong>${entry.kill ? " · would make it worthless if false" : ""}: ${escape(entry.claim)}<div class="decision-note">Check: ${escape(entry.check)}</div>`));
  const missing = decision.work?.scopeMissing?.length ? `<p class="decision-note" role="alert">Scoping still misses: ${escape(decision.work.scopeMissing.join(", "))}</p>` : "";
  return missing + parts + assumptions;
}

function comments(decision) {
  const open = (decision.comments || []).filter((note) => !note.resolved);
  return block(`Your comments · ${open.length} open`, list(decision.comments, (note) => `${note.resolved ? '<span class="decision-note">answered</span> ' : ""}${note.quote ? `<q>${escape(note.quote)}</q> ` : ""}${escape(note.text)}${note.view ? ` <span class="decision-note">on ${escape(note.view.name)} v${note.view.version}</span>` : ""}<span class="decision-note"> · revision ${note.revision}</span>`));
}

function history(decision) {
  const revised = (decision.revisions || []).filter((entry) => entry.revision > 1);
  return block("What changed", list(revised, (entry) => `Revision ${entry.revision}${entry.at ? ` · ${escape(timeAgo(entry.at))}` : ""}: ${escape(entry.changed || "")}`));
}

export function renderDecisionBasis(request) {
  const decision = decisionOf(request);
  if (!decision) return "";
  const kind = decisionKinds[decision.decides] || decision.decides;
  const stale = decision.current ? "" : `<p class="decision-note" role="alert">This is revision ${decision.revision}; a newer one replaced it.</p>`;
  const head = `<header class="decision-basis-head"><p class="decision-group-name">${escape(kind)} · revision ${decision.revision}${decision.decider === "lead" ? " · the lead decides" : ""}</p><h3>${escape(decision.text)}</h3>${decision.recommendation ? `<p>Recommended: <strong>${escape(decision.recommendation)}</strong></p>` : ""}${list(decision.options, (option) => `<strong>${escape(option.label)}</strong>${option.does ? `: ${escape(option.does)}` : ""}`)}${stale}</header>`;
  return `<article class="decision-basis" data-decision-basis>${head}${views(decision)}${intent(decision)}${scoping(decision)}${history(decision)}${comments(decision)}</article>`;
}

export function renderDecisionComposer(request, draft = {}) {
  const decision = decisionOf(request);
  if (!decision) return "";
  const onView = (decision.views || []).map((view) => {
    const value = JSON.stringify({ sessionId: view.sessionId, name: view.name, version: view.version });
    return `<option value="${escape(value)}"${draft.view === value ? " selected" : ""}>On ${escape(view.title || view.name)}</option>`;
  }).join("");
  const quote = draft.quote ? `<div class="decision-quote" data-decision-quote>On: “${escape(draft.quote)}”</div>` : `<div class="decision-quote" data-decision-quote hidden></div>`;
  return `<div class="decision-compose"><p class="decision-note">Select text above to comment on it, or write a general comment. An open comment holds the decision until the asker revises it.</p>${quote}<textarea rows="3" data-decision-comment-text placeholder="Comment, or the reason you dismiss it">${escape(draft.text || "")}</textarea><div class="request-actions"><select data-decision-comment-view><option value="">General</option>${onView}</select><button class="soft-button" type="button" data-decision-comment="${escape(request.id)}">Comment</button></div></div>`;
}

export function openComments(request) {
  return (decisionOf(request)?.comments || []).filter((note) => !note.resolved).length;
}
