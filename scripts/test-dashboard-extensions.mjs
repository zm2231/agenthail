import "./test-home.mjs";
import { dashboardModules } from "./dashboard-modules.mjs";
import assert from "node:assert/strict";

function node(tag) {
  return {
    tag, dataset: {}, children: [], hidden: false, attributes: {},
    classList: { toggle() {}, contains: () => false },
    get childElementCount() { return this.children.length; },
    append(...nodes) { this.children.push(...nodes); },
    replaceChildren(...nodes) { this.children = nodes; },
    addEventListener() {},
    setAttribute(name, value) { this.attributes[name] = value; },
    closest: () => null,
  };
}

function text(element) {
  return [element.textContent ?? "", ...element.children.map(text)].join(" ").replace(/\s+/g, " ").trim();
}

const elements = new Map();
const view = {
  host: "running",
  extensions: [
    {
      id: "proxy-tools", name: "Proxy tools", label: "Proxy tools", state: "loaded", stateText: "Running",
      capabilities: [], capabilityWords: [], pendingCapabilities: ["read.all"], pendingCapabilityWords: ["read every session and its events"], actions: [],
      mounts: [{ name: "console-ui", label: "", displayName: "console-ui", upstream: "http://buildbox:8317", state: "pending", stateText: "Waits for your OK", entry: "/" }],
    },
    { id: "mail-digest", name: "Mail digest", label: "Mail digest", state: "loaded", stateText: "Has a problem", capabilities: [], capabilityWords: [], actions: [], jobs: { sync: { lastError: "timed out" } } },
    { id: "notes-sync", name: "notes-sync", label: "notes-sync", state: "invalid", stateText: "Can't load", error: "extension.json: unknown field", capabilities: [], capabilityWords: [], actions: [] },
  ],
};
const context = {
  $: (selector) => {
    if (!elements.has(selector)) elements.set(selector, node(selector));
    return elements.get(selector);
  },
  location: { protocol: "http:", hostname: "127.0.0.1" },
  document: { createElement: node, addEventListener() {} },
  window: { addEventListener() {}, innerHeight: 800, scrollY: 0 },
  getComputedStyle: () => ({ getPropertyValue: () => "" }),
  queueMicrotask,
  fetch: async (url) => {
    if (url.startsWith("/api/v1/extensions/history")) return { ok: true, json: async () => ({ changes: [] }) };
    assert.equal(url, "/api/v1/extensions");
    return { ok: true, json: async () => view };
  },
};
const { loadExtensions } = (await dashboardModules(["extensions"], context)).extensions;
await loadExtensions();

const rail = text(elements.get("#extensions-list"));
assert.match(rail, /console-ui Proxy tools ! Waits for your OK/, "a mount shows its name, its extension's name and its state in words");
assert.match(rail, /notes-sync ! Can't load/, "an extension with no page shows its state in words");
for (const raw of ["pending", "invalid", "loaded"]) assert(!rail.split(" ").includes(raw), `the rail shows the raw state ${raw}: ${rail}`);

const pills = (key) => {
  const row = elements.get("#extensions-list").children.find((item) => item.dataset.key === key);
  return row.children[1].children.at(-1);
};
assert.equal(pills("ext:mail-digest").textContent, "Has a problem");
assert.match(pills("ext:mail-digest").className, /\bdead\b/, "a running extension with a problem is not shown as fine");

const stage = text(elements.get("#extensions-notices"));
assert.match(stage, /Waits for your approval: read every session and its events, console-ui \(http:\/\/buildbox:8317\)/, "pending capabilities are named in words");
assert(!stage.includes("read.all"), `the notices show a raw capability: ${stage}`);
assert.match(stage, /This page opens once you approve it\./);
assert.match(text(elements.get("#extensions-toolbar")), /console-ui Waits for your OK/);

view.host = "unavailable";
view.hostError = "node exited";
await loadExtensions();
assert.match(text(elements.get("#extensions-list")), /The extension host can't run: node exited/);
console.log("dashboard extensions tests passed");
