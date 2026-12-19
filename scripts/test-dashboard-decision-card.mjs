import "./test-home.mjs";
import { dashboardModules } from "./dashboard-modules.mjs";
import assert from "node:assert/strict";
import vm from "node:vm";

const listeners = {};
const elements = {};
const element = (id) => (elements[id] ||= { innerHTML: "", hidden: false });
const posts = [];
const fields = { "[data-decision-comment]": { dataset: { decisionComment: "ask-d" } } };
const ask = { id: "ask-0b5e1c2d3a4f", kind: "ask", tool: "", title: "Ready to ship", questions: [{ question: "Deploy it now?", header: "", multiSelect: false, options: [{ id: "o0", label: "Deploy" }, { id: "o1", label: "Wait" }], suggested: 0 }] };
const app = {
  state: { sessions: [{ id: "S", name: "builder" }, { id: "T", name: "writer" }], projects: [] },
  decisions: {
    decisions: [
      { key: "ask:ask-1", group: "waiting", sessionId: "S", kind: "ask", reason: "Ready to ship", answerable: true, requests: [ask] },
      { key: "request:T", group: "waiting", sessionId: "T", kind: "request", reason: "Needs approval", answerable: true, requests: [{ id: "ask-0b5e1c2d3a4f", kind: "approval", tool: "Bash" }] },
    ],
    leadHandling: [], unreachable: [], outdated: [],
  },
  scope: "inbox",
};
const context = vm.createContext({
  app,
  $: (selector) => element(selector),
  document: { addEventListener: (type, handler) => { (listeners[type] ||= []).push(handler); }, querySelector: (selector) => fields[selector] || null, getSelection: () => null },
  escape: (value) => String(value).replaceAll("<", "&lt;").replaceAll(">", "&gt;"),
  timeAgo: () => "just now",
  displayName: (session) => session.name,
  toast: () => {},
  postAction: async (wire) => { posts.push(wire); return { ok: true }; },
  crypto: { randomUUID: () => "key" },
  CSS: { escape: (value) => value },
  sessionStorage: { getItem: () => null, setItem: () => {}, removeItem: () => {} },
  localStorage: { getItem: () => null, setItem: () => {}, removeItem: () => {} },
});
await dashboardModules(["decision-card", "pane-scope"], context);
const run = (name) => vm.runInContext(name, context);

const recommended = run("recommended");
assert.deepEqual(JSON.parse(JSON.stringify(recommended(ask))), { choices: ["o0"] }, "every question's suggestion is the recommended answer");
assert.equal(recommended({ ...ask, questions: [{ ...ask.questions[0], suggested: undefined }] }), null, "a question without a suggestion offers none");
assert.equal(recommended({ ...ask, questions: [{ ...ask.questions[0], suggested: 7 }] }), null, "a suggestion naming no option offers none");
assert.equal(recommended({ id: "p", kind: "approval", tool: "Bash" }), null, "an approval has no recommended answer");

const accepts = run("acceptsRecommended");
assert.equal(accepts({ key: "Enter", shiftKey: false }), false, "a bare Enter never accepts");
assert.equal(accepts({ key: "Enter", shiftKey: true }), true, "Shift+Enter accepts");
assert.equal(accepts({ key: "Enter", shiftKey: true, metaKey: true }), false, "other modified Enters do not");

const bindDecisionCard = run("bindDecisionCard");
let reloads = 0;
bindDecisionCard(async () => { reloads++; });
const key = async (event) => { for (const handler of listeners.keydown || []) await handler({ preventDefault() {}, target: { matches: () => false, closest: () => null }, ...event }); };
await key({ key: "Enter", shiftKey: false });
assert.equal(posts.length, 0, "a bare Enter with nothing picked sends nothing");
await key({ key: "Enter", shiftKey: true });
assert.equal(posts.length, 1, "Shift+Enter sends exactly one answer");
assert.equal(JSON.stringify(posts[0]), JSON.stringify({ action: "respond", sessionId: "S", requestId: "ask-0b5e1c2d3a4f", decision: { choices: ["o0"] } }), "it answers the selected session's request with the recommendation");
assert.equal(reloads, 1, "answering asks for the decisions again");
const shown = run("shownDecisions")().map((item) => item.sessionId);
assert.deepEqual(shown, ["T"], "the answered ask leaves the Inbox while the same request id on another session stays");
assert.equal(run("selectedDecision")().sessionId, "T", "the next decision is selected");
await key({ key: "Enter", shiftKey: true });
assert.equal(posts.length, 1, "an approval has nothing to accept with Shift+Enter");
assert.ok(element("#session-list").innerHTML.includes('data-decision-select="request:T"'), "the Inbox list shows what is left");

