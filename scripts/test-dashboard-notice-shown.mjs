import "./test-home.mjs";
import assert from "node:assert/strict";
import { applyStreamedRow, pageHistory } from "../internal/daemon/dashboard/js/stream-items.js";

const full = "[agenthail] @w is waiting on you: pick a name\nAnswer it: agenthail_send {\"target\":\"@w\"}";
const notice = { id: "n1", kind: "event", role: "system", origin: "agenthail-notice", title: "Agenthail notice", text: full, shown: "@w is waiting on you: pick a name", truncated: true, bodyRef: "body-1" };
const typed = { id: "p1", kind: "message", role: "user", origin: "person", title: "user", text: "[agenthail] my own words\nsecond line" };

const page = pageHistory({ timeline: { items: [notice, typed] } });
assert.equal(page.timeline.items[0].text, "@w is waiting on you: pick a name", "a notice reads as its news");
assert.equal(page.timeline.items[0].truncated, false, "and offers no Show all of the agent's text");
assert.equal(page.timeline.items[0].bodyRef, undefined);
assert.equal(page.timeline.items[1].text, typed.text, "the person's own message stays whole");

const told = pageHistory({ exchanges: [{ user: full, shown: "@w is waiting on you: pick a name", assistant: "Done." }, { user: "plain words", assistant: "ok" }] });
assert.equal(told.exchanges[0].user, "@w is waiting on you: pick a name", "an exchange that opens with a notice reads as its news");
assert.equal(told.exchanges[1].user, "plain words");

const streamed = applyStreamedRow([], { data: { itemId: "n1", op: "upsert" }, item: notice });
assert.equal(streamed[0].text, "@w is waiting on you: pick a name", "a streamed notice reads as its news too");

const relay = { id: "r1", kind: "message", role: "peer", origin: "peer", sender: "@sa", text: "[agenthail relay hops=1 id=4 turn=t source=@sa] Finished the check.", shown: "Finished the check.", truncated: true, bodyRef: "body-2" };
const relayed = pageHistory({ timeline: { items: [relay] } }).timeline.items[0];
assert.equal(relayed.text, "Finished the check.", "a relay reads without its tag");
assert.equal(relayed.truncated, true, "and a long one still offers the rest");
assert.equal(relayed.bodyRef, "body-2");
