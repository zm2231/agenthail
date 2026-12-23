import assert from "node:assert/strict";
import { test } from "node:test";
import { setup } from "./fakes.ts";

function filled(count: number) {
  const env = setup();
  const items = Array.from({ length: count }, (_, n) => env.ledger.add(`item ${n + 1}`));
  const read = async () => new Map((await env.deps.ledger.items(env.ledger.key)).map((item) => [item.id, item.text]));
  const now = () => new Map([...env.ledger.items.values()].map((item) => [item.id, item.text]));
  return { ...env, items, read, now };
}

test("a second read asks for one page and still gives every item as it is now", async () => {
  const env = filled(60);
  assert.deepEqual(await env.read(), env.now());
  assert.equal(env.ledger.reads.length, 3);

  env.ledger.reads = [];
  assert.deepEqual(await env.read(), env.now());
  env.items[40].text = "changed";
  env.ledger.add("added");
  env.ledger.items.delete(env.items[3].id);
  assert.deepEqual(await env.read(), env.now());
  assert.equal(env.ledger.reads.length, 2, "a read after few or no changes took more than a page");
});

test("an item changed or removed after its page was read is read next time", async () => {
  for (const [what, changes] of [["the first read", 0], ["a read of changes", 60]] as const) {
    const env = filled(60);
    if (changes) {
      await env.read();
      for (const item of env.items) item.text += ", changed";
    }
    let pages = 0;
    env.ledger.beforeRead = () => {
      if (++pages !== 3) return;
      env.items[0].text = "changed while page 3 was read";
      env.ledger.items.delete(env.items[1].id);
    };
    await env.read();
    env.ledger.beforeRead = null;
    assert.deepEqual(await env.read(), env.now(), `a change during ${what} was skipped`);
  }
});

test("a read that fails on a later page loses no change", async () => {
  const env = filled(60);
  await env.read();
  for (const item of env.items) item.text += ", changed";
  env.ledger.items.delete(env.items[5].id);
  let pages = 0;
  env.ledger.beforeRead = () => {
    if (++pages === 2) throw new Error("the daemon is stopping");
  };
  await assert.rejects(env.read(), /the daemon is stopping/);
  env.ledger.beforeRead = null;
  assert.deepEqual(await env.read(), env.now());
});

test("when the ledger no longer knows the version, everything is read again", async () => {
  const env = filled(60);
  await env.read();
  env.ledger.restart();
  env.ledger.items.delete(env.items[0].id);
  assert.deepEqual(await env.read(), env.now());

  for (const item of env.items.slice(1)) item.text += ", changed";
  let pages = 0;
  env.ledger.beforeRead = () => {
    if (++pages !== 2) return;
    env.ledger.restart();
    env.ledger.items.delete(env.items[1].id);
  };
  assert.deepEqual(await env.read(), env.now(), "a version lost between two pages left the items mixed");
});
