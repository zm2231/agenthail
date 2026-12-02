import "./test-home.mjs";
import { dashboardModules } from "./dashboard-modules.mjs";
import assert from "node:assert/strict";
import vm from "node:vm";

const listeners = {};
const elements = {};
const element = (id) => (elements[id] ||= { innerHTML: "", hidden: false });
const posts = [];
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
  document: { addEventListener: (type, handler) => { (listeners[type] ||= []).push(handler); }, querySelector: () => null },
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
const outside = { id: "ask-5c1d", kind: "ask", tool: "", title: "Code 4821: Pair another host. Asked by agenthail, outside every agent session", questions: [{ question: "Code 4821: Pair another host. Asked by agenthail, outside every agent session", header: "", multiSelect: false, options: [{ id: "allow", label: "Allow once" }, { id: "deny", label: "Deny" }] }] };
app.decisions = { decisions: [{ key: "ask:agenthail-person", group: "waiting", sessionId: "agenthail-person", sessionName: "Outside every agent session", kind: "ask", reason: outside.title, answerable: true, requests: [outside] }], leadHandling: [], unreachable: [], outdated: [] };
app.decisionSelected = "ask:agenthail-person";
run("renderInboxScope")();
const outsidePane = pane();
assert.ok(element("#session-list").innerHTML.includes("Outside every agent session") && !element("#session-list").innerHTML.includes(">agenthail-person<"), "an ask from outside every session is listed under where it came from, not a raw id");
assert.ok(outsidePane.includes("Code 4821") && outsidePane.includes("Allow once") && outsidePane.includes("Deny"), "its card shows the code the command printed, with Allow and Deny");
assert.ok(!outsidePane.includes("Open session"), "there is no session to open");
app.decisions = { decisions: [], leadHandling: [{ sessionId: "far", heldBy: "lead", role: "lead", reason: "Ready for review", workItem: "widget-W3", ledgerKey: "repo:widget" }], unreachable: [], outdated: [] };
app.decisionSelected = "";
run("renderInboxScope")();
assert.ok(element("#session-list").innerHTML.includes("Nothing needs you") && !element("#session-list").innerHTML.includes("has it"), "work only a lead is handling leaves the person's inbox empty");
console.log("dashboard decision card ok");
