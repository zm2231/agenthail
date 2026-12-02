import { escape } from "./format.js";

const draftLimit = 16;
const drafts = new Map();

// An agent's ask is answered by one message after its turn has ended, so it
// is never sent on one tap, can carry a note, and has nothing to decline.
export function createPager(questions, ask = false, optionsOnly = false) {
  return { questions, ask, optionsOnly, note: "", step: 0, picks: questions.map(() => []), typed: questions.map(() => "") };
}

export function pagerFor(request) {
  const questions = request.questions || [];
  const saved = drafts.get(request.id);
  if (saved && JSON.stringify(saved.questions) === JSON.stringify(questions)) return saved;
  const pager = createPager(questions, request.kind === "ask", request.optionsOnly === true);
  savePager(request.id, pager);
  return pager;
}

export function savePager(requestId, pager) {
  drafts.delete(requestId);
  drafts.set(requestId, pager);
  while (drafts.size > draftLimit) drafts.delete(drafts.keys().next().value);
}

export const isOneTap = (pager) => !pager.ask && pager.questions.length === 1 && !pager.questions[0].multiSelect;
export const isSingle = (pager) => pager.questions.length === 1;
export const reviewStep = (pager) => pager.questions.length;
export const onReview = (pager) => !isSingle(pager) && pager.step === reviewStep(pager);

export function answerAt(pager, index) {
  const question = pager.questions[index];
  if (!question) return null;
  const other = (pager.typed[index] || "").trim();
  if (other) return other;
  const picked = (question.options || []).filter((_, option) => pager.picks[index].includes(option)).map((option) => option.label);
  return picked.length ? picked.join(", ") : null;
}

export const isAnswered = (pager, index) => answerAt(pager, index) !== null;
export const canSubmit = (pager) => pager.ask
  ? pager.questions.some((_, index) => isAnswered(pager, index)) || pager.note.trim() !== ""
  : pager.questions.every((_, index) => isAnswered(pager, index));

export function answers(pager) {
  if (!canSubmit(pager)) return null;
  return Object.fromEntries(pager.questions.flatMap((question, index) => (isAnswered(pager, index) ? [[question.question, answerAt(pager, index)]] : [])));
}

export function decision(pager) {
  const choices = [];
  const typed = {};
  pager.questions.forEach((question, index) => {
    const other = (pager.typed[index] || "").trim();
    if (other) typed[question.question] = other;
    else (question.options || []).forEach((option, at) => { if (pager.picks[index].includes(at)) choices.push(option.id); });
  });
  const response = { choices };
  if (Object.keys(typed).length) response.answers = typed;
  const note = pager.note.trim();
  if (pager.ask && !pager.optionsOnly && note) response.message = note;
  return response;
}

const noteField = (pager) => (pager.ask && !pager.optionsOnly ? `<label><span>Note</span><textarea data-pager-note rows="2" placeholder="Anything else, optional">${escape(pager.note)}</textarea></label>` : "");

const links = (question) => (question.links?.length ? `<p class="pager-links">${question.links.map((link) => `<a href="${escape(link.url)}" target="_blank" rel="noopener noreferrer">${escape(link.title)}</a>`).join(" · ")}</p>` : "");

export function choose(pager, option) {
  const question = pager.questions[pager.step];
  const chosen = question?.options?.[option];
  if (!chosen) return null;
  if (isOneTap(pager)) {
    pager.picks[pager.step] = [option];
    pager.typed[pager.step] = "";
    return answers(pager);
  }
  const picked = pager.picks[pager.step];
  if (question.multiSelect) {
    pager.picks[pager.step] = picked.includes(option) ? picked.filter((value) => value !== option) : [...picked, option];
    return null;
  }
  pager.picks[pager.step] = [option];
  pager.typed[pager.step] = "";
  if (!isSingle(pager)) pager.step += 1;
  return null;
}

export function type(pager, text) {
  if (pager.step < pager.questions.length) pager.typed[pager.step] = text;
}

export function next(pager) {
  if (isSingle(pager) || onReview(pager)) return answers(pager);
  pager.step = Math.min(pager.step + 1, reviewStep(pager));
  return null;
}

export function goTo(pager, step) {
  if (!isSingle(pager)) pager.step = Math.max(0, Math.min(step, reviewStep(pager)));
}

export const move = (pager, offset) => goTo(pager, pager.step + offset);