const scopeKeeps = run("scopeKeeps");
const after = run("scopeAfterSelecting");
assert.ok(scopeKeeps("all", "p") && scopeKeeps("p", "p") && !scopeKeeps("p", "q") && !scopeKeeps("p", undefined), "a project scope keeps only its sessions");
assert.equal(after("inbox", { project: { id: "p" } }), "all", "opening a session leaves the Inbox");
assert.equal(after("p", { project: { id: "p" } }), "p", "opening one of the project's sessions keeps its scope");
assert.equal(after("p", { project: { id: "q" } }), "all", "a session from another project leaves the scope");
const pane = () => { run("renderDecisionPane")(); return element("#decision-pane").innerHTML; };
const approval = app.decisions.decisions[1].requests[0];
approval.alwaysAllow = true;
assert.ok(pane().includes('data-decision-respond="allow"') && pane().includes('data-decision-respond="always"'), "an approval offers Allow");
approval.noAllow = true;
assert.ok(!pane().includes('data-decision-respond="allow"') && !pane().includes('data-decision-respond="always"') && pane().includes('data-decision-respond="deny"'), "an approval the agent offers no allow for shows only Deny");
const batch = {
  key: "review:repo:widget", group: "review", kind: "review", sessionId: "", projectName: "Widget", ledgerKey: "repo:widget", reason: "2 to review", answerable: false, hostId: "",
  reviews: [
    { workItem: "widget-W1", submit: 1, title: "Search by any word", holder: "S", asked: "Can search find notes by any word?", brief: { changed: "Search finds notes by any word", see: "Type a word into search", checked: "Searched three notes on the live app" } },
    { workItem: "widget-W2", submit: 2, title: "Faster import", holder: "T", brief: null, passed: "Pick the import window" },
  ],
};
app.decisions.decisions = [batch];
app.decisionSelected = "review:repo:widget";
run("renderInboxScope")();
const reviewPane = pane();
assert.ok(element("#session-list").innerHTML.includes("Your reviews") && element("#session-list").innerHTML.includes("Widget") && element("#session-list").innerHTML.includes("2 to review"), "the Inbox lists the batch once, under the project's name");
assert.ok(reviewPane.indexOf("What changed for you") < reviewPane.indexOf("Details") && reviewPane.includes("Searched three notes on the live app") && reviewPane.includes("You asked") && reviewPane.includes("Can search find notes by any word?"), "the brief and the person's words come before the details");
assert.ok(reviewPane.includes("No summary yet") && reviewPane.includes("Pick the import window"), "an item without a brief says so, and a passed review shows the lead's question");
assert.ok(reviewPane.includes("Approve all 2"), "a batch offers one approval for every item");
const click = async (target) => { for (const handler of listeners.click || []) await handler({ target: { closest: (selector) => target(selector) } }); };
const sent = posts.length;
app.decisions.decisions = [{ ...batch, reviews: [batch.reviews[0], { ...batch.reviews[1], submit: 3, brief: { changed: "Imports run at night", see: "-", checked: "-" } }] }];
await click((selector) => (selector === "[data-review-approve-all]" ? {} : null));
assert.equal(JSON.stringify(posts[sent]), JSON.stringify({ action: "work-review", ledgerKey: "repo:widget", workItems: ["widget-W1", "widget-W2"], verdict: "approve", submits: { "widget-W1": 1, "widget-W2": 2 } }), "Approve all sends every item in one work-review, naming the submits the person was shown");
await click((selector) => (selector === "[data-review-send-back]" ? { dataset: { reviewSendBack: "widget-W2" } } : null));
assert.equal(posts.length, sent + 1, "a send back with no note sends nothing");
assert.ok(pane().includes("Say what it still needs"), "and asks for what it still needs");
const featureBatch = {
  key: "review:repo:widget", group: "review", kind: "review", sessionId: "", projectName: "Widget", ledgerKey: "repo:widget", reason: "1 to review", answerable: false, hostId: "",
  reviews: [
    { workItem: "widget-W5", submit: 1, title: "Imports run in the window you pick", holder: "S", feature: true, passed: "Try it on your phone", brief: { changed: "Imports wait for your window", see: "Settings, then Imports", checked: "Picked Monday on the live app" },
      items: [{ workItem: "widget-W6", submit: 2, title: "store the window", holder: "T", brief: { changed: "The window is saved", see: "-", checked: "-" } }, { workItem: "widget-W7", submit: 1, title: "wait for the window", holder: "T", brief: null }] },
  ],
};
app.decisions.decisions = [featureBatch];
app.decisionSelected = "review:repo:widget";
run("renderInboxScope")();
const featurePane = pane();
assert.ok(featurePane.includes("2 items in this feature, approved with it") && featurePane.includes("store the window") && featurePane.includes("The window is saved"), "a feature lists its items as detail");
assert.ok(featurePane.indexOf("What changed for you") < featurePane.indexOf("2 items in this feature"), "the feature's own brief comes before its items");
assert.ok(!featurePane.includes("Approve all") && featurePane.includes('data-review-approve="widget-W5"') && !featurePane.includes('data-review-approve="widget-W6"'), "the feature is approved once, its items with it");
assert.ok(featurePane.includes('data-review-send-back="widget-W7"'), "each item of a feature can be sent back on its own");
const featureSent = posts.length;
await click((selector) => (selector === "[data-review-approve]" ? { dataset: { reviewApprove: "widget-W5" } } : null));
assert.equal(JSON.stringify(posts[featureSent].submits), JSON.stringify({ "widget-W5": 1, "widget-W6": 2, "widget-W7": 1 }), "approving a feature names the submit of each item approved with it");
app.decisions = { decisions: [], leadHandling: [{ sessionId: "far", heldBy: "lead", role: "lead", reason: "Ready for review", workItem: "widget-W3", ledgerKey: "repo:widget" }], unreachable: [], outdated: [] };
app.decisionSelected = "";
run("renderInboxScope")();
assert.ok(element("#session-list").innerHTML.includes("Nothing needs you") && !element("#session-list").innerHTML.includes("has it"), "work only a lead is handling leaves the person's inbox empty");
const dismissals = (item) => JSON.parse(JSON.stringify(run("dismissals")(item)));
assert.deepEqual(dismissals({ sessionId: "S", kind: "ask", answerable: true, requests: [{ id: "a" }, { id: "b" }] }), [{ sessionId: "S", requestId: "a" }, { sessionId: "S", requestId: "b" }], "an ask item dismisses each of its questions");
assert.deepEqual(dismissals({ sessionId: "S", kind: "turn", workItem: "w-1" }), [{ sessionId: "S" }], "a turn that ended waiting dismisses the session's wait, even holding an item");
assert.deepEqual(dismissals({ sessionId: "S", group: "stopped" }), [{ sessionId: "S" }], "a stopped session dismisses its wait");
assert.deepEqual(dismissals({ sessionId: "S", kind: "parked", workItem: "w-1", hostId: "h2" }), [{ sessionId: "S", workItem: "w-1", host: "h2" }], "a parked item dismisses the item where its ledger lives");
const wait = { key: "S", group: "waiting", sessionId: "S", kind: "turn", reason: "Tell me which org", answerable: false };
const asking = { key: "ask:ask-9", group: "waiting", sessionId: "T", kind: "ask", reason: "Ready to ship", answerable: true, requests: [{ ...ask, id: "ask-9" }] };
app.decisions = { decisions: [wait, asking], leadHandling: [], unreachable: [], outdated: [] };
app.decisionSelected = "S";
run("renderInboxScope")();
assert.ok(pane().includes("data-decision-dismiss"), "a wait in the Inbox offers Dismiss");
const beforeWait = posts.length;
await click((selector) => (selector === "[data-decision-dismiss]" ? {} : null));
assert.equal(JSON.stringify(posts.slice(beforeWait)), JSON.stringify([{ action: "dismiss-decision", sessionId: "S" }]), "Dismiss on a wait dismisses the session's wait");
assert.equal(app.decisionSelected, "ask:ask-9", "the next decision is selected");
const askPane = pane();
assert.ok(askPane.includes('data-ask-dismiss="ask-9"') && askPane.includes('data-card="decision-respond"'), "the question card offers Dismiss for that question");
const beforeAsk = posts.length;
await click((selector) => (selector === '[data-ask-dismiss][data-card="decision-respond"]' ? { dataset: { askDismiss: "ask-9" } } : null));
assert.equal(JSON.stringify(posts.slice(beforeAsk)), JSON.stringify([{ action: "dismiss-decision", sessionId: "T", requestId: "ask-9" }]), "the question's Dismiss dismisses only that question");
const decision = {
  ledgerKey: "repo:widget", questionId: "Q1", revision: 2, current: true, decides: "spending", decider: "person", text: "Run the full corpus?", recommendation: "Run it",
  options: [{ label: "Run it", does: "about $40 of model time" }, { label: "Wait", does: "nothing runs" }],
  views: [{ sessionId: "S", name: "method", version: 3, title: "Method", url: "/api/v1/session-view?name=method&sessionId=S&version=3" }],
  comments: [{ id: "Q1-n1", revision: 1, text: "which sources can't it open?", quote: "reader", by: "person", resolved: true }],
  revisions: [{ revision: 1, text: "Run it?" }, { revision: 2, text: "Run the full corpus?", changed: "listed the 12 sources the reader can't open" }],
  asker: "builder",
  work: { id: "widget-W9", text: "full run", type: "model-run", sections: { method: "Read each paper, then extract", dataset: "1,204 papers, 12 unreadable", cost: "$40" }, assumptions: [{ id: "A1", claim: "the reader opens PDFs", check: "pilot of 20", kill: true, status: "confirmed" }] },
  intent: { words: [{ id: "u1", text: "run the full corpus once the method is right" }], preserves: ["the existing labels"], examples: [{ id: "c1", text: "a scanned PDF", expected: "is skipped and listed" }] },
};
const spend = { key: "ask:ask-d", group: "waiting", sessionId: "S", kind: "ask", reason: "Q1: Run the full corpus? (revision 2)", answerable: true,
  requests: [{ id: "ask-d", kind: "ask", title: "Run the full corpus?", questions: [{ question: "Run the full corpus?", header: "", multiSelect: false, options: [{ id: "1", label: "Run it" }, { id: "2", label: "Wait" }], suggested: 0 }], ask: { title: "Run the full corpus?", questions: [], decision } }] };
