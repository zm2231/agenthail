import { app } from "./state.js";
import { escape, timeAgo } from "./format.js";
import { postAction } from "./actions.js";
import { toast } from "./feedback.js";

export const briefRows = [
  ["changed", "What changed for you"],
  ["see", "How to see it"],
  ["checked", "What was checked live, and how"],
];

function proofLine(proof) {
  if (!proof) return "";
  const parts = [proof.pass && `${proof.pass} passed`, proof.fail && `${proof.fail} failed`, proof.pending && `${proof.pending} not run`].filter(Boolean);
  return parts.length ? `Checks: ${parts.join(", ")}` : "";
}

function renderItem(item, nameOf) {
  const id = escape(item.workItem);
  const changed = item.brief?.changed ? `<p>${escape(item.brief.changed)}</p>` : "";
  return `<li class="review-item" data-review-item="${id}"><strong>${escape(item.title)}</strong>${item.holder ? ` · ${escape(nameOf(item.holder))}` : ""}${changed}<textarea class="review-note" data-review-note="${id}" rows="1" placeholder="What it still needs"></textarea><button class="soft-button" type="button" data-review-send-back="${id}">Send back</button></li>`;
}

function renderItems(review, nameOf) {
  const items = review.items || [];
  if (!items.length) return "";
  const noun = items.length === 1 ? "item" : "items";
  return `<details class="review-details review-items"><summary>${items.length} ${noun} in this feature, approved with it</summary><ul>${items.map((item) => renderItem(item, nameOf)).join("")}</ul></details>`;
}

function renderReview(review, nameOf) {
  const id = escape(review.workItem);
  const brief = review.brief
    ? `<dl class="review-brief">${briefRows.map(([key, label]) => `<dt>${label}</dt><dd>${escape(review.brief[key] || "")}</dd>`).join("")}</dl>`
    : `<p class="decision-note">No summary yet. Its agent has been asked to write one.</p>`;
  const asked = review.asked ? `<p class="review-asked"><span>You asked</span> ${escape(review.asked)}</p>` : "";
  const passed = review.passed ? `<p class="review-asked"><span>Why your lead passed this to you</span> ${escape(review.passed)}</p>` : "";
  const prs = (review.prs || []).map((pr) => `<li><a href="${escape(pr.url)}" target="_blank" rel="noopener">${escape(pr.number ? `#${pr.number}` : pr.url)}${pr.title ? ` ${escape(pr.title)}` : ""}</a></li>`).join("");
  const details = [
    `<p>${id}${review.holder ? ` · ${escape(nameOf(review.holder))}` : ""}${review.since ? ` · in review ${escape(timeAgo(review.since))}` : ""}</p>`,
    proofLine(review.proof) && `<p>${escape(proofLine(review.proof))}</p>`,
    prs && `<ul>${prs}</ul>`,
  ].filter(Boolean).join("");
  return `<article class="request-card review-card" data-review-item="${id}"><h3>${escape(review.title)}</h3>${asked}${passed}${brief}${renderItems(review, nameOf)}<details class="review-details"><summary>Details</summary>${details}</details><textarea class="review-note" data-review-note="${id}" rows="2" placeholder="What it still needs"></textarea><div class="request-actions"><button class="primary-button" type="button" data-review-approve="${id}">Approve</button><button class="soft-button" type="button" data-review-send-back="${id}">Send back</button></div></article>`;
}

let shownBatch = null;

export function renderReviewBatch(item, nameOf) {
  shownBatch = item;
  const reviews = item.reviews || [];
  const all = reviews.length > 1 ? `<div class="request-actions"><button class="primary-button" type="button" data-review-approve-all>Approve all ${reviews.length}</button></div>` : "";
  return `${all}${reviews.map((review) => renderReview(review, nameOf)).join("")}`;
}

// The submits are those of the batch as it was last drawn: a newer batch the person has not seen yet must not be what they approve.
function submitsRead(item, workItems, verdict) {
  const read = shownBatch?.key === item.key ? shownBatch : item;
  const submits = {};
  const add = (entry) => {
    if (entry.submit) submits[entry.workItem] = entry.submit;
  };
  for (const review of read.reviews || []) {
    if (workItems.includes(review.workItem)) {
      add(review);
      if (verdict === "approve") (review.items || []).forEach(add);
    }
    for (const entry of review.items || []) if (workItems.includes(entry.workItem)) add(entry);
  }
  return workItems.every((id) => submits[id]) ? submits : null;
}

export function reviewAction(item, workItems, verdict, note) {
  const wire = { action: "work-review", ledgerKey: item.ledgerKey, workItems, verdict };
  const submits = submitsRead(item, workItems, verdict);
  if (submits) wire.submits = submits;
  if (note) wire.note = note;
  if (item.hostId) wire.host = item.hostId;
  return wire;
}

export async function sendReview(item, workItems, verdict, note, reload) {
  if (app.reviewSending) return;
  app.reviewSending = true;
  app.decisionFailure = "";
  try {
    await postAction(reviewAction(item, workItems, verdict, note), crypto.randomUUID());
    toast(verdict === "approve" ? "Approved." : "Sent back.");
    if (reload) await reload();
  } catch (error) {
    app.decisionFailure = error.message;
  } finally {
    app.reviewSending = false;
  }
}