const title = (question, index) => question.header || `Question ${index + 1}`;

export function renderChips(pager) {
  if (isSingle(pager)) return "";
  const chip = (label, step, mark, state) => `<button type="button" class="pager-chip" data-pager-step="${step}"${pager.step === step ? ' aria-current="step"' : ""}${state ? ` aria-label="${escape(`${label}, ${state}`)}"` : ""}><span aria-hidden="true">${mark}</span><span class="pager-chip-label">${escape(label)}</span></button>`;
  const questions = pager.questions.map((question, index) => {
    const answered = isAnswered(pager, index);
    return chip(title(question, index), index, answered ? "☑" : "☐", answered ? "answered" : "not answered");
  });
  return [...questions, chip("Submit", reviewStep(pager), "➤", "")].join("");
}

export function renderPage(pager) {
  if (onReview(pager)) {
    const rows = pager.questions.map((question, index) => {
      const answer = answerAt(pager, index);
      return `<button type="button" class="pager-review-row${answer === null ? " unanswered" : ""}" data-pager-step="${index}"><small>${escape(question.header || question.question)}</small><span>${answer === null ? "Not answered" : escape(answer)}</span></button>`;
    }).join("");
    return `<p class="pager-question">Review your answers</p>${rows}${canSubmit(pager) ? "" : `<p>${pager.ask ? "Answer a question or write a note to submit." : "Answer every question to submit."}</p>`}${noteField(pager)}`;
  }
  const question = pager.questions[pager.step];
  if (!question) return "";
  const header = isSingle(pager) && question.header ? `<small>${escape(question.header)}</small>` : "";
  const options = (question.options || []).map((option, index) => {
    const picked = pager.picks[pager.step].includes(index);
    const suggested = question.suggested === index ? ' <small class="pager-suggested">Recommended</small>' : "";
    return `<button type="button" class="pager-option" data-pager-pick="${index}" role="${question.multiSelect ? "checkbox" : "radio"}" aria-checked="${picked}"><kbd aria-hidden="true">${index < 9 ? index + 1 : ""}</kbd><span aria-hidden="true">${question.multiSelect ? (picked ? "☑" : "☐") : (picked ? "◉" : "○")}</span><span><span>${escape(option.label)}${suggested}</span>${option.description ? `<small>${escape(option.description)}</small>` : ""}</span></button>`;
  }).join("");
  return `${header}<p class="pager-question">${escape(question.question)}</p>${question.detail ? `<p class="pager-detail">${escape(question.detail)}</p>` : ""}${links(question)}${options}${pager.optionsOnly ? "" : `<label><span>Other</span><input type="text" data-pager-other placeholder="Your own answer" value="${escape(pager.typed[pager.step] || "")}"></label>`}${isSingle(pager) ? noteField(pager) : ""}`;
}

export function renderActions(pager, requestId, respondAttribute = "request-respond") {
  const decline = pager.ask
    ? `<button class="soft-button" type="button" data-ask-dismiss="${escape(requestId)}" data-card="${escape(respondAttribute)}">Dismiss</button>`
    : `<button class="soft-button" type="button" data-${respondAttribute}="deny" data-request-id="${escape(requestId)}">Decline</button>`;
  let primary = "";
  if (onReview(pager) || (isSingle(pager) && !isOneTap(pager))) {
    primary = `<button class="primary-button" type="submit"${canSubmit(pager) ? "" : " disabled"}>${isSingle(pager) ? "Submit" : "Submit answers"}</button>`;
  } else if (isOneTap(pager)) {
    primary = canSubmit(pager) ? '<button class="primary-button" type="submit">Answer</button>' : "";
  } else {
    primary = '<button class="soft-button" type="submit">Next</button>';
  }
  return primary + decline;
}

export const sessionCard = { question: "request-question", respond: "request-respond" };

export function renderQuestionCard(request, created, heading = "Claude asks", card = sessionCard) {
  const pager = pagerFor(request);
  return `<form class="request-card question-pager" tabindex="-1" data-${card.question}="${escape(request.id)}"><h3>${escape(heading)}${created}</h3><div class="pager-chips" aria-label="Questions">${renderChips(pager)}</div><div class="pager-page">${renderPage(pager)}</div><div class="request-actions">${renderActions(pager, request.id, card.respond)}</div></form>`;
}