app.decisions = { decisions: [spend], leadHandling: [], unreachable: [], outdated: [] };
app.decisionSelected = "ask:ask-d";
const spendPane = pane();
const at = (text) => spendPane.indexOf(text);
assert.ok(at("Spending · revision 2") >= 0 && at("Recommended: <strong>Run it</strong>") >= 0 && spendPane.includes("about $40 of model time"), "a decision leads with its kind, revision, question, recommendation and what each option does");
assert.ok(at("version=3\"") > at("Recommended") && spendPane.includes('sandbox="allow-scripts"'), "the pinned view is shown, sandboxed, at the version the decision rests on");
assert.ok(at("What you asked for") > at("Method") && spendPane.includes("run the full corpus once the method is right") && spendPane.includes("the existing labels") && spendPane.includes("is skipped and listed"), "your words, what must not change and the examples follow the views");
assert.ok(at("1,204 papers, 12 unreadable") > at("What you asked for") && spendPane.includes("would make it worthless if false") && spendPane.includes("confirmed"), "the scoping and its assumptions follow the intent");
assert.ok(spendPane.includes("listed the 12 sources the reader can't open") && spendPane.includes("Your comments · 0 open"), "what changed in the revision and the answered comment are shown");
assert.ok(spendPane.includes("Accept recommended"), "with no open comment, the recommendation can be accepted");
const before = posts.length;
fields["[data-decision-comment-text]"] = { value: "" };
await click((selector) => (selector === "[data-decision-comment]" ? { dataset: { decisionComment: "ask-d" } } : null));
assert.equal(posts.length, before, "an empty comment sends nothing");
fields["[data-decision-comment-text]"] = { value: "does $40 include the retries?" };
fields["[data-decision-comment-view]"] = { value: JSON.stringify({ sessionId: "S", name: "method", version: 3 }) };
app.decisionDrafts = { "ask-d": { text: "does $40 include the retries?", quote: "12 unreadable" } };
await click((selector) => (selector === "[data-decision-comment]" ? { dataset: { decisionComment: "ask-d" } } : null));
assert.equal(JSON.stringify(posts.slice(before)), JSON.stringify([{ action: "decision-comment", sessionId: "S", requestId: "ask-d", message: "does $40 include the retries?", quote: "12 unreadable", view: { sessionId: "S", name: "method", version: 3 } }]), "a comment carries the selected text and the view it is on");
decision.comments.push({ id: "Q1-n2", revision: 2, text: "does $40 include the retries?", by: "person" });
assert.ok(!pane().includes("Accept recommended") && pane().includes("Your comments · 1 open"), "an open comment holds the decision: no accepting the recommendation");
for (const handler of listeners.input || []) handler({ target: { value: "what about the 12 unreadable?", matches: (selector) => selector.includes("[data-decision-comment-text]") } });
app.decisionDrafts = { ...app.decisionDrafts, "ask-d": { ...app.decisionDrafts["ask-d"], quote: "12 unreadable" } };
const redrawn = pane();
assert.ok(redrawn.includes("what about the 12 unreadable?</textarea>") && redrawn.includes("On: “12 unreadable”"), "a refresh while the person writes keeps the draft and the quote");
const other = { ...spend, key: "ask:ask-e", requests: [{ ...spend.requests[0], id: "ask-e" }] };
app.decisions = { decisions: [other, spend], leadHandling: [], unreachable: [], outdated: [] };
await click((selector) => (selector === "[data-decision-select]" ? { dataset: { decisionSelect: "ask:ask-e" } } : null));
const elsewhere = pane();
assert.ok(!elsewhere.includes("what about the 12 unreadable?") && !elsewhere.includes("On: “12 unreadable”"), "another decision never shows this one's draft or quote");
await click((selector) => (selector === "[data-decision-select]" ? { dataset: { decisionSelect: "ask:ask-d" } } : null));
assert.ok(pane().includes("what about the 12 unreadable?</textarea>") && pane().includes("On: “12 unreadable”"), "going back to a decision shows its unsent draft again");
app.decisionDrafts = { ...app.decisionDrafts, "ask-e": { text: "second" } };
app.decisions = { decisions: [spend], leadHandling: [], unreachable: ["laptop"], outdated: [] };
pane();
assert.deepEqual(Object.keys(app.decisionDrafts).sort(), ["ask-d", "ask-e"], "while a computer isn't answering, its decisions' drafts are kept");
app.decisions = { decisions: [spend], leadHandling: [], unreachable: [], outdated: [] };
pane();
assert.deepEqual(Object.keys(app.decisionDrafts), ["ask-d"], "a draft whose decision is gone is dropped; the open one's stays");
app.decisionDrafts = {};
fields["[data-decision-comment-text]"] = { value: "" };
const beforeDismiss = posts.length;
await click((selector) => (selector === '[data-ask-dismiss][data-card="decision-respond"]' ? { dataset: { askDismiss: "ask-d" } } : null));
assert.equal(posts.length, beforeDismiss, "a decision is not dismissed without a reason");
assert.ok(pane().includes("Say why you dismiss it"), "and the card asks for one");
fields["[data-decision-comment-text]"] = { value: "the corpus changes next week" };
await click((selector) => (selector === '[data-ask-dismiss][data-card="decision-respond"]' ? { dataset: { askDismiss: "ask-d" } } : null));
assert.equal(JSON.stringify(posts.slice(beforeDismiss)), JSON.stringify([{ action: "dismiss-decision", sessionId: "S", requestId: "ask-d", message: "the corpus changes next week" }]), "the reason goes with the dismissal");
console.log("dashboard decision card ok");
