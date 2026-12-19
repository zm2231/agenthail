import '../../scripts/test-home.mjs';
import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import readline from 'node:readline';
import { after, afterEach, test } from 'node:test';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const hostScript = path.join(here, '..', 'host.mjs');
const fakeClaude = path.join(here, 'fake-claude.mjs');
// Hosts and their fake Claudes exit once this file's process or the test
// runner that started it is gone, so a killed run leaves none behind.
const ownerEnv = {
  AGENTHAIL_TEST_OWNER_PIDS: `${process.pid},${process.ppid}`,
  NODE_OPTIONS: `${process.env.NODE_OPTIONS ?? ''} --require=${path.join(here, 'owner-watchdog.cjs')}`.trim(),
};
const hosts = [];

after(() => {
  for (const host of hosts) host.kill('SIGKILL');
});

// Fixtures live in the scratch home, which test-home.mjs removes however this
// process ends; each is also removed, with the hosts and fake Claudes it
// started, when its test ends.
const fixtures = [];

afterEach(async () => {
  for (const f of fixtures.splice(0)) {
    for (const host of f.hosts) {
      if (host.exitCode !== null || host.signalCode !== null) continue;
      host.kill('SIGKILL');
      await host.exited;
    }
    await stopFakeClaudes(f);
    fs.rmSync(f.root, { recursive: true, force: true, maxRetries: 5 });
  }
});

// stopFakeClaudes kills the fake Claudes a fixture's hosts started and waits
// until they are gone. A host starts each Claude detached, so they outlive it:
// once its input closes, a Claude finishes its turn and writes its transcript
// into the fixture, which would race the fixture's removal.
async function stopFakeClaudes(f) {
  let records = '';
  try {
    records = fs.readFileSync(path.join(f.claudeDir, 'spawns.jsonl'), 'utf8');
  } catch {
    return;
  }
  const pids = records.split('\n').filter(Boolean).map((line) => JSON.parse(line).pid);
  for (const pid of pids) {
    if (!fakeClaudeRuns(pid)) continue;
    try {
      process.kill(-pid, 'SIGKILL');
    } catch {
      try {
        process.kill(pid, 'SIGKILL');
      } catch {}
    }
  }
  for (const pid of pids) {
    for (let i = 0; fakeClaudeRuns(pid); i++) {
      if (i === 200) throw new Error(`fake Claude ${pid} still runs 5 s after it was killed`);
      await sleep(25);
    }
  }
}

// fakeClaudeRuns says whether pid is a live fake Claude, so a pid an exited
// fake left behind and the system gave to another process is never killed.
function fakeClaudeRuns(pid) {
  const ps = spawnSync('ps', ['-o', 'stat=,command=', '-p', String(pid)], { encoding: 'utf8' });
  const [stat = '', ...command] = ps.stdout.trim().split(/\s+/);
  return stat !== '' && !stat.startsWith('Z') && command.join(' ').includes(fakeClaude);
}

function fixture() {
  const root = fs.mkdtempSync(path.join(os.homedir(), 'ch-'));
  const state = path.join(root, 'state');
  const claudeDir = path.join(root, 'claude');
  const cwd = path.join(root, 'work');
  for (const dir of [state, claudeDir, cwd]) fs.mkdirSync(dir);
  fs.writeFileSync(path.join(state, 'lock'), '');
  const f = { root, state, claudeDir, cwd, socket: path.join(root, 'h.sock'), hosts: [] };
  fixtures.push(f);
  return f;
}

async function startHost(f, { lock = true, version = 'test', env = {}, claude = fakeClaude, agenthail = '', ownerGraceMs = 3_600_000 } = {}) {
  const fd = lock ? fs.openSync(path.join(f.state, 'lock'), 'r') : null;
  const host = spawn(process.execPath, [hostScript, '--socket', f.socket, '--state', f.state, '--claude', claude, '--version', version, '--owner-grace-ms', String(ownerGraceMs), ...(agenthail ? ['--agenthail', agenthail] : [])], {
    env: { ...process.env, ...ownerEnv, FAKE_CLAUDE_DIR: f.claudeDir, ...env },
    stdio: lock ? ['ignore', 'ignore', 'pipe', fd] : ['ignore', 'ignore', 'pipe'],
  });
  if (lock) fs.closeSync(fd);
  hosts.push(host);
  f.hosts.push(host);
  host.stderrText = '';
  host.stderr.on('data', (chunk) => (host.stderrText += chunk));
  host.exited = new Promise((resolve) => host.on('exit', (code) => resolve(code)));
  if (!lock) return host;
  for (let i = 0; i < 200 && !host.stderrText.includes('listening'); i++) await sleep(25);
  return host;
}

// running matches Claude reporting that it is running a turn; the host calls a
// session busy as soon as it passes a message on, before Claude has read it.
function running(sessionId) {
  return (e) => e.sessionId === sessionId && e.kind === 'sdk' && e.message?.subtype === 'session_state_changed' && e.message.state === 'running';
}

class Client {
  constructor(socket) {
    this.next = 0;
    this.waiting = new Map();
    this.events = [];
    this.eventWaiters = [];
    this.conn = net.createConnection(socket);
    this.lines = readline.createInterface({ input: this.conn }).on('line', (line) => {
      const message = JSON.parse(line);
      if (message.event) {
        this.events.push(message.event);
        for (const waiter of [...this.eventWaiters]) waiter();
        return;
      }
      const pending = this.waiting.get(message.id);
      this.waiting.delete(message.id);
      if (message.error) pending.reject(Object.assign(new Error(message.error.message), { code: message.error.code }));
      else pending.resolve(message.result);
    });
    this.ready = new Promise((resolve, reject) => {
      this.conn.once('connect', resolve);
      this.conn.once('error', reject);
    });
  }

  async call(method, params = {}) {
    await this.ready;
    const id = ++this.next;
    const result = new Promise((resolve, reject) => this.waiting.set(id, { resolve, reject }));
    this.conn.write(JSON.stringify({ id, method, params }) + '\n');
    return result;
  }

  async event(match, ms = 10000) {
    const deadline = Date.now() + ms;
    for (;;) {
      const found = this.events.find(match);
      if (found) return found;
      if (Date.now() > deadline) throw new Error(`no matching event in ${JSON.stringify(this.events.map((e) => e.kind))}`);
      await new Promise((resolve) => {
        const waiter = () => {
          this.eventWaiters = this.eventWaiters.filter((w) => w !== waiter);
          resolve();
        };
        this.eventWaiters.push(waiter);
        setTimeout(waiter, 100);
      });
    }
  }

  close() {
    this.conn.destroy();
  }
}

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const transcript = (f, id) =>
  fs.existsSync(path.join(f.claudeDir, `${id}.jsonl`))
    ? fs.readFileSync(path.join(f.claudeDir, `${id}.jsonl`), 'utf8').split('\n').filter(Boolean).map((l) => JSON.parse(l))
    : [];
const turnResult = (sessionId, uuid) => (e) => e.sessionId === sessionId && e.kind === 'sdk' && e.message.type === 'result' && e.message.user_message_uuids?.includes(uuid);
const alive = (pid) => {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
};

test('a host started without the daemon lock exits', async () => {
  const f = fixture();
  const host = await startHost(f, { lock: false });
  assert.equal(await host.exited, 2);
  assert.match(host.stderrText, /runs only under the Agenthail daemon/);
  assert.ok(!fs.existsSync(f.socket));
});

test('a host that cannot listen exits with the reason', async () => {
  const f = fixture();
  f.socket = path.join(f.root, 'missing', 'h.sock');
  const host = await startHost(f);
  assert.equal(await host.exited, 2);
  assert.match(host.stderrText, /cannot listen on .*missing/);
});

test('open, send and stream a turn bound to the message uuid', async () => {
  const f = fixture();
  await startHost(f, { version: '1.2.3' });
  const c = new Client(f.socket);
  assert.deepEqual(await c.call('hello'), { protocol: 3, hostVersion: '1.2.3', pid: (await c.call('hello')).pid, closeStops: true });
  await c.call('subscribe', { after: 0 });
  const id = randomUUID();
  const opened = await c.call('open', { sessionId: id, cwd: f.cwd, permissionMode: 'acceptEdits', model: 'opus', effort: 'high', agent: 'reviewer', name: 'Review the parser' });
  assert.equal(opened.sessionId, id);
  assert.equal(opened.state, 'idle');
  assert.ok(opened.pid > 0);
  const spawnRecord = JSON.parse(fs.readFileSync(path.join(f.claudeDir, 'spawns.jsonl'), 'utf8').trim());
  assert.ok(spawnRecord.argv.includes(`--session-id=${id}`) || spawnRecord.argv.includes(id));
  assert.ok(spawnRecord.argv.some((a) => a.includes('acceptEdits')));
  for (const [flag, value] of [['--model', 'opus'], ['--effort', 'high'], ['--agent', 'reviewer'], ['--name', 'Review the parser']]) {
    const at = spawnRecord.argv.indexOf(flag);
    const passed = spawnRecord.argv.includes(`${flag}=${value}`) || (at >= 0 && spawnRecord.argv[at + 1] === value);
    assert.ok(passed, `${flag} ${value} in ${spawnRecord.argv.join(' ')}`);
  }
  assert.equal(spawnRecord.cwd, fs.realpathSync(f.cwd));

  const uuid = randomUUID();
  assert.deepEqual(await c.call('send', { sessionId: id, uuid, text: 'hello', origin: { kind: 'human' } }), { accepted: true, duplicate: false });
  await c.event(turnResult(id, uuid));
  const [line] = transcript(f, id);
  assert.equal(line.uuid, uuid);
  assert.equal(line.reply, 'echo:hello');
  assert.deepEqual(line.origin, { kind: 'human' });
  assert.ok(c.events.some((e) => e.kind === 'state' && e.state === 'busy'));
  const seqs = c.events.map((e) => e.seq);
  assert.deepEqual(seqs, [...seqs].sort((a, b) => a - b));
  assert.ok(!fs.existsSync(path.join(f.claudeDir, 'hooks.jsonl')), 'a host given no agenthail binary registered hooks');
  c.close();
});

for (const [setting, retained] of [['4', 4], ['5000', 4096], ['Infinity', 4096]]) {
  test(`AGENTHAIL_CLAUDE_HOST_MAX_EVENTS=${setting} retains the last ${retained} events`, async () => {
    const f = fixture();
    await startHost(f, { env: { AGENTHAIL_CLAUDE_HOST_MAX_EVENTS: setting, FAKE_CLAUDE_IDLE_AFTER_MS: '300' } });
    const c = new Client(f.socket);
    await c.call('subscribe');
    const id = randomUUID();
    await c.call('open', { sessionId: id, cwd: f.cwd });
    const uuid = randomUUID();
    await c.call('send', { sessionId: id, uuid, text: 'BURST 4200', origin: { kind: 'human' } });
    await c.event(turnResult(id, uuid));
    c.close();
    const late = new Client(f.socket);
    const start = await late.call('subscribe', { after: 0 });
    assert.equal(start.gap, true);
    await late.event((e) => e.sessionId === id && e.kind === 'sdk' && e.message?.subtype === 'session_state_changed' && e.message.state === 'idle');
    const replayed = late.events.filter((e) => e.seq <= start.seq);
    assert.equal(replayed.length, retained);
    assert.equal(replayed.at(-1).seq, start.seq);
    assert.deepEqual(late.events.slice(0, retained), replayed);
    late.close();
  });
}

test('each session is told who it is by the session-context hook, keyed by its Claude process', async () => {
  const f = fixture();
  const calls = path.join(f.root, 'agenthail-calls.jsonl');
  const agenthail = path.join(f.root, 'agenthail');
  fs.writeFileSync(
    agenthail,
    `#!${process.execPath}
const fs = require('node:fs');
const input = JSON.parse(fs.readFileSync(0, 'utf8'));
fs.appendFileSync(${JSON.stringify(calls)}, JSON.stringify({ args: process.argv.slice(2), input }) + '\\n');
if (input.prompt === 'FAIL') process.exit(1);
if (input.prompt === 'NULL') process.exit(process.stdout.write('null') && 0);
if (input.prompt === 'ARRAY') process.exit(process.stdout.write('[]') && 0);
process.stdout.write(JSON.stringify({ hookSpecificOutput: { hookEventName: input.hook_event_name, additionalContext: 'card for ' + input.hook_event_name } }));
`,
    { mode: 0o755 },
  );
  await startHost(f, { agenthail });
  const c = new Client(f.socket);
  await c.call('subscribe', { after: 0 });
  const id = randomUUID();
  const opened = await c.call('open', { sessionId: id, cwd: f.cwd });
  const sent = [];
  for (const text of ['hello', 'FAIL', 'NULL', 'ARRAY']) {
    const uuid = randomUUID();
    sent.push(uuid);
    await c.call('send', { sessionId: id, uuid, text, origin: { kind: 'human' } });
    await c.event(turnResult(id, uuid));
  }
  const peer = randomUUID();
  await c.call('send', { sessionId: id, uuid: peer, text: 'hello', origin: { kind: 'peer', from: randomUUID() } });
  await c.event(turnResult(id, peer));
  const all = fs.readFileSync(path.join(f.claudeDir, 'hooks.jsonl'), 'utf8').trim().split('\n').map((l) => JSON.parse(l));
  assert.ok(all.filter((r) => r.event === 'Stop').every((r) => JSON.stringify(r.output) === '{}'), 'a stop agenthail does not hold is let through');
  const recorded = all.filter((r) => r.event !== 'Stop');
  assert.deepEqual(
    recorded.map((r) => [r.event, r.output.hookSpecificOutput?.additionalContext ?? null]),
    [['UserPromptSubmit', 'card for UserPromptSubmit'], ['UserPromptSubmit', null], ['UserPromptSubmit', null], ['UserPromptSubmit', null], ['UserPromptSubmit', 'card for UserPromptSubmit']],
  );
  assert.deepEqual(
    recorded.map((r) => r.output).slice(0, 4),
    [{ hookSpecificOutput: { hookEventName: 'UserPromptSubmit', additionalContext: 'card for UserPromptSubmit' } }, {}, {}, {}],
  );
  const ran = fs.readFileSync(calls, 'utf8').trim().split('\n').map((l) => JSON.parse(l)).filter((r) => r.args[1] === 'session-context');
  assert.deepEqual(ran[0].args, ['hook', 'session-context', '--claude-pid', String(opened.pid)]);
  assert.equal(ran[0].input.session_id, id);
  assert.deepEqual(
    ran.map((r) => r.input.agenthail_message_uuid),
    [...sent, undefined],
    'each person message names the uuid Claude took; a peer message names none',
  );
  assert.ok(ran.every((r) => r.input.agenthail_tools === 'absent'), 'a session opened without the agenthail server says it has no agenthail tools');
  c.close();
});

test("a subagent is told it works inside the session and cannot end the session's turn in its name", async () => {
  const f = fixture();
  const calls = path.join(f.root, 'agenthail-calls.jsonl');
  const agenthail = path.join(f.root, 'agenthail');
  fs.writeFileSync(
    agenthail,
    `#!${process.execPath}
const fs = require('node:fs');
const input = JSON.parse(fs.readFileSync(0, 'utf8'));
fs.appendFileSync(${JSON.stringify(calls)}, JSON.stringify({ args: process.argv.slice(2), input }) + '\\n');
if (process.argv[3] !== 'subagent') process.exit(0);
if (input.hook_event_name === 'SubagentStart') process.stdout.write(JSON.stringify({ hookSpecificOutput: { hookEventName: 'SubagentStart', additionalContext: 'note for ' + input.agent_id } }));
if (input.hook_event_name === 'PreToolUse') process.stdout.write(JSON.stringify({ hookSpecificOutput: { hookEventName: 'PreToolUse', permissionDecision: 'deny', permissionDecisionReason: 'not in a subagent' } }));
`,
    { mode: 0o755 },
  );
  await startHost(f, { agenthail });
  const c = new Client(f.socket);
  await c.call('subscribe', { after: 0 });
  const id = randomUUID();
  await c.call('open', { sessionId: id, cwd: f.cwd });
  const uuid = randomUUID();
  await c.call('send', { sessionId: id, uuid, text: 'SUBAGENT', origin: { kind: 'human' } });
  await c.event(turnResult(id, uuid));
  assert.equal(transcript(f, id)[0].reply, `subagent:${JSON.stringify({ told: ['note for fake-subagent'], reached: ['from the session'] })}`, "only the session's own end of turn reaches Agenthail");
  const ran = fs.readFileSync(calls, 'utf8').trim().split('\n').map((l) => JSON.parse(l)).filter((r) => r.args[1] === 'subagent');
  assert.deepEqual(
    ran.map((r) => [r.args, r.input.hook_event_name, r.input.agent_id]),
    [
      [['hook', 'subagent', '--host'], 'SubagentStart', 'fake-subagent'],
      [['hook', 'subagent', '--host'], 'PreToolUse', 'fake-subagent'],
    ],
    "the session's own tool call does not run the subagent hook",
  );
  c.close();
});

test('the hooks of a session whose agenthail server failed to attach say it has no agenthail tools', async () => {
  const f = fixture();
  const calls = path.join(f.root, 'agenthail-calls.jsonl');
  const agenthail = path.join(f.root, 'agenthail');
  fs.writeFileSync(
    agenthail,
    `#!${process.execPath}
const fs = require('node:fs');
const input = JSON.parse(fs.readFileSync(0, 'utf8'));
fs.appendFileSync(${JSON.stringify(calls)}, JSON.stringify({ args: process.argv.slice(2), input }) + '\\n');
process.stdout.write('{}');
`,
    { mode: 0o755 },
  );
  await startHost(f, { agenthail, env: { FAKE_CLAUDE_MCP_SET_ERROR: 'connection refused' } });
  const c = new Client(f.socket);
  await c.call('subscribe', { after: 0 });
  const id = randomUUID();
  const opened = await c.call('open', { sessionId: id, cwd: f.cwd, mcp: { url: 'http://127.0.0.1:7412/mcp', token: 'ahs_first' } });
  assert.match(opened.mcpError, /connection refused/);
  const uuid = randomUUID();
  await c.call('send', { sessionId: id, uuid, text: 'hello', origin: { kind: 'human' } });
  await c.event(turnResult(id, uuid));
  const ran = fs.readFileSync(calls, 'utf8').trim().split('\n').map((l) => JSON.parse(l)).filter((r) => r.input.hook_event_name !== 'SessionStart');
  assert.deepEqual(ran.map((r) => [r.input.hook_event_name, r.input.agenthail_tools]), [['UserPromptSubmit', 'absent']]);
  c.close();
});

test('a host and its Claude exit once the test process that owns them is gone', async () => {
  const f = fixture();
  const owner = spawn('sleep', ['60'], { stdio: 'ignore' });
  after(() => owner.kill('SIGKILL'));
  const host = await startHost(f, { env: { AGENTHAIL_TEST_OWNER_PIDS: String(owner.pid), FAKE_CLAUDE_OUTLIVES_INPUT: '1' } });
  const c = new Client(f.socket);
  const opened = await c.call('open', { sessionId: randomUUID(), cwd: f.cwd });
  c.close();
  owner.kill('SIGKILL');
  assert.equal(await host.exited, 1);
  for (let i = 0; i < 100 && alive(opened.pid); i++) await sleep(50);
  assert.ok(!alive(opened.pid), `fake Claude ${opened.pid} outlived its owner`);
});

test('every session opens with consent to bypassPermissions and asks the host about tools', async () => {
  const f = fixture();
  await startHost(f);
  const c = new Client(f.socket);
  for (const permissionMode of ['bypassPermissions', 'acceptEdits']) {
    await c.call('open', { sessionId: randomUUID(), cwd: f.cwd, permissionMode });
  }
  const spawns = fs.readFileSync(path.join(f.claudeDir, 'spawns.jsonl'), 'utf8').trim().split('\n').map((l) => JSON.parse(l));
  assert.equal(spawns.length, 2);
  for (const [i, mode] of ['bypassPermissions', 'acceptEdits'].entries()) {
    const argv = spawns[i].argv;
    assert.ok(argv.some((a) => a.includes(mode)), argv.join(' '));
    assert.ok(argv.includes('--allow-dangerously-skip-permissions'), argv.join(' '));
    assert.ok(argv.includes('--permission-prompt-tool=stdio'), argv.join(' '));
  }
  c.close();
});

test('a session opened with its agenthail credential gets the agenthail MCP server over the control channel, never in argv or env, and a new credential replaces it live', async () => {
  const f = fixture();
  await startHost(f);
  const c = new Client(f.socket);
  const id = randomUUID();
  const url = 'http://127.0.0.1:7412/mcp';
  await assert.rejects(c.call('open', { sessionId: id, cwd: f.cwd, mcp: { url: 'file:///x', token: 't' } }), /agenthail server url/);
  await c.call('open', { sessionId: id, cwd: f.cwd, mcp: { url, token: 'ahs_first' } });
  const [spawned] = fs.readFileSync(path.join(f.claudeDir, 'spawns.jsonl'), 'utf8').trim().split('\n').map((l) => JSON.parse(l));
  const flag = (name) => {
    const inline = spawned.argv.find((a) => a.startsWith(`${name}=`));
    if (inline !== undefined) return inline.slice(name.length + 1);
    const at = spawned.argv.indexOf(name);
    return at >= 0 ? spawned.argv[at + 1] : undefined;
  };
  assert.equal(flag('--mcp-config'), undefined, spawned.argv.join(' '));
  assert.ok(!spawned.argv.some((a) => a.includes('ahs_first')), 'the credential is not in argv');
  assert.ok(!spawned.envValues.some((v) => v.includes('ahs_first')), 'the credential is not in the environment');
  assert.equal(flag('--allowedTools'), 'mcp__agenthail', spawned.argv.join(' '));
  const sets = () => fs.readFileSync(path.join(f.claudeDir, 'controls.jsonl'), 'utf8').trim().split('\n').map((l) => JSON.parse(l)).filter((r) => r.subtype === 'mcp_set_servers');
  const [first] = sets();
  const server = first?.servers.agenthail;
  assert.ok(server?.type === 'http' && server.url === url && server.timeout === 3_700_000, 'the agenthail server is an http server at the daemon url');
  assert.ok(server.headers?.Authorization === 'Bearer ahs_first', 'the agenthail server carries the session credential');
  await c.call('open', { sessionId: id, cwd: f.cwd, mcp: { url, token: 'ahs_first' } });
  await c.call('open', { sessionId: id, cwd: f.cwd, mcp: { url, token: 'ahs_second' } });
  const controls = sets();
  assert.equal(controls.length, 2);
  assert.ok(controls[1].servers.agenthail.headers.Authorization === 'Bearer ahs_second', 'the live swap carries the new credential');
  c.close();
});

test('reconnectAgenthail reconnects the agenthail server only in sessions where Claude no longer has it connected', async () => {
  const f = fixture();
  const statusFile = path.join(f.cwd, 'mcp-status');
  fs.writeFileSync(statusFile, 'connected');
  await startHost(f, { env: { FAKE_CLAUDE_MCP_STATUS_FILE: statusFile } });
  const c = new Client(f.socket);
  const attached = randomUUID();
  const bare = randomUUID();
  await c.call('open', { sessionId: attached, cwd: f.cwd, mcp: { url: 'http://127.0.0.1:7412/mcp', token: 'ahs_first' } });
  await c.call('open', { sessionId: bare, cwd: f.cwd });
  const reconnects = () => fs.readFileSync(path.join(f.claudeDir, 'controls.jsonl'), 'utf8').trim().split('\n').map((l) => JSON.parse(l)).filter((r) => r.subtype === 'mcp_reconnect');
  assert.deepEqual(await c.call('reconnectAgenthail'), { reconnected: [], failed: [] }, 'a connected server is left alone');
  assert.equal(reconnects().length, 0);
  fs.writeFileSync(statusFile, 'failed');
  assert.deepEqual(await c.call('reconnectAgenthail'), { reconnected: [attached], failed: [] });
  const [reconnect] = reconnects();
  assert.equal(reconnect.sessionId, attached);
  assert.equal(reconnect.serverName, 'agenthail');
  fs.writeFileSync(statusFile, 'disabled');
  assert.deepEqual(await c.call('reconnectAgenthail'), { reconnected: [], failed: [] }, 'a server the person turned off stays off');
  assert.equal(reconnects().length, 1);
  c.close();
});

test('reconnectAgenthail reports each session it could not reconnect and still reconnects the others', async () => {
  const f = fixture();
  const statusFile = path.join(f.cwd, 'mcp-status');
  fs.writeFileSync(statusFile, 'failed');
  await startHost(f, { env: { FAKE_CLAUDE_MCP_STATUS_FILE: statusFile, FAKE_CLAUDE_MCP_RECONNECT_ERROR: 'still refused' } });
  const c = new Client(f.socket);
  const ids = [randomUUID(), randomUUID()];
  for (const id of ids) await c.call('open', { sessionId: id, cwd: f.cwd, mcp: { url: 'http://127.0.0.1:7412/mcp', token: `ahs_${id.slice(0, 4)}` } });
  const result = await c.call('reconnectAgenthail');
  assert.deepEqual(result.reconnected, []);
  assert.deepEqual(result.failed.map((failure) => failure.id).sort(), [...ids].sort());
  assert.ok(result.failed.every((failure) => /still refused/.test(failure.error)), JSON.stringify(result));
  c.close();
});

test('a session takes no message and no other credential until its own agenthail server is attached, and the last credential asked for wins', async () => {
  const f = fixture();
  await startHost(f, { env: { FAKE_CLAUDE_INITIALIZE_MS: '150', FAKE_CLAUDE_MCP_SET_MS: '300' } });
  const c = new Client(f.socket);
  const id = randomUUID();
  const url = 'http://127.0.0.1:7412/mcp';
  const opening = c.call('open', { sessionId: id, cwd: f.cwd, mcp: { url, token: 'ahs_first' } });
  await sleep(50);
  const sent = c.call('send', { sessionId: id, uuid: randomUUID(), text: 'hello' });
  const replaced = c.call('replaceMcp', { sessionId: id, mcp: { url, token: 'ahs_second' } });
  const reopened = c.call('open', { sessionId: id, cwd: f.cwd, mcp: { url, token: 'ahs_third' } });
  await Promise.all([opening, sent, replaced, reopened]);
  const order = fs.readFileSync(path.join(f.claudeDir, 'order.jsonl'), 'utf8').trim().split('\n').map((l) => JSON.parse(l));
  const firstUser = order.findIndex((e) => e.kind === 'user');
  assert.ok(firstUser > 0 && order[0].kind === 'mcp' && order[0].authorization === 'Bearer ahs_first', JSON.stringify(order));
  assert.equal(order.filter((e) => e.kind === 'mcp').at(-1).authorization, 'Bearer ahs_third', JSON.stringify(order));
  c.close();
});

test('a Claude that exits while its agenthail server is attached fails to open instead of reporting ready', async () => {
  const f = fixture();
  await startHost(f, { env: { FAKE_CLAUDE_MCP_SET_EXIT: '1' } });
  const c = new Client(f.socket);
  const id = randomUUID();
  await assert.rejects(c.call('open', { sessionId: id, cwd: f.cwd, mcp: { url: 'http://127.0.0.1:7412/mcp', token: 'ahs_first' } }), /exited while starting/);
  for (let i = 0; i < 100 && (await c.call('list')).sessions.some((s) => s.sessionId === id); i++) await sleep(20);
  assert.ok(!(await c.call('list')).sessions.some((s) => s.sessionId === id), 'the session is not listed');
  c.close();
});

test('a new credential that the agenthail server refuses is reported, not taken as replaced', async () => {
  const f = fixture();
  await startHost(f, { env: { FAKE_CLAUDE_MCP_SET_ERROR: 'connection refused' } });
  const c = new Client(f.socket);
  const id = randomUUID();
  const url = 'http://127.0.0.1:7412/mcp';
  const opened = await c.call('open', { sessionId: id, cwd: f.cwd, mcp: { url, token: 'ahs_first' } });
  assert.match(opened.mcpError, /connection refused/, 'a server refused at open is reported');
  const reopened = await c.call('open', { sessionId: id, cwd: f.cwd, mcp: { url, token: 'ahs_second' } });
  assert.match(reopened.mcpError, /connection refused/);
  await assert.rejects(c.call('replaceMcp', { sessionId: id, mcp: { url, token: 'ahs_third' } }), /connection refused/);
  const again = await c.call('open', { sessionId: id, cwd: f.cwd, mcp: { url, token: 'ahs_second' } });
  assert.match(again.mcpError, /connection refused/, 'a failed swap is retried, not remembered as done');
  c.close();
});

test('a session opened in the default Claude config root runs its Claude with CLAUDE_CONFIG_DIR unset, whatever the host was started with', async () => {
  const f = fixture();
  const home = path.join(f.cwd, 'home');
  fs.mkdirSync(path.join(home, '.claude'), { recursive: true });
  await startHost(f, { env: { HOME: home, CLAUDE_CONFIG_DIR: path.join(f.cwd, 'claude-other') } });
  const c = new Client(f.socket);
  await c.call('open', { sessionId: randomUUID(), cwd: f.cwd, configDir: path.join(home, '.claude') });
  await c.call('commands', { cwd: f.cwd, configDir: path.join(home, '.claude') });
  const spawned = fs.readFileSync(path.join(f.claudeDir, 'spawns.jsonl'), 'utf8').trim().split('\n').map((l) => JSON.parse(l));
  assert.equal(spawned.length, 2);
  assert.deepEqual(spawned.map((s) => s.configDir), [null, null]);
  c.close();
});

test('a session opened in a Claude config root runs its Claude there', async () => {
  const f = fixture();
  await startHost(f);
  const c = new Client(f.socket);
  const root = path.join(f.cwd, 'claude-work');
  const resumed = randomUUID();
  await c.call('open', { resume: resumed, cwd: f.cwd, configDir: root });
  await c.call('open', { sessionId: randomUUID(), cwd: f.cwd });
  const [inRoot, primary] = fs.readFileSync(path.join(f.claudeDir, 'spawns.jsonl'), 'utf8').trim().split('\n').map((l) => JSON.parse(l));
  assert.equal(inRoot.sessionId, resumed);
  assert.equal(inRoot.configDir, root);
  assert.equal(primary.configDir, process.env.CLAUDE_CONFIG_DIR ?? null);
  c.close();
});

test('every session the host opens has the task tools unless the host turns them off', async () => {
  const on = fixture();
  await startHost(on, { env: { CLAUDE_CODE_ENABLE_TODO_TOOLS: undefined } });
  const c = new Client(on.socket);
  await c.call('open', { sessionId: randomUUID(), cwd: on.cwd });
  await c.call('open', { resume: randomUUID(), cwd: on.cwd });
  const spawned = fs.readFileSync(path.join(on.claudeDir, 'spawns.jsonl'), 'utf8').trim().split('\n').map((l) => JSON.parse(l));
  assert.deepEqual(spawned.map((s) => s.todoTools), ['1', '1']);
  c.close();

  const off = fixture();
  await startHost(off, { env: { CLAUDE_CODE_ENABLE_TODO_TOOLS: '0' } });
  const d = new Client(off.socket);
  await d.call('open', { sessionId: randomUUID(), cwd: off.cwd });
  const [kept] = fs.readFileSync(path.join(off.claudeDir, 'spawns.jsonl'), 'utf8').trim().split('\n').map((l) => JSON.parse(l));
  assert.equal(kept.todoTools, '0');
  d.close();
});

test('each hosted Claude is told the conversation the host opened, so a Claude its tools start is not taken for it', async () => {
  const f = fixture();
  await startHost(f, { env: { AGENTHAIL_CLAUDE_HOSTED: 'outer-conversation' } });
  const c = new Client(f.socket);
  const opened = randomUUID();
  const resumed = randomUUID();
  await c.call('open', { sessionId: opened, cwd: f.cwd });
  await c.call('open', { resume: resumed, cwd: f.cwd });
  const spawned = fs.readFileSync(path.join(f.claudeDir, 'spawns.jsonl'), 'utf8').trim().split('\n').map((l) => JSON.parse(l));
  assert.deepEqual(spawned.map((s) => s.hosted), [opened, resumed]);
  c.close();
});

test("every session runs with Claude Code's system prompt and the terminal's settings", async () => {
  const f = fixture();
  await startHost(f);
  const c = new Client(f.socket);
  await c.call('open', { sessionId: randomUUID(), cwd: f.cwd });
  await c.call('open', { resume: randomUUID(), cwd: f.cwd });
  const spawns = fs.readFileSync(path.join(f.claudeDir, 'spawns.jsonl'), 'utf8').trim().split('\n').map((l) => JSON.parse(l));
  for (const spawn of spawns) assert.ok(spawn.argv.includes('--setting-sources=user,project,local'), spawn.argv.join(' '));
  const inits = fs.readFileSync(path.join(f.claudeDir, 'initialize.jsonl'), 'utf8').trim().split('\n').map((l) => JSON.parse(l));
  assert.equal(inits.length, 2);
  for (const init of inits) assert.equal(init.systemPrompt, null, 'a session that sends its own system prompt replaces Claude Code\'s');
  c.close();
});

test('logs returns what an open session wrote to stderr', async () => {
  const f = fixture();
  await startHost(f);
  const c = new Client(f.socket);
  const id = randomUUID();
  const opened = await c.call('open', { sessionId: id, cwd: f.cwd });
  let logs;
  for (let i = 0; i < 200; i++) {
    logs = await c.call('logs', { sessionId: id });
    if (logs.stderr.includes('started')) break;
    await sleep(25);
  }
  assert.equal(logs.sessionId, id);
  assert.equal(logs.pid, opened.pid);
  assert.match(logs.stderr, new RegExp(`fake-claude: session ${id} started`));
  await c.call('close', { sessionId: id });
  await assert.rejects(c.call('logs', { sessionId: id }), { code: 'not_open' });
  c.close();
});

test('a peer message keeps its text and carries the sender as origin', async () => {
  const f = fixture();
  await startHost(f);
  const c = new Client(f.socket);
  await c.call('subscribe');
  const id = randomUUID();
  await c.call('open', { sessionId: id, cwd: f.cwd });
  const uuid = randomUUID();
  const text = '<cross-session-message from="x">hi</cross-session-message>';
  await c.call('send', { sessionId: id, uuid, text, origin: { kind: 'peer', from: 'claude:abc', name: 'sender' }, priority: 'next' });
  await c.event(turnResult(id, uuid));
  const [line] = transcript(f, id);
  assert.equal(line.text, text);
  assert.deepEqual(line.origin, { kind: 'peer', from: 'claude:abc', name: 'sender' });
  assert.equal(line.priority, 'next');
  await assert.rejects(c.call('send', { sessionId: id, uuid: randomUUID(), text: 'x', origin: { kind: 'robot' } }), { code: 'invalid' });
  c.close();
});

test('a duplicate uuid runs once', async () => {
  const f = fixture();
  await startHost(f);
  const c = new Client(f.socket);
  await c.call('subscribe');
  const id = randomUUID();
  await c.call('open', { sessionId: id, cwd: f.cwd });
  const uuid = randomUUID();
  await c.call('send', { sessionId: id, uuid, text: 'once' });
  assert.deepEqual(await c.call('send', { sessionId: id, uuid, text: 'once' }), { accepted: true, duplicate: true });
  await c.event(turnResult(id, uuid));
  const second = randomUUID();
  await c.call('send', { sessionId: id, uuid: second, text: 'after' });
  await c.event(turnResult(id, second));
  assert.deepEqual(transcript(f, id).map((l) => l.text), ['once', 'after']);
  c.close();
});

test("an open's preface reaches Claude with the first prompt, after the session card, once", async () => {
  const f = fixture();
  const agenthail = path.join(f.root, 'agenthail');
  fs.writeFileSync(
    agenthail,
    `#!${process.execPath}
const input = JSON.parse(require('node:fs').readFileSync(0, 'utf8'));
process.stdout.write(JSON.stringify({ hookSpecificOutput: { hookEventName: input.hook_event_name, additionalContext: 'card' } }));
`,
    { mode: 0o755 },
  );
  await startHost(f, { agenthail });
  const c = new Client(f.socket);
  await c.call('subscribe');
  const id = randomUUID();
  await c.call('open', { sessionId: id, cwd: f.cwd, preface: '[agenthail] Your folder moved.' });
  const uuid = randomUUID();
  await c.call('send', { sessionId: id, uuid, text: 'first' });
  await c.event(turnResult(id, uuid));
  const peer = randomUUID();
  await c.call('send', { sessionId: id, uuid: peer, text: 'second', origin: { kind: 'peer', from: randomUUID() } });
  await c.event(turnResult(id, peer));
  const hooked = fs.readFileSync(path.join(f.claudeDir, 'hooks.jsonl'), 'utf8').trim().split('\n').map((l) => JSON.parse(l)).filter((r) => r.event !== 'Stop');
  assert.deepEqual(
    hooked.map((r) => [r.event, r.output.hookSpecificOutput?.additionalContext]),
    [['UserPromptSubmit', 'card\n\n[agenthail] Your folder moved.'], ['UserPromptSubmit', 'card']],
  );
  assert.deepEqual(transcript(f, id).map((l) => l.text), ['first', 'second']);
  c.close();
});

test('a host without the agenthail command still gives an open its preface', async () => {
  const f = fixture();
  await startHost(f);
  const c = new Client(f.socket);
  await c.call('subscribe');
  const id = randomUUID();
  await c.call('open', { sessionId: id, cwd: f.cwd, preface: '[agenthail] Your folder moved.' });
  const uuid = randomUUID();
  await c.call('send', { sessionId: id, uuid, text: 'first' });
  await c.event(turnResult(id, uuid));
  const hooked = fs.readFileSync(path.join(f.claudeDir, 'hooks.jsonl'), 'utf8').trim().split('\n').map((l) => JSON.parse(l));
  assert.deepEqual(hooked.map((r) => [r.event, r.output]), [['UserPromptSubmit', { hookSpecificOutput: { hookEventName: 'UserPromptSubmit', additionalContext: '[agenthail] Your folder moved.' } }]]);
  c.close();
});

test('an open session whose folder was removed is still reached and takes messages', async () => {
  const f = fixture();
  await startHost(f);
  const c = new Client(f.socket);
  await c.call('subscribe');
  const id = randomUUID();
  const cwd = path.join(f.root, 'removed');
  fs.mkdirSync(cwd);
  const opened = await c.call('open', { sessionId: id, cwd });
  fs.rmSync(cwd, { recursive: true });
  assert.equal((await c.call('open', { resume: id, cwd })).pid, opened.pid);
  const uuid = randomUUID();
  await c.call('send', { sessionId: id, uuid, text: 'still here' });
  await c.event(turnResult(id, uuid));
  await assert.rejects(c.call('open', { sessionId: randomUUID(), cwd }), { code: 'invalid' });
  c.close();
});

async function openPending(f, c, text) {
  const id = randomUUID();
  await c.call('open', { sessionId: id, cwd: f.cwd });
  const uuid = randomUUID();
  await c.call('send', { sessionId: id, uuid, text });
  const opened = await c.event((e) => e.kind === 'request_opened' && e.sessionId === id);
  return { id, uuid, request: opened.request };
}

test('a permission request waits in the listing until a person allows it', async () => {
  const f = fixture();
  await startHost(f);
  const c = new Client(f.socket);
  await c.call('subscribe');
  const { id, uuid, request } = await openPending(f, c, 'TOOL');
  assert.equal(request.tool, 'Bash');
  assert.equal(request.kind, 'approval');
  assert.equal(request.toolUseId, 'toolu_fake');
  assert.equal(request.title, 'Claude wants to run true');
  assert.deepEqual(request.input, { command: 'true' });
  assert.equal(request.alwaysAllow, false);
  await sleep(300);
  const listed = (await c.call('list')).sessions.find((s) => s.sessionId === id);
  assert.equal(listed.state, 'busy');
  assert.deepEqual(listed.requests.map((r) => r.requestId), [request.requestId]);
  await assert.rejects(c.call('respond', { sessionId: id, requestId: request.requestId, decision: { behavior: 'allow', always: true } }), { code: 'invalid' });
  assert.deepEqual(await c.call('respond', { sessionId: id, requestId: request.requestId, decision: { behavior: 'allow' } }), { outcome: 'allowed' });
  await c.event(turnResult(id, uuid));
  assert.equal(transcript(f, id)[0].reply, 'tool:allow:');
  assert.equal((await c.event((e) => e.kind === 'request_resolved')).outcome, 'allowed');
  assert.deepEqual((await c.call('list')).sessions.find((s) => s.sessionId === id).requests, []);
  await assert.rejects(c.call('respond', { sessionId: id, requestId: request.requestId, decision: { behavior: 'allow' } }), { code: 'stale' });
  c.close();
});

test('a denial carries its reason and always-allow applies the suggested rule', async () => {
  const f = fixture();
  await startHost(f);
  const c = new Client(f.socket);
  await c.call('subscribe');
  const denied = await openPending(f, c, 'TOOL');
  await c.call('respond', { sessionId: denied.id, requestId: denied.request.requestId, decision: { behavior: 'deny', message: 'not now' } });
  await c.event(turnResult(denied.id, denied.uuid));
  assert.equal(transcript(f, denied.id)[0].reply, 'tool:deny:not now');

  const always = await openPending(f, c, 'TOOL ALWAYS');
  assert.equal(always.request.alwaysAllow, true);
  assert.deepEqual(await c.call('respond', { sessionId: always.id, requestId: always.request.requestId, decision: { behavior: 'allow', always: true } }), { outcome: 'allowed_always' });
  await c.event(turnResult(always.id, always.uuid));
  assert.equal(transcript(f, always.id)[0].reply, 'tool:allow::always');
  c.close();
});

test('a question is answered with an answer to each of its questions', async () => {
  const f = fixture();
  await startHost(f);
  const c = new Client(f.socket);
  await c.call('subscribe');
  const { id, uuid, request } = await openPending(f, c, 'QUESTION');
  assert.equal(request.kind, 'question');
  assert.deepEqual(request.questions, [{ question: 'Which color?', header: 'Color', multiSelect: false, options: [{ label: 'Red', description: 'Warm' }, { label: 'Blue', description: 'Cool' }] }]);
  const respond = (decision) => c.call('respond', { sessionId: id, requestId: request.requestId, decision });
  await assert.rejects(respond({ behavior: 'allow' }), { code: 'invalid' });
  await assert.rejects(respond({ behavior: 'allow', answers: {} }), { code: 'invalid' });
  await assert.rejects(respond({ behavior: 'allow', answers: { 'Which color?': 'Blue', 'Which size?': 'Big' } }), { code: 'invalid' });
  assert.deepEqual(await respond({ behavior: 'allow', answers: { 'Which color?': 'Blue' } }), { outcome: 'answered' });
  await c.event(turnResult(id, uuid));
  assert.equal(transcript(f, id)[0].reply, 'question:allow:{"Which color?":"Blue"}');
  c.close();
});

test("a session with Agenthail's tools is told to ask with agenthail_ask, and nothing is held", async () => {
  const f = fixture();
  await startHost(f);
  const c = new Client(f.socket);
  await c.call('subscribe');
  const id = randomUUID();
  await c.call('open', { sessionId: id, cwd: f.cwd, mcp: { url: 'http://127.0.0.1:7412/mcp', token: 'ahs_first' } });
  const uuid = randomUUID();
  await c.call('send', { sessionId: id, uuid, text: 'QUESTION' });
  await c.event(turnResult(id, uuid));
  const reply = transcript(f, id)[0].reply;
  assert.match(reply, /^question:deny:Agenthail did not show this to the person\. Ask with agenthail_ask instead/);
  assert.deepEqual((await c.call('list')).sessions.find((s) => s.sessionId === id)?.pending ?? [], []);
  c.close();
});

test("an MCP server's form is answered with a value for its fields", async () => {
  const f = fixture();
  await startHost(f);
  const c = new Client(f.socket);
  await c.call('subscribe');
  const { id, uuid, request } = await openPending(f, c, 'ELICIT');
  assert.equal(request.kind, 'input');
  assert.deepEqual(request.elicitation, {
    server: 'deploy',
    message: 'Where should this deploy?',
    mode: 'form',
    fields: [
      { name: 'env', title: 'Environment', description: '', type: 'string', required: true, multiSelect: false, options: [{ value: 'staging', label: 'Staging' }, { value: 'prod', label: 'Production' }] },
      { name: 'replicas', title: 'Replicas', description: '', type: 'integer', required: false, multiSelect: false, default: 2 },
      { name: 'notify', title: 'Notify the team', description: '', type: 'boolean', required: false, multiSelect: false },
      { name: 'regions', title: 'Regions', description: '', type: 'string', required: false, multiSelect: true, options: [{ value: 'us', label: 'US' }, { value: 'eu', label: 'EU' }] },
      { name: 'note', title: '', description: 'Why now', type: 'string', required: false, multiSelect: false },
    ],
  });
  const respond = (decision) => c.call('respond', { sessionId: id, requestId: request.requestId, decision });
  await assert.rejects(respond({ behavior: 'allow' }), { code: 'invalid' });
  await assert.rejects(respond({ behavior: 'allow', content: { env: 'dev' } }), { code: 'invalid' });
  await assert.rejects(respond({ behavior: 'allow', content: { env: 'prod', replicas: 1.5 } }), { code: 'invalid' });
  await assert.rejects(respond({ behavior: 'allow', content: { env: 'prod', regions: ['mars'] } }), { code: 'invalid' });
  await assert.rejects(respond({ behavior: 'allow', content: { env: 'prod', other: 'x' } }), { code: 'invalid' });
  await assert.rejects(respond({ behavior: 'allow', answers: { env: 'prod' } }), { code: 'invalid' });
  const content = { env: 'prod', replicas: 3, notify: true, regions: ['us', 'eu'], note: 'release' };
  assert.deepEqual(await respond({ behavior: 'allow', content }), { outcome: 'accepted' });
  await c.event(turnResult(id, uuid));
  assert.equal(transcript(f, id)[0].reply, `elicit:accept:${JSON.stringify(content)}`);
  c.close();
});

test("an MCP server's link is accepted without content, and a request is declined", async () => {
  const f = fixture();
  await startHost(f);
  const c = new Client(f.socket);
  await c.call('subscribe');
  const link = await openPending(f, c, 'ELICIT URL');
  assert.deepEqual(link.request.elicitation, { server: 'docs', message: 'Sign in to docs', mode: 'url', url: 'https://example.com/auth' });
  await assert.rejects(c.call('respond', { sessionId: link.id, requestId: link.request.requestId, decision: { behavior: 'allow', content: {} } }), { code: 'invalid' });
  assert.deepEqual(await c.call('respond', { sessionId: link.id, requestId: link.request.requestId, decision: { behavior: 'allow' } }), { outcome: 'accepted' });
  await c.event(turnResult(link.id, link.uuid));
  assert.equal(transcript(f, link.id)[0].reply, 'elicit:accept:null');

  const form = await openPending(f, c, 'ELICIT');
  assert.deepEqual(await c.call('respond', { sessionId: form.id, requestId: form.request.requestId, decision: { behavior: 'deny' } }), { outcome: 'declined' });
  await c.event(turnResult(form.id, form.uuid));
  assert.equal(transcript(f, form.id)[0].reply, 'elicit:decline:null');

  const tool = await openPending(f, c, 'TOOL');
  await assert.rejects(c.call('respond', { sessionId: tool.id, requestId: tool.request.requestId, decision: { behavior: 'allow', content: {} } }), { code: 'invalid' });
  c.close();
});

test("closing a session with an MCP server's request open cancels it for Claude", async () => {
  const f = fixture();
  await startHost(f);
  const c = new Client(f.socket);
  await c.call('subscribe');
  const { id, request } = await openPending(f, c, 'ELICIT');
  await c.call('close', { sessionId: id });
  assert.equal((await c.event((e) => e.kind === 'request_resolved' && e.requestId === request.requestId)).outcome, 'ended');
  // Close interrupts the turn as it ends the request, so Claude has either
  // been told cancel or cancelled the request on the interrupt; it is never
  // answered.
  assert.match(transcript(f, id)[0].reply, /^elicit:(cancel|cancelled):null$/);
  c.close();
});

test('a request answered for another session or one never asked is refused', async () => {
  const f = fixture();
  await startHost(f);
  const c = new Client(f.socket);
  await c.call('subscribe');
  const { id, request } = await openPending(f, c, 'TOOL');
  const other = randomUUID();
  await c.call('open', { sessionId: other, cwd: f.cwd });
  await assert.rejects(c.call('respond', { sessionId: other, requestId: request.requestId, decision: { behavior: 'allow' } }), { code: 'stale' });
  await assert.rejects(c.call('respond', { sessionId: randomUUID(), requestId: request.requestId, decision: { behavior: 'allow' } }), { code: 'not_open' });
  await assert.rejects(c.call('respond', { sessionId: id, requestId: randomUUID(), decision: { behavior: 'allow' } }), { code: 'stale' });
  await assert.rejects(c.call('respond', { sessionId: id, requestId: request.requestId, decision: { behavior: 'maybe' } }), { code: 'invalid' });
  assert.equal((await c.call('list')).sessions.find((s) => s.sessionId === id).requests.length, 1);
  c.close();
});

test('an interrupt withdraws an open request', async () => {
  const f = fixture();
  await startHost(f);
  const c = new Client(f.socket);
  await c.call('subscribe');
  const { id, uuid, request } = await openPending(f, c, 'TOOL');
  await c.call('interrupt', { sessionId: id });
  assert.equal((await c.event((e) => e.kind === 'request_resolved' && e.requestId === request.requestId)).outcome, 'withdrawn');
  await c.event(turnResult(id, uuid));
  await assert.rejects(c.call('respond', { sessionId: id, requestId: request.requestId, decision: { behavior: 'allow' } }), { code: 'stale' });
  c.close();
});

test('a request does not outlive its host', async () => {
  const f = fixture();
  const first = await startHost(f);
  const c = new Client(f.socket);
  await c.call('subscribe');
  const { id, request } = await openPending(f, c, 'TOOL');
  const { pid } = (await c.call('list')).sessions.find((s) => s.sessionId === id);
  first.kill('SIGKILL');
  await first.exited;
  c.close();
  for (let i = 0; i < 100 && alive(pid); i++) await sleep(50);
  assert.ok(!alive(pid), 'Claude exits once nobody can answer its prompt');
  await startHost(f);
  const d = new Client(f.socket);
  assert.deepEqual((await d.call('list')).sessions, []);
  await d.call('open', { resume: id, cwd: f.cwd });
  await assert.rejects(d.call('respond', { sessionId: id, requestId: request.requestId, decision: { behavior: 'allow' } }), { code: 'stale' });
  d.close();
});

test('a model prefix sends every model as its wire id under the prefix while the session reports the model it was given', async () => {
  const f = fixture();
  await startHost(f);
  const c = new Client(f.socket);
  const id = randomUUID();
  const opened = await c.call('open', { sessionId: id, cwd: f.cwd, modelPrefix: 'storyboard' });
  assert.equal(opened.model, '');
  assert.equal(opened.modelPrefix, 'storyboard');
  assert.equal((await c.call('setModel', { sessionId: id, model: 'sonnet' })).model, 'sonnet');
  assert.equal((await c.call('setModelPrefix', { sessionId: id, modelPrefix: '' })).modelPrefix, '');
  await assert.rejects(c.call('setModelPrefix', { sessionId: id, modelPrefix: 'a/b' }), { code: 'invalid' });
  const controls = fs.readFileSync(path.join(f.claudeDir, 'controls.jsonl'), 'utf8').trim().split('\n').map((l) => JSON.parse(l));
  assert.deepEqual(controls.filter((r) => r.subtype === 'set_model').map((r) => r.model ?? null), ['storyboard/claude-opus-5-5', 'storyboard/claude-sonnet-5-5', 'sonnet']);
  await c.call('close', { sessionId: id });
  c.close();
});

test("an open's env reaches Claude over the host's own and a resume can drop it", async () => {
  const f = fixture();
  await startHost(f, { env: { ANTHROPIC_BASE_URL: 'http://host.example' } });
  const c = new Client(f.socket);
  const id = randomUUID();
  await assert.rejects(c.call('open', { sessionId: id, cwd: f.cwd, env: { 'BAD NAME': 'x' } }), { code: 'invalid' });
  await assert.rejects(c.call('open', { sessionId: id, cwd: f.cwd, env: { ANTHROPIC_BASE_URL: 1 } }), { code: 'invalid' });
  await c.call('open', { sessionId: id, cwd: f.cwd, env: { ANTHROPIC_BASE_URL: 'http://pool.example:8317', ANTHROPIC_CUSTOM_HEADERS: 'X-Agenthail-Session: a\nX-Agenthail-Role: main' } });
  await c.call('close', { sessionId: id });
  await c.call('open', { resume: id, cwd: f.cwd });
  const spawned = fs.readFileSync(path.join(f.claudeDir, 'spawns.jsonl'), 'utf8').trim().split('\n').map((l) => JSON.parse(l)).filter((s) => s.sessionId === id);
  const env = (s) => Object.fromEntries(s.env.map((name, i) => [name, s.envValues[i]]));
  assert.equal(spawned.length, 2);
  assert.equal(env(spawned[0]).ANTHROPIC_BASE_URL, 'http://pool.example:8317');
  assert.equal(env(spawned[0]).ANTHROPIC_CUSTOM_HEADERS, 'X-Agenthail-Session: a\nX-Agenthail-Role: main');
  assert.equal(env(spawned[1]).ANTHROPIC_BASE_URL, 'http://host.example', 'a resume without env runs on the host environment');
  await c.call('close', { sessionId: id });
  c.close();
});

test('model, effort and permission mode change live and a resume keeps them', async () => {
  const f = fixture();
  const first = await startHost(f);
  const c = new Client(f.socket);
  const id = randomUUID();
  const opened = await c.call('open', { sessionId: id, cwd: f.cwd, permissionMode: 'acceptEdits', effort: 'low' });
  assert.equal(opened.permissionMode, 'acceptEdits');
  assert.equal(opened.effort, 'low');
  assert.equal((await c.call('setPermissionMode', { sessionId: id, permissionMode: 'bypassPermissions' })).permissionMode, 'bypassPermissions');
  assert.equal((await c.call('setModel', { sessionId: id, model: 'opus' })).model, 'opus');
  assert.equal((await c.call('setEffort', { sessionId: id, effort: 'xhigh' })).effort, 'xhigh');
  await assert.rejects(c.call('setPermissionMode', { sessionId: id, permissionMode: 'yolo' }), { code: 'invalid' });
  await assert.rejects(c.call('setModel', { sessionId: id, model: '' }), { code: 'invalid' });
  await assert.rejects(c.call('setEffort', { sessionId: id, effort: 'turbo' }), { code: 'invalid' });
  await assert.rejects(c.call('setModel', { sessionId: randomUUID(), model: 'opus' }), { code: 'not_open' });
  const controls = fs.readFileSync(path.join(f.claudeDir, 'controls.jsonl'), 'utf8').trim().split('\n').map((l) => JSON.parse(l));
  assert.deepEqual(controls.map((r) => [r.subtype, r.mode ?? r.model ?? r.settings?.effortLevel]), [['set_permission_mode', 'bypassPermissions'], ['set_model', 'opus'], ['apply_flag_settings', 'xhigh']]);
  await c.call('close', { sessionId: id });
  c.close();
  first.kill('SIGKILL');
  await first.exited;

  await startHost(f);
  const d = new Client(f.socket);
  const resumed = await d.call('open', { resume: id, cwd: f.cwd });
  assert.equal(resumed.permissionMode, 'bypassPermissions');
  assert.equal(resumed.model, 'opus');
  assert.equal(resumed.effort, 'xhigh');
  const argv = fs.readFileSync(path.join(f.claudeDir, 'spawns.jsonl'), 'utf8').trim().split('\n').map((l) => JSON.parse(l)).at(-1).argv;
  assert.ok(argv.includes('--permission-mode=bypassPermissions') && argv.includes('--model=opus') && argv.includes('--effort=xhigh'), argv.join(' '));
  d.close();
});

test('a resume passes the same arguments with or without an autocompact choice, apart from it', async () => {
  const f = fixture();
  const first = await startHost(f);
  const c = new Client(f.socket);
  const plain = randomUUID();
  const chosen = randomUUID();
  await c.call('open', { sessionId: plain, cwd: f.cwd });
  await c.call('open', { sessionId: chosen, cwd: f.cwd });
  await c.call('setAutoCompact', { sessionId: chosen, enabled: false });
  first.kill('SIGKILL');
  await first.exited;
  c.close();

  await startHost(f);
  const d = new Client(f.socket);
  const spawned = () => fs.readFileSync(path.join(f.claudeDir, 'spawns.jsonl'), 'utf8').trim().split('\n').map((l) => JSON.parse(l)).at(-1).argv;
  await d.call('open', { resume: plain, cwd: f.cwd });
  const without = spawned();
  await d.call('open', { resume: chosen, cwd: f.cwd });
  const withChoice = spawned();
  const settingsArgs = (argv) => argv.flatMap((a, i) => (a.startsWith('--settings') ? [a] : argv[i - 1] === '--settings' ? [a] : []));
  assert.deepEqual(settingsArgs(without), [], `no choice passes no settings: ${without.join(' ')}`);
  const normalize = (argv, id) => argv.filter((a, i) => !a.startsWith('--settings') && argv[i - 1] !== '--settings').map((a) => a.replaceAll(id, 'ID'));
  assert.deepEqual(normalize(withChoice, chosen), normalize(without, plain), 'the choice adds only its settings');
  d.close();
});

const lastSettings = (f) => {
  const argv = fs.readFileSync(path.join(f.claudeDir, 'spawns.jsonl'), 'utf8').trim().split('\n').map((l) => JSON.parse(l)).at(-1).argv;
  const value = argv.find((a) => a.startsWith('--settings='))?.slice('--settings='.length) ?? (argv.includes('--settings') ? argv[argv.indexOf('--settings') + 1] : '');
  return value ? JSON.parse(value) : {};
};

test('a compact window for an idle session closes it once the daemon releases it, and the next host opens it with the window', async () => {
  const f = fixture();
  const first = await startHost(f);
  const c = new Client(f.socket);
  await c.call('subscribe', { after: 0 });
  const id = randomUUID();
  await c.call('open', { sessionId: id, cwd: f.cwd });
  await assert.rejects(c.call('release', { sessionId: id }), { code: 'not_leaving' }, 'a session with no new window is not released');
  await assert.rejects(c.call('setAutoCompactWindow', { sessionId: id, window: '5000' }), { code: 'invalid' });
  const pending = await c.call('setAutoCompactWindow', { sessionId: id, window: '150000' });
  assert.equal(pending.autoCompactWindow, 'default');
  assert.equal(pending.pendingAutoCompactWindow, '150000', 'the window is pending until the session reopens');
  await new Promise((resolve) => setTimeout(resolve, 500));
  assert.equal((await c.call('list')).sessions.some((s) => s.sessionId === id), true, 'the session stays open while the daemon may still compact it');
  await c.call('release', { sessionId: id, leaving: leaving(await c.call('list'), id) });
  await c.event((e) => e.sessionId === id && e.kind === 'exited');
  assert.equal((await c.call('list')).sessions.some((s) => s.sessionId === id), false, 'the released idle session is closed');
  first.kill('SIGKILL');
  await first.exited;
  c.close();

  await startHost(f);
  const d = new Client(f.socket);
  const reopened = await d.call('open', { resume: id, cwd: f.cwd });
  assert.deepEqual(lastSettings(f), { autoCompactWindow: 150000 }, 'a fresh host opens the session with its window');
  assert.equal(reopened.autoCompactWindow, '150000');
  assert.equal(reopened.pendingAutoCompactWindow, null);
  d.close();
});

test('a closed session with no kept settings takes a pending compact window and can clear it', async () => {
  const f = fixture();
  await startHost(f);
  const c = new Client(f.socket);
  const id = randomUUID();
  await c.call('open', { sessionId: id, cwd: f.cwd });
  await c.call('close', { sessionId: id });
  const chosen = await c.call('setAutoCompactWindow', { sessionId: id, window: '150000' });
  assert.equal(chosen.autoCompactWindow, 'default');
  assert.equal(chosen.pendingAutoCompactWindow, '150000');
  assert.equal((await c.call('setAutoCompactWindow', { sessionId: id, window: 'default' })).pendingAutoCompactWindow, null, 'choosing the window in effect clears the pending one');
  await c.call('setAutoCompactWindow', { sessionId: id, window: '150000' });
  const reopened = await c.call('open', { resume: id, cwd: f.cwd });
  assert.deepEqual(lastSettings(f), { autoCompactWindow: 150000 });
  assert.equal(reopened.autoCompactWindow, '150000');
  c.close();
});

test('a compact window for a working session waits for its turn to end, and its grace closes it unreleased', async () => {
  const f = fixture();
  await startHost(f, { env: { AGENTHAIL_CLAUDE_HOST_DRAIN_GRACE_MS: '1500' } });
  const c = new Client(f.socket);
  await c.call('subscribe', { after: 0 });
  const id = randomUUID();
  await c.call('open', { sessionId: id, cwd: f.cwd });
  await c.call('send', { sessionId: id, uuid: randomUUID(), text: 'SLOW 600', origin: { kind: 'human' } });
  await c.event(running(id));
  await c.call('setAutoCompactWindow', { sessionId: id, window: 'auto' });
  assert.equal((await c.call('list')).sessions.find((s) => s.sessionId === id)?.pendingAutoCompactWindow, 'auto', 'a working session stays open with the window pending');
  await c.event((e) => e.sessionId === id && e.kind === 'exited', 15000);
  c.close();
});

test('a reopen that fails keeps the old compact window and says so', async () => {
  const f = fixture();
  const first = await startHost(f);
  const c = new Client(f.socket);
  await c.call('subscribe', { after: 0 });
  const id = randomUUID();
  await c.call('open', { sessionId: id, cwd: f.cwd });
  await c.call('setAutoCompactWindow', { sessionId: id, window: '150000' });
  await c.call('release', { sessionId: id, leaving: leaving(await c.call('list'), id) });
  await c.event((e) => e.sessionId === id && e.kind === 'exited');
  first.kill('SIGKILL');
  await first.exited;
  c.close();

  const broken = path.join(f.root, 'claude-bin');
  fs.writeFileSync(broken, '', { mode: 0o644 });
  const second = await startHost(f, { claude: broken });
  const d = new Client(f.socket);
  await assert.rejects(d.call('open', { resume: id, cwd: f.cwd }), (error) => error.code === 'open_failed' && /keeps compact window default instead of 150000/.test(error.message));
  second.kill('SIGKILL');
  await second.exited;
  d.close();

  await startHost(f);
  const e = new Client(f.socket);
  const reopened = await e.call('open', { resume: id, cwd: f.cwd });
  assert.deepEqual(lastSettings(f), {}, 'the next open uses the old window');
  assert.equal(reopened.pendingAutoCompactWindow, null);
  e.close();
});

test('autocompact turns off live and a resume keeps it off', async () => {
  const f = fixture();
  const first = await startHost(f);
  const c = new Client(f.socket);
  const id = randomUUID();
  await c.call('open', { sessionId: id, cwd: f.cwd });
  const off = await c.call('setAutoCompact', { sessionId: id, enabled: false });
  assert.deepEqual(off.autoCompact, { enabled: false });
  await assert.rejects(c.call('setAutoCompact', { sessionId: id, enabled: 'no' }), { code: 'invalid' });
  first.kill('SIGKILL');
  await first.exited;
  c.close();

  await startHost(f);
  const d = new Client(f.socket);
  await d.call('open', { resume: id, cwd: f.cwd });
  const argv = fs.readFileSync(path.join(f.claudeDir, 'spawns.jsonl'), 'utf8').trim().split('\n').map((l) => JSON.parse(l)).at(-1).argv;
  const settings = argv.find((a) => a.startsWith('--settings='))?.slice('--settings='.length) ?? argv[argv.indexOf('--settings') + 1];
  assert.deepEqual(JSON.parse(settings), { autoCompactEnabled: false }, argv.join(' '));
  d.close();
});

test('the listing gives the permission mode Claude reports, also one it changed by itself', async () => {
  const f = fixture();
  await startHost(f);
  const c = new Client(f.socket);
  await c.call('subscribe', { after: 0 });
  const id = randomUUID();
  await c.call('open', { sessionId: id, cwd: f.cwd, permissionMode: 'plan' });
  await c.call('send', { sessionId: id, uuid: randomUUID(), text: 'MODE acceptEdits', origin: { kind: 'human' } });
  await c.event((e) => e.sessionId === id && e.kind === 'permission_mode');
  assert.equal((await c.call('list')).sessions.find((s) => s.sessionId === id).permissionMode, 'acceptEdits');
  c.close();
});

test('a turn result gives the session the window Claude runs its main model with', async () => {
  const f = fixture();
  await startHost(f, { env: { CLAUDE_CONFIG_DIR: f.claudeDir } });
  const c = new Client(f.socket);
  await c.call('subscribe', { after: 0 });
  const id = randomUUID();
  const opened = await c.call('open', { sessionId: id, cwd: f.cwd });
  assert.equal(opened.contextWindow, 0);
  const listed = async () => (await c.call('list')).sessions.find((s) => s.sessionId === id);
  await c.call('send', { sessionId: id, uuid: randomUUID(), text: 'hello', origin: { kind: 'human' } });
  const first = await c.event((e) => e.sessionId === id && e.kind === 'context');
  assert.deepEqual([first.contextWindow, first.contextModel], [1000000, 'claude-opus-5-5']);
  assert.deepEqual([(await listed()).contextWindow, (await listed()).contextModel], [1000000, 'claude-opus-5-5']);
  assert.deepEqual(first.autoCompact, { enabled: true, window: 1000000, threshold: 967000, decidedBy: 'auto' });

  const switchTo = async (model, after) => {
    await c.call('setModel', { sessionId: id, model });
    await c.call('send', { sessionId: id, uuid: randomUUID(), text: `on ${model}`, origin: { kind: 'human' } });
    return c.event((e) => e.sessionId === id && e.kind === 'context' && e.seq > after.seq);
  };
  const sameWindow = await switchTo('claude-opus-5-5[1m]', first);
  assert.deepEqual([sameWindow.contextWindow, sameWindow.contextModel], [1000000, 'claude-opus-5-5[1m]']);
  const smaller = await switchTo('claude-opus-4-8', sameWindow);
  assert.deepEqual([smaller.contextWindow, smaller.contextModel], [200000, 'claude-opus-4-8']);
  const unchanged = randomUUID();
  await c.call('send', { sessionId: id, uuid: unchanged, text: 'unchanged', origin: { kind: 'human' } });
  await c.event(turnResult(id, unchanged));
  await sleep(200);
  assert.equal(c.events.filter((e) => e.sessionId === id && e.kind === 'context').length, 3);
  c.close();
});

test('interrupt ends the running turn', async () => {
  const f = fixture();
  await startHost(f);
  const c = new Client(f.socket);
  await c.call('subscribe');
  const id = randomUUID();
  await c.call('open', { sessionId: id, cwd: f.cwd });
  const uuid = randomUUID();
  await c.call('send', { sessionId: id, uuid, text: 'SLOW 30000' });
  await c.event(running(id));
  await c.call('interrupt', { sessionId: id });
  await c.event(turnResult(id, uuid));
  assert.equal(transcript(f, id)[0].reply, 'interrupted');
  c.close();
});

test('a message sent only if Claude is idle is refused while a turn runs and taken once it ends', async () => {
  const f = fixture();
  await startHost(f);
  const c = new Client(f.socket);
  await c.call('subscribe');
  const id = randomUUID();
  await c.call('open', { sessionId: id, cwd: f.cwd });
  const running = randomUUID();
  await c.call('send', { sessionId: id, uuid: running, text: 'SLOW 30000' });
  await c.event((e) => e.sessionId === id && e.kind === 'state' && e.state === 'busy');
  const held = randomUUID();
  await assert.rejects(c.call('send', { sessionId: id, uuid: held, text: 'after the turn', ifIdle: true }), { code: 'busy' });
  await c.call('interrupt', { sessionId: id });
  await c.event(turnResult(id, running));
  await c.event((e) => e.sessionId === id && e.kind === 'state' && e.state === 'idle');
  assert.deepEqual(await c.call('send', { sessionId: id, uuid: held, text: 'after the turn', ifIdle: true }), { accepted: true, duplicate: false });
  await c.event(turnResult(id, held));
  assert.deepEqual(transcript(f, id).map((l) => [l.uuid, l.reply]), [[running, 'interrupted'], [held, 'echo:after the turn']]);
  c.close();
});

test('a session whose turn ended is idle while its background agent runs, takes a message at once, and works again for the turn that reports the agent', async () => {
  const f = fixture();
  const release = path.join(f.root, 'notify');
  await startHost(f, { env: { FAKE_CLAUDE_NOTIFY_RELEASE: release } });
  const c = new Client(f.socket);
  await c.call('subscribe');
  const id = randomUUID();
  await c.call('open', { sessionId: id, cwd: f.cwd });
  const listed = async () => (await c.call('list')).sessions.find((s) => s.sessionId === id);
  const started = randomUUID();
  await c.call('send', { sessionId: id, uuid: started, text: 'AGENT 2000' });
  await c.event(turnResult(id, started));
  await c.event((e) => e.sessionId === id && e.kind === 'state' && e.state === 'idle');
  const during = await listed();
  assert.deepEqual([during.state, during.tasks.map((t) => t.type)], ['idle', ['local_agent']]);
  const asked = randomUUID();
  assert.deepEqual(await c.call('send', { sessionId: id, uuid: asked, text: 'while the agent runs', ifIdle: true }), { accepted: true, duplicate: false });
  await c.event(turnResult(id, asked));
  await c.event((e) => e.sessionId === id && e.kind === 'state' && e.state === 'idle');
  await c.event((e) => e.sessionId === id && e.kind === 'sdk' && e.message.subtype === 'task_notification', 5000);
  fs.writeFileSync(release, '');
  await c.event((e) => e.sessionId === id && e.kind === 'state' && e.state === 'busy', 5000);
  await c.event((e) => e.sessionId === id && e.kind === 'sdk' && e.message.type === 'result' && e.message.result.startsWith('notified:'), 5000);
  await c.event((e) => e.sessionId === id && e.kind === 'state' && e.state === 'idle', 5000);
  assert.deepEqual(transcript(f, id).map((l) => l.reply), ['agent:2000', 'echo:while the agent runs', `notified:agent-${started}`]);
  c.close();
});

test('an interrupt once the turn ended is refused and leaves the background agent running', async () => {
  const f = fixture();
  await startHost(f);
  const c = new Client(f.socket);
  await c.call('subscribe');
  const id = randomUUID();
  await c.call('open', { sessionId: id, cwd: f.cwd });
  const started = randomUUID();
  await c.call('send', { sessionId: id, uuid: started, text: 'AGENT 30000' });
  await c.event(turnResult(id, started));
  await assert.rejects(c.call('interrupt', { sessionId: id }), { code: 'idle' });
  const listed = (await c.call('list')).sessions.find((s) => s.sessionId === id);
  assert.deepEqual(listed.tasks.map((t) => t.type), ['local_agent']);
  assert.ok(!fs.existsSync(path.join(f.claudeDir, 'interrupts.jsonl')), 'Claude was not interrupted');
  const running = randomUUID();
  await c.call('send', { sessionId: id, uuid: running, text: 'SLOW 30000' });
  await c.call('interrupt', { sessionId: id });
  await c.event(turnResult(id, running));
  assert.equal(transcript(f, id).at(-1).reply, 'interrupted');
  c.close();
});

test("a background agent's prompt leaves its session idle with the request listed", async () => {
  const f = fixture();
  await startHost(f);
  const c = new Client(f.socket);
  await c.call('subscribe');
  const id = randomUUID();
  await c.call('open', { sessionId: id, cwd: f.cwd });
  const started = randomUUID();
  await c.call('send', { sessionId: id, uuid: started, text: 'AGENT ASK 30000' });
  await c.event(turnResult(id, started));
  await c.event((e) => e.sessionId === id && e.kind === 'request_opened', 5000);
  const listed = (await c.call('list')).sessions.find((s) => s.sessionId === id);
  assert.deepEqual([listed.state, listed.requests.length], ['idle', 1]);
  const asked = randomUUID();
  assert.deepEqual(await c.call('send', { sessionId: id, uuid: asked, text: 'while the agent asks', ifIdle: true }), { accepted: true, duplicate: false });
  c.close();
});

test('a host restart keeps the running turn and resumes the session afterwards', async () => {
  const f = fixture();
  const first = await startHost(f);
  const c = new Client(f.socket);
  await c.call('subscribe');
  const id = randomUUID();
  const { pid } = await c.call('open', { sessionId: id, cwd: f.cwd });
  const turn = randomUUID();
  const release = path.join(f.root, 'release');
  await c.call('send', { sessionId: id, uuid: turn, text: `WAIT ${release}` });
  await c.event(running(id));
  first.kill('SIGKILL');
  await first.exited;
  c.close();
  assert.ok(alive(pid), 'the CLI outlives the host');

  await startHost(f, { env: { TZ: 'Pacific/Auckland' } });
  const d = new Client(f.socket);
  await d.call('subscribe');
  const listed = await d.call('list');
  assert.deepEqual(listed.sessions, []);
  assert.deepEqual(listed.orphans.map((o) => [o.sessionId, o.pid]), [[id, pid]]);
  await assert.rejects(d.call('open', { resume: id, cwd: f.cwd }), { code: 'held' });
  await assert.rejects(d.call('send', { sessionId: id, uuid: randomUUID(), text: 'early' }), { code: 'held' });

  fs.writeFileSync(release, '');
  for (let i = 0; i < 200 && alive(pid); i++) await sleep(50);
  assert.ok(!alive(pid), 'the orphan exits after its turn');
  assert.deepEqual(transcript(f, id).map((l) => [l.uuid, l.reply, l.inputClosed]), [[turn, 'waited', true]]);
  assert.deepEqual((await d.call('list')).orphans, []);

  await d.call('open', { resume: id, cwd: f.cwd });
  await d.call('send', { sessionId: id, uuid: turn, text: `WAIT ${release}` });
  const next = randomUUID();
  await d.call('send', { sessionId: id, uuid: next, text: 'next' });
  await d.event(turnResult(id, next));
  assert.deepEqual(transcript(f, id).map((l) => l.uuid), [turn, next]);
  d.close();
});

test('a host stopped by a signal leaves the running turn to finish', async () => {
  const f = fixture();
  const first = await startHost(f);
  const c = new Client(f.socket);
  const id = randomUUID();
  const { pid } = await c.call('open', { sessionId: id, cwd: f.cwd });
  const running = randomUUID();
  await c.call('send', { sessionId: id, uuid: running, text: 'SLOW 1500' });
  await sleep(300);
  first.kill('SIGTERM');
  await first.exited;
  c.close();
  assert.ok(alive(pid), 'the CLI outlives the host');
  for (let i = 0; i < 100 && alive(pid); i++) await sleep(50);
  assert.deepEqual(transcript(f, id).map((l) => [l.uuid, l.reply]), [[running, 'slow:1500']]);
});

test('a recorded pid now used by another process is not an orphan', async () => {
  const f = fixture();
  const other = spawn('sleep', ['30'], { stdio: 'ignore' });
  after(() => other.kill('SIGKILL'));
  const id = randomUUID();
  fs.writeFileSync(path.join(f.state, 'state.json'), JSON.stringify({ sessions: { [id]: { pid: other.pid, started: 'Thu Jan  1 00:00:00 1970', cwd: f.cwd } } }));
  await startHost(f);
  const c = new Client(f.socket);
  assert.deepEqual((await c.call('list')).orphans, []);
  await c.call('open', { resume: id, cwd: f.cwd });
  c.close();
});

// slowPs puts a ps on PATH that takes delay seconds, as on a loaded machine,
// and reports another start time once the marker file exists.
function slowPs(f, delay) {
  const real = spawnSync('sh', ['-c', 'command -v ps'], { encoding: 'utf8' }).stdout.trim();
  const bin = path.join(f.root, 'bin');
  const marker = path.join(f.root, 'reused');
  fs.mkdirSync(bin);
  fs.writeFileSync(path.join(bin, 'ps'), `#!/bin/sh\nsleep ${delay}\nif [ -e '${marker}' ]; then echo 'Thu Jan  1 00:00:00 1970'; exit 0; fi\nexec '${real}' "$@"\n`, { mode: 0o755 });
  return { PATH: `${bin}:${process.env.PATH}`, marker };
}

function recordedProcesses(f, count) {
  const sessions = {};
  for (let i = 0; i < count; i++) {
    const p = spawn('sleep', ['60'], { stdio: 'ignore' });
    after(() => p.kill('SIGKILL'));
    const started = spawnSync('ps', ['-o', 'lstart=', '-p', String(p.pid)], { encoding: 'utf8', env: { ...process.env, LC_ALL: 'C', TZ: 'UTC0' } }).stdout.trim();
    sessions[randomUUID()] = { pid: p.pid, started, cwd: f.cwd };
  }
  fs.writeFileSync(path.join(f.state, 'state.json'), JSON.stringify({ sessions }));
  return sessions;
}

test('listings answer at once while the host holds many sessions of an earlier host and ps is slow', async () => {
  const f = fixture();
  const sessions = recordedProcesses(f, 12);
  const { PATH } = slowPs(f, 0.3);
  await startHost(f, { env: { PATH } });
  const started = Date.now();
  const listed = await Promise.all(
    Array.from({ length: 6 }, async () => {
      const c = new Client(f.socket);
      const result = await c.call('list');
      c.close();
      return result;
    }),
  );
  const took = Date.now() - started;
  for (const result of listed) assert.deepEqual(result.orphans.map((o) => o.sessionId).sort(), Object.keys(sessions).sort());
  assert.ok(took < 1500, `six listings over new connections took ${took} ms`);
});

test('a recorded pid reused after the host started stops being an orphan at the next recheck', async () => {
  const f = fixture();
  const sessions = recordedProcesses(f, 1);
  const { PATH, marker } = slowPs(f, 0);
  await startHost(f, { env: { PATH, AGENTHAIL_CLAUDE_HOST_ORPHAN_RECHECK_MS: '200' } });
  const c = new Client(f.socket);
  assert.deepEqual((await c.call('list')).orphans.map((o) => o.sessionId), Object.keys(sessions));
  fs.writeFileSync(marker, '');
  let orphans = [];
  for (let i = 0; i < 40; i++) {
    orphans = (await c.call('list')).orphans;
    if (orphans.length === 0) break;
    await sleep(50);
  }
  assert.deepEqual(orphans, []);
  c.close();
});

test('a session whose process start time cannot be read does not open', async () => {
  const f = fixture();
  const bin = path.join(f.root, 'bin');
  fs.mkdirSync(bin);
  fs.writeFileSync(path.join(bin, 'ps'), '#!/bin/sh\nexit 1\n', { mode: 0o755 });
  await startHost(f, { env: { PATH: `${bin}:${process.env.PATH}` } });
  const c = new Client(f.socket);
  const id = randomUUID();
  const started = Date.now();
  await assert.rejects(c.call('open', { sessionId: id, cwd: f.cwd }), { code: 'open_failed' });
  assert.ok(Date.now() - started < 5000, 'the open fails promptly');
  assert.deepEqual((await c.call('list')).sessions, []);
  const running = () => spawnSync('pgrep', ['-f', id]).status === 0;
  for (let i = 0; i < 40 && running(); i++) await sleep(25);
  assert.ok(!running(), 'the Claude process is stopped');
  c.close();
});

test('a Claude that cannot be started fails the open and leaves the host running', async () => {
  const f = fixture();
  const claude = path.join(f.root, 'claude-bin');
  fs.writeFileSync(claude, '', { mode: 0o644 });
  const host = await startHost(f, { claude });
  const c = new Client(f.socket);
  await assert.rejects(c.call('open', { sessionId: randomUUID(), cwd: f.cwd }), { code: 'open_failed' });
  await sleep(200);
  assert.equal(host.exitCode, null, host.stderrText);
  assert.equal((await new Client(f.socket).call('hello')).protocol, 3);
  c.close();
});

test('a Claude that exits with an error before it starts refuses the open with its output', async () => {
  const f = fixture();
  const id = randomUUID();
  fs.writeFileSync(path.join(f.claudeDir, `refuse-${id}`), 'Workspace not trusted');
  await startHost(f);
  const c = new Client(f.socket);
  await assert.rejects(c.call('open', { resume: id, cwd: f.cwd }), (error) => error.code === 'refused' && error.message.includes('Workspace not trusted'));
  assert.deepEqual((await c.call('list')).sessions, []);
  c.close();
});

const retiringSocket = (f, host) => f.socket.replace(/\.sock$/, `.${host.pid}.sock`);

// releaseOnce releases each session at the leaving generation it lists now.
async function releaseOnce(r, ids, settle) {
  const { sessions } = await r.call('list');
  for (const sessionId of ids) {
    const listed = sessions.find((s) => s.sessionId === sessionId);
    if (listed) await settle(r.call('release', { sessionId, leaving: listed.leaving }));
  }
}

// release lets a retiring host close sessions, the way the daemon does for one
// it does not keep. New work cancels a release, and the daemon decides again
// as the host reports it, so this releases each again until the host exits.
async function release(f, host, ...ids) {
  const r = new Client(retiringSocket(f, host));
  r.conn.on('error', () => {});
  r.lines.on('error', () => {});
  await releaseOnce(r, ids, (call) => call);
  const again = setInterval(() => releaseOnce(r, ids, (call) => call.catch(() => {})).catch(() => {}), 100);
  host.exited.finally(() => {
    clearInterval(again);
    r.close();
  });
}

// takeLock reports whether another host could start now: a second host is
// started with the lock, which it can hold only once the first let it go.
async function lockReleased(f) {
  const probe = { ...f, socket: path.join(f.root, 'probe.sock') };
  const host = await startHost(probe);
  const ok = host.exitCode === null && host.stderrText.includes('listening');
  host.kill('SIGKILL');
  await host.exited;
  return ok;
}

test('a slow context report does not hold up the turns after it', async () => {
  const f = fixture();
  await startHost(f, { env: { FAKE_CLAUDE_CONTEXT_REPORT_MS: '3000' } });
  const c = new Client(f.socket);
  await c.call('subscribe', { after: 0 });
  const id = randomUUID();
  await c.call('open', { sessionId: id, cwd: f.cwd });
  const first = randomUUID();
  await c.call('send', { sessionId: id, uuid: first, text: 'hello' });
  await c.event(turnResult(id, first));
  const second = randomUUID();
  const sent = Date.now();
  await c.call('send', { sessionId: id, uuid: second, text: 'again' });
  await c.event(turnResult(id, second));
  assert.ok(Date.now() - sent < 1500, `the next turn waited ${Date.now() - sent}ms`);
  const context = await c.event((e) => e.sessionId === id && e.kind === 'context', 10000);
  assert.equal(context.contextWindow, 1000000);
  c.close();
});

test('a session reports when Claude compacts it, as the settings it started with say', async () => {
  const f = fixture();
  await startHost(f);
  const c = new Client(f.socket);
  await c.call('subscribe', { after: 0 });
  const reported = async (settings) => {
    const root = fs.mkdtempSync(path.join(f.root, 'root-'));
    fs.writeFileSync(path.join(root, 'settings.json'), JSON.stringify(settings));
    const id = randomUUID();
    await c.call('open', { sessionId: id, cwd: f.cwd, configDir: root });
    fs.writeFileSync(path.join(root, 'settings.json'), JSON.stringify({ autoCompactWindow: 150000 }));
    await c.call('send', { sessionId: id, uuid: randomUUID(), text: 'hello', origin: { kind: 'human' } });
    const context = await c.event((e) => e.sessionId === id && e.kind === 'context');
    assert.deepEqual((await c.call('list')).sessions.find((s) => s.sessionId === id).autoCompact, context.autoCompact);
    return context.autoCompact;
  };
  assert.deepEqual(await reported({ autoCompactWindow: 300000 }), { enabled: true, window: 300000, threshold: 267000, decidedBy: 'settings' });
  assert.deepEqual(await reported({ autoCompactWindow: 300000, autoCompactEnabled: false }), { enabled: false });
  c.close();
});

test('a session retired while its context report is slow still records the window first', async () => {
  const f = fixture();
  const host = await startHost(f, { env: { FAKE_CLAUDE_NO_STATE_EVENTS: '1', FAKE_CLAUDE_CONTEXT_REPORT_MS: '1000' } });
  const c = new Client(f.socket);
  await c.call('subscribe');
  const id = randomUUID();
  await c.call('open', { sessionId: id, cwd: f.cwd });
  await c.call('send', { sessionId: id, uuid: randomUUID(), text: 'SLOW 400' });
  await c.call('drain');
  const r = new Client(retiringSocket(f, host));
  await r.call('subscribe', { after: 0 });
  await release(f, host, id);
  assert.equal(await host.exited, 0);
  const kinds = r.events.filter((e) => e.sessionId === id).map((e) => e.kind);
  assert.ok(kinds.includes('context') && kinds.indexOf('context') < kinds.indexOf('exited'), kinds.join(' '));
});

test('a session retired on its last turn result still records the window of that turn', async () => {
  const f = fixture();
  const host = await startHost(f, { env: { FAKE_CLAUDE_NO_STATE_EVENTS: '1' } });
  const c = new Client(f.socket);
  await c.call('subscribe');
  const id = randomUUID();
  await c.call('open', { sessionId: id, cwd: f.cwd });
  await c.call('send', { sessionId: id, uuid: randomUUID(), text: 'SLOW 400' });
  await c.call('drain');
  const r = new Client(retiringSocket(f, host));
  await r.call('subscribe', { after: 0 });
  await release(f, host, id);
  assert.equal(await host.exited, 0);
  const kinds = r.events.filter((e) => e.sessionId === id).map((e) => e.kind);
  assert.ok(kinds.includes('context') && kinds.indexOf('context') < kinds.indexOf('exited'), kinds.join(' '));
});

test('drain retires the host: it gives up the socket and lock and serves its sessions until each is released and idle', async () => {
  const f = fixture();
  const host = await startHost(f);
  const c = new Client(f.socket);
  await c.call('subscribe');
  const idle = randomUUID();
  const busy = randomUUID();
  const idleSession = await c.call('open', { sessionId: idle, cwd: f.cwd });
  await c.call('open', { sessionId: busy, cwd: f.cwd });
  const uuid = randomUUID();
  await c.call('send', { sessionId: busy, uuid, text: 'SLOW 60000' });
  await c.event((e) => e.sessionId === busy && e.kind === 'state' && e.state === 'busy');
  assert.equal((await c.call('drain')).sessions >= 1, true);
  assert.ok(!fs.existsSync(f.socket), 'the daemon socket is free for the next host');
  assert.ok(await lockReleased(f), 'the lock is free for the next host');
  const r = new Client(retiringSocket(f, host));
  assert.equal((await r.call('hello')).pid, host.pid);
  await assert.rejects(r.call('open', { sessionId: randomUUID(), cwd: f.cwd }), { code: 'draining' });
  await sleep(300);
  assert.ok(alive(idleSession.pid), 'an idle session stays until it is released');
  await release(f, host, idle);
  await releaseOnce(r, [busy], (call) => call);
  for (let i = 0; i < 100 && alive(idleSession.pid); i++) await sleep(50);
  assert.ok(!alive(idleSession.pid), 'a released idle session closes at once');
  const late = randomUUID();
  assert.deepEqual(await r.call('send', { sessionId: busy, uuid: late, text: 'late' }), { accepted: true, duplicate: false });
  await r.call('interrupt', { sessionId: busy });
  for (let i = 0; i < 200 && transcript(f, busy).length < 2; i++) await sleep(50);
  await sleep(300);
  assert.ok(alive(host.pid), 'new work cancels the release');
  await release(f, host, busy);
  assert.equal(await host.exited, 0);
  assert.deepEqual(transcript(f, busy).map((l) => l.reply), ['interrupted', 'echo:late']);
  assert.ok(!fs.existsSync(retiringSocket(f, host)));
  c.close();
  r.close();
});


test('a host no daemon follows retires, lets its idle session go, then closes its busy one and exits', { timeout: 60_000 }, async () => {
  const f = fixture();
  const host = await startHost(f, { ownerGraceMs: 600 });
  const c = new Client(f.socket);
  await c.call('subscribe');
  const idle = await c.call('open', { sessionId: randomUUID(), cwd: f.cwd });
  const busy = randomUUID();
  const busySession = await c.call('open', { sessionId: busy, cwd: f.cwd });
  await c.call('send', { sessionId: busy, uuid: randomUUID(), text: 'SLOW 60000' });
  await c.event((e) => e.sessionId === busy && e.kind === 'state' && e.state === 'busy');
  c.close();
  for (let i = 0; i < 100 && (fs.existsSync(f.socket) || alive(idle.pid)); i++) await sleep(50);
  assert.ok(!fs.existsSync(f.socket), 'the unowned host gives up the daemon socket');
  assert.ok(!alive(idle.pid), 'the unowned host lets its idle session go without a release');
  assert.ok(alive(busySession.pid), 'a running turn gets a grace to finish');
  assert.equal(await host.exited, 0);
  assert.ok(!alive(busySession.pid));
});

test('a host no daemon follows exits even when it cannot listen on a socket of its own to retire', { timeout: 60_000 }, async () => {
  const f = fixture();
  const fits = 104 - path.join(f.root, 'h.sock').length - 1;
  const dir = path.join(f.root, 'p'.repeat(fits));
  fs.mkdirSync(dir);
  f.socket = path.join(dir, 'h.sock');
  const host = await startHost(f, { ownerGraceMs: 400 });
  const c = new Client(f.socket);
  const opened = await c.call('open', { sessionId: randomUUID(), cwd: f.cwd });
  c.close();
  assert.equal(await host.exited, 0);
  assert.match(host.stderrText, /retire with no daemon/);
  assert.ok(!alive(opened.pid));
});

test('a daemon back within the owner grace keeps the host and its sessions', { timeout: 60_000 }, async () => {
  const f = fixture();
  const host = await startHost(f, { ownerGraceMs: 2000 });
  let c = new Client(f.socket);
  await c.call('subscribe');
  const opened = await c.call('open', { sessionId: randomUUID(), cwd: f.cwd });
  for (let i = 0; i < 6; i++) {
    c.close();
    await sleep(500);
    c = new Client(f.socket);
    await c.call('subscribe');
  }
  assert.equal((await c.call('hello')).pid, host.pid);
  assert.equal((await c.call('list')).draining, false);
  assert.ok(alive(opened.pid), 'the session stays open');
  c.close();
});

const leaving = (listing, id) => listing.sessions.find((s) => s.sessionId === id).leaving;

test('a release decided before new work or another compact window is refused as stale', async () => {
  const f = fixture();
  await startHost(f);
  const c = new Client(f.socket);
  await c.call('subscribe', { after: 0 });
  const id = randomUUID();
  await c.call('open', { sessionId: id, cwd: f.cwd });
  await c.call('setAutoCompactWindow', { sessionId: id, window: '150000' });
  const first = leaving(await c.call('list'), id);
  await c.call('setAutoCompactWindow', { sessionId: id, window: '200000' });
  await assert.rejects(c.call('release', { sessionId: id, leaving: first }), { code: 'stale' }, 'a release for the earlier window');
  const second = leaving(await c.call('list'), id);
  await c.call('send', { sessionId: id, uuid: randomUUID(), text: 'more work', origin: { kind: 'human' } });
  await c.event((e) => e.sessionId === id && e.kind === 'state' && e.state === 'idle', 15000);
  await assert.rejects(c.call('release', { sessionId: id, leaving: second }), { code: 'stale' }, 'a release decided before the work');
  await new Promise((resolve) => setTimeout(resolve, 500));
  assert.equal((await c.call('list')).sessions.some((s) => s.sessionId === id), true, 'a stale release closes nothing');
  await c.call('release', { sessionId: id, leaving: leaving(await c.call('list'), id) });
  await c.event((e) => e.sessionId === id && e.kind === 'exited');
  c.close();
});

test("a message passed between a turn's result and Claude's idle keeps the session busy, so a release decided after it holds", async () => {
  const f = fixture();
  await startHost(f, { env: { FAKE_CLAUDE_IDLE_AFTER_MS: '400' } });
  const c = new Client(f.socket);
  await c.call('subscribe', { after: 0 });
  const id = randomUUID();
  await c.call('open', { sessionId: id, cwd: f.cwd });
  const first = randomUUID();
  await c.call('send', { sessionId: id, uuid: first, text: 'first' });
  await c.event(turnResult(id, first));
  const next = randomUUID();
  const sent = c.events.length;
  await c.call('send', { sessionId: id, uuid: next, text: 'SLOW 600' });
  await c.call('setAutoCompactWindow', { sessionId: id, window: '150000' });
  await c.call('release', { sessionId: id, leaving: leaving(await c.call('list'), id) });
  const ended = await c.event(turnResult(id, next), 5000);
  const idles = c.events.slice(sent, c.events.indexOf(ended)).filter((e) => e.kind === 'state' && e.state === 'idle');
  assert.equal(idles.length, 1, "Claude's idle for the earlier turn does not end the next one; only its own result does");
  await c.event((e) => e.sessionId === id && e.kind === 'exited', 5000);
  assert.deepEqual(transcript(f, id).map((l) => l.reply), ['echo:first', 'slow:600']);
  c.close();
});

test('a host releases only a session it keeps for the daemon', async () => {
  const f = fixture();
  await startHost(f);
  const c = new Client(f.socket);
  const id = randomUUID();
  await c.call('open', { sessionId: id, cwd: f.cwd });
  await assert.rejects(c.call('release', { sessionId: id }), { code: 'not_leaving' });
  c.close();
});

test('an interrupt that reaches Claude before it starts the turn stops the turn once it starts', async () => {
  const f = fixture();
  const gate = path.join(f.root, 'init-gate');
  await startHost(f, { env: { FAKE_CLAUDE_INIT_GATE: gate } });
  const c = new Client(f.socket);
  await c.call('subscribe');
  const id = randomUUID();
  await c.call('open', { sessionId: id, cwd: f.cwd });
  const uuid = randomUUID();
  await c.call('send', { sessionId: id, uuid, text: 'SLOW 60000' });
  await c.call('interrupt', { sessionId: id });
  fs.writeFileSync(gate, '');
  await c.event(turnResult(id, uuid));
  assert.deepEqual(transcript(f, id).map((l) => l.reply), ['interrupted']);
  c.close();
});

test('an interrupt while a finished background task is owed its turn is not sent again to that turn', async () => {
  const f = fixture();
  const release = path.join(f.root, 'notify');
  await startHost(f, { env: { FAKE_CLAUDE_NOTIFY_RELEASE: release } });
  const c = new Client(f.socket);
  await c.call('subscribe');
  const id = randomUUID();
  await c.call('open', { sessionId: id, cwd: f.cwd });
  await c.call('send', { sessionId: id, uuid: randomUUID(), text: 'BACKGROUND 200' });
  await c.event((e) => e.sessionId === id && e.kind === 'tasks' && e.taskTurnOwed === true, 5000);
  const uuid = randomUUID();
  await c.call('send', { sessionId: id, uuid, text: 'SLOW 300' });
  await c.call('interrupt', { sessionId: id });
  fs.writeFileSync(release, '');
  await c.event(turnResult(id, uuid), 5000);
  const interrupts = fs.readFileSync(path.join(f.claudeDir, 'interrupts.jsonl'), 'utf8').trim().split('\n');
  assert.equal(interrupts.length, 1, 'the turn the task is owed gets no second interrupt');
  c.close();
});

test('retiring lets go of subscribers that came in through the daemon socket', async () => {
  const f = fixture();
  const host = await startHost(f);
  const c = new Client(f.socket);
  await c.call('subscribe');
  const closed = new Promise((resolve) => c.conn.once('close', resolve));
  const d = new Client(f.socket);
  const id = randomUUID();
  await d.call('open', { sessionId: id, cwd: f.cwd });
  await d.call('send', { sessionId: id, uuid: randomUUID(), text: 'SLOW 60000' });
  await d.call('drain');
  await closed;
  const r = new Client(retiringSocket(f, host));
  await r.call('subscribe', { after: 0 });
  await release(f, host, id);
  await r.call('interrupt', { sessionId: id });
  await r.event((e) => e.sessionId === id && e.kind === 'exited');
  d.close();
  r.close();
});

test('a subscribe that reaches a retired host through the daemon socket is refused, so it finds the new host', async () => {
  const f = fixture();
  const host = await startHost(f);
  const late = new Client(f.socket);
  await late.call('hello');
  const d = new Client(f.socket);
  const id = randomUUID();
  await d.call('open', { sessionId: id, cwd: f.cwd });
  await d.call('send', { sessionId: id, uuid: randomUUID(), text: 'SLOW 60000' });
  await d.call('drain');
  const closed = new Promise((resolve) => late.conn.once('close', resolve));
  await assert.rejects(late.call('subscribe'), (error) => error.code === 'retired');
  await closed;
  const r = new Client(retiringSocket(f, host));
  await r.call('subscribe', { after: 0 });
  await release(f, host, id);
  await r.call('interrupt', { sessionId: id });
  await r.event((e) => e.sessionId === id && e.kind === 'exited');
  d.close();
  r.close();
});

test('a retiring host keeps an open request answerable and closes the session only after its turn', async () => {
  const f = fixture();
  const host = await startHost(f);
  const c = new Client(f.socket);
  await c.call('subscribe');
  const { id, uuid, request } = await openPending(f, c, 'TOOL');
  await c.call('drain');
  await release(f, host, id);
  await sleep(300);
  const r = new Client(retiringSocket(f, host));
  const listed = (await r.call('list')).sessions.find((s) => s.sessionId === id);
  assert.equal(listed.state, 'busy');
  assert.deepEqual(listed.requests.map((q) => q.requestId), [request.requestId]);
  assert.deepEqual(await r.call('respond', { sessionId: id, requestId: request.requestId, decision: { behavior: 'allow' } }), { outcome: 'allowed' });
  assert.equal(await host.exited, 0);
  assert.deepEqual(transcript(f, id).map((l) => [l.uuid, l.reply]), [[uuid, 'tool:allow:']]);
  c.close();
  r.close();
});

// retiresAfterTheNotificationTurn drains the host while Claude is idle with a
// background task running. The task ends and Claude, idle and with no task
// left, starts the turn telling the model a while later, which the host must
// let run before it closes the session.
async function retiresAfterTheNotificationTurn(env) {
  const f = fixture();
  const host = await startHost(f, { env: { FAKE_CLAUDE_NOTIFY_AFTER_MS: '600', ...env } });
  const c = new Client(f.socket);
  await c.call('subscribe');
  const id = randomUUID();
  const { pid } = await c.call('open', { sessionId: id, cwd: f.cwd });
  const uuid = randomUUID();
  await c.call('send', { sessionId: id, uuid, text: 'BACKGROUND 800' });
  await c.event(turnResult(id, uuid));
  await c.event((e) => e.sessionId === id && e.kind === 'state' && e.state === 'idle');
  await c.call('drain');
  const r = new Client(retiringSocket(f, host));
  await r.call('subscribe', { after: 0 });
  await release(f, host, id);
  const emptied = await r.event((e) => e.sessionId === id && e.kind === 'sdk' && e.message.subtype === 'background_tasks_changed' && e.message.tasks.length === 0, 5000);
  await sleep(300);
  assert.ok(alive(pid), 'the session stays open between the task ending and the turn that reports it');
  const notified = await r.event((e) => e.sessionId === id && e.kind === 'sdk' && e.message.type === 'result' && e.message.result.startsWith('notified:'), 5000);
  const exited = await r.event((e) => e.sessionId === id && e.kind === 'exited', 5000);
  assert.ok(emptied.seq < notified.seq && notified.seq < exited.seq);
  assert.equal(await host.exited, 0);
  assert.deepEqual(transcript(f, id).map((l) => l.reply), ['background:800', `notified:task-${uuid}`]);
  assert.ok(!alive(pid));
  c.close();
  r.close();
}

test('a retiring host closes a session only after the turn that reports its finished background task', () => retiresAfterTheNotificationTurn({}));

test('a turn Claude starts itself cancels an earlier release, even from a Claude without state events', async () => {
  const f = fixture();
  const host = await startHost(f, { env: { FAKE_CLAUDE_NO_STATE_EVENTS: '1', FAKE_CLAUDE_NOTIFY_AFTER_MS: '600' } });
  const c = new Client(f.socket);
  await c.call('subscribe');
  const id = randomUUID();
  const { pid } = await c.call('open', { sessionId: id, cwd: f.cwd });
  const uuid = randomUUID();
  await c.call('send', { sessionId: id, uuid, text: 'BACKGROUND 800' });
  await c.event(turnResult(id, uuid));
  await c.call('drain');
  const r = new Client(retiringSocket(f, host));
  await r.call('subscribe', { after: 0 });
  const before = leaving(await r.call('list'), id);
  await releaseOnce(r, [id], (call) => call);
  await r.event((e) => e.sessionId === id && e.kind === 'sdk' && e.message.type === 'result' && e.message.result.startsWith('notified:'), 5000);
  await sleep(500);
  assert.ok(alive(pid), 'the release from before the turn closes nothing');
  assert.ok(leaving(await r.call('list'), id) > before, 'the turn starts a new leaving generation');
  await release(f, host, id);
  assert.equal(await host.exited, 0);
  c.close();
  r.close();
});

test('a retiring host waits for that turn when the task leaves the live set before its notification', () => retiresAfterTheNotificationTurn({ FAKE_CLAUDE_LEVEL_FIRST: '1' }));

// listsTheOwedTaskTurn ends a background task while Claude is idle and holds
// the turn that tells the model, which the session listing must show as owed
// until that turn runs.
async function listsTheOwedTaskTurn(env) {
  const f = fixture();
  const release = path.join(f.root, 'notify');
  await startHost(f, { env: { FAKE_CLAUDE_NOTIFY_RELEASE: release, ...env } });
  const c = new Client(f.socket);
  await c.call('subscribe');
  const id = randomUUID();
  await c.call('open', { sessionId: id, cwd: f.cwd });
  const uuid = randomUUID();
  await c.call('send', { sessionId: id, uuid, text: 'BACKGROUND 200' });
  await c.event(turnResult(id, uuid));
  await c.event((e) => e.sessionId === id && e.kind === 'state' && e.state === 'idle');
  const listed = async () => (await c.call('list')).sessions.find((s) => s.sessionId === id);
  await c.event((e) => e.sessionId === id && e.kind === 'sdk' && e.message.subtype === 'background_tasks_changed' && e.message.tasks.length === 0, 5000);
  await c.event((e) => e.sessionId === id && e.kind === 'sdk' && e.message.subtype === 'task_notification', 5000);
  const ended = await listed();
  assert.deepEqual([ended.state, ended.tasks, ended.taskTurnOwed], ['idle', [], true]);
  await c.event((e) => e.sessionId === id && e.kind === 'tasks' && e.taskTurnOwed === true, 5000);
  fs.writeFileSync(release, '');
  const paid = await c.event((e) => e.sessionId === id && e.kind === 'tasks' && e.taskTurnOwed === false, 5000);
  const notified = await c.event((e) => e.sessionId === id && e.kind === 'sdk' && e.message.type === 'result' && e.message.result.startsWith('notified:'), 5000);
  assert.ok(paid.seq < notified.seq, 'subscribers hear the owed turn start with the turn');
  assert.equal((await listed()).taskTurnOwed, false, 'the turn that reports the task pays it');
  c.close();
}

test('a session lists the turn it owes for a finished background task until that turn starts', () => listsTheOwedTaskTurn({}));

test('a session lists that turn as owed when the task leaves the live set before its notification', () => listsTheOwedTaskTurn({ FAKE_CLAUDE_LEVEL_FIRST: '1' }));

// retiresAfterAnAmbientTask drains the host while an ambient task runs. Its
// end starts no turn, so the session closes once the task leaves the live set.
async function retiresAfterAnAmbientTask(env) {
  const f = fixture();
  const host = await startHost(f, { env });
  const c = new Client(f.socket);
  await c.call('subscribe');
  const id = randomUUID();
  const { pid } = await c.call('open', { sessionId: id, cwd: f.cwd });
  const uuid = randomUUID();
  await c.call('send', { sessionId: id, uuid, text: 'AMBIENT 500' });
  await c.event(turnResult(id, uuid));
  await c.event((e) => e.sessionId === id && e.kind === 'state' && e.state === 'idle');
  await c.call('drain');
  await release(f, host, id);
  assert.equal(await Promise.race([host.exited, sleep(5000).then(() => 'still running')]), 0);
  assert.deepEqual(transcript(f, id).map((l) => l.reply), ['ambient:500']);
  assert.ok(!alive(pid));
  c.close();
}

test('a retiring host closes a session once an ambient task ends, since no turn follows it', () => retiresAfterAnAmbientTask({}));

test('a retiring host closes a session once an ambient task ends with the live set changing first', () => retiresAfterAnAmbientTask({ FAKE_CLAUDE_LEVEL_FIRST: '1' }));

test('past its drain grace a retiring host closes an idle session whose background task still runs and says which it stopped', async () => {
  const f = fixture();
  const host = await startHost(f, { env: { AGENTHAIL_CLAUDE_HOST_DRAIN_GRACE_MS: '1500' } });
  const c = new Client(f.socket);
  await c.call('subscribe');
  const id = randomUUID();
  const { pid } = await c.call('open', { sessionId: id, cwd: f.cwd });
  const uuid = randomUUID();
  await c.call('send', { sessionId: id, uuid, text: 'BACKGROUND 60000' });
  await c.event(turnResult(id, uuid));
  await c.event((e) => e.sessionId === id && e.kind === 'state' && e.state === 'idle');
  await c.call('drain');
  const r = new Client(retiringSocket(f, host));
  await r.call('subscribe', { after: 0 });
  await sleep(500);
  assert.ok(alive(pid), 'the session stays while its task runs inside the grace');
  const retired = await r.event((e) => e.sessionId === id && e.kind === 'retired', 5000);
  assert.match(retired.notice, /stopped these background tasks/);
  assert.match(retired.notice, new RegExp(`background shell \\(task-${uuid}\\)`));
  assert.equal(await host.exited, 0);
  assert.ok(!alive(pid));
  c.close();
  r.close();
});

test('past its drain grace a retiring host keeps a session whose background agent keeps Claude running', async () => {
  const f = fixture();
  const host = await startHost(f, { env: { AGENTHAIL_CLAUDE_HOST_DRAIN_GRACE_MS: '1000' } });
  const c = new Client(f.socket);
  await c.call('subscribe');
  const id = randomUUID();
  const { pid } = await c.call('open', { sessionId: id, cwd: f.cwd });
  const uuid = randomUUID();
  await c.call('send', { sessionId: id, uuid, text: 'AGENT 3000' });
  await c.event(turnResult(id, uuid));
  await c.call('drain');
  await sleep(1800);
  assert.ok(alive(pid), 'the session stays past the grace while its agent keeps Claude running');
  assert.equal(await host.exited, 0);
  assert.ok(!alive(pid));
  c.close();
});

test('a retiring host stays up until a subscriber that has fallen behind has read the notice of the session it closed', async () => {
  const f = fixture();
  const host = await startHost(f, { env: { AGENTHAIL_CLAUDE_HOST_DRAIN_GRACE_MS: '1500' } });
  const c = new Client(f.socket);
  await c.call('subscribe');
  const id = randomUUID();
  await c.call('open', { sessionId: id, cwd: f.cwd });
  const burst = randomUUID();
  await c.call('send', { sessionId: id, uuid: burst, text: 'BURST 4200' });
  await c.event(turnResult(id, burst));
  const background = randomUUID();
  await c.call('send', { sessionId: id, uuid: background, text: 'BACKGROUND 60000' });
  await c.event(turnResult(id, background));
  await c.event((e) => e.sessionId === id && e.kind === 'state' && e.state === 'idle');
  await c.call('drain');
  const behind = net.createConnection(retiringSocket(f, host));
  await new Promise((resolve) => behind.once('connect', resolve));
  behind.write(JSON.stringify({ id: 1, method: 'subscribe', params: { after: 0 } }) + '\n');
  behind.pause();
  await sleep(3000);
  assert.ok(alive(host.pid), 'the host waits for the subscriber to read what it was sent');
  const lines = readline.createInterface({ input: behind });
  const retired = await new Promise((resolve, reject) => {
    lines.on('line', (line) => {
      const { event } = JSON.parse(line);
      if (event?.sessionId === id && event.kind === 'retired') resolve(event);
    });
    lines.on('close', () => reject(new Error('the host hung up before the notice')));
  });
  assert.match(retired.notice, new RegExp(`background shell \\(task-${background}\\)`));
  assert.equal(await host.exited, 0);
  c.close();
});

test('past its drain grace a retiring host still lets a running turn end before it closes the session', async () => {
  const f = fixture();
  const host = await startHost(f, { env: { AGENTHAIL_CLAUDE_HOST_DRAIN_GRACE_MS: '300' } });
  const c = new Client(f.socket);
  await c.call('subscribe');
  const id = randomUUID();
  const { pid } = await c.call('open', { sessionId: id, cwd: f.cwd });
  const background = randomUUID();
  await c.call('send', { sessionId: id, uuid: background, text: 'BACKGROUND 60000' });
  await c.event(turnResult(id, background));
  const slow = randomUUID();
  await c.call('send', { sessionId: id, uuid: slow, text: 'SLOW 2000' });
  await c.event(running(id));
  await c.call('drain');
  const r = new Client(retiringSocket(f, host));
  await r.call('subscribe', { after: 0 });
  await sleep(1000);
  assert.ok(alive(pid), 'a busy session is not closed past the grace');
  const ended = await r.event(turnResult(id, slow), 5000);
  const retired = await r.event((e) => e.sessionId === id && e.kind === 'retired', 5000);
  assert.ok(ended.seq < retired.seq);
  assert.equal(await host.exited, 0);
  assert.deepEqual(transcript(f, id).map((l) => l.reply), ['background:60000', 'slow:2000']);
  c.close();
  r.close();
});

test('a retiring host does not close a session on the idle of a turn that ended before a message it passed on', async () => {
  const f = fixture();
  const host = await startHost(f, { env: { FAKE_CLAUDE_IDLE_AFTER_MS: '400' } });
  const c = new Client(f.socket);
  await c.call('subscribe');
  const id = randomUUID();
  await c.call('open', { sessionId: id, cwd: f.cwd });
  const first = randomUUID();
  await c.call('send', { sessionId: id, uuid: first, text: 'first' });
  await c.event((e) => e.sessionId === id && e.kind === 'state' && e.state === 'busy');
  await c.call('drain');
  const r = new Client(retiringSocket(f, host));
  await r.call('subscribe', { after: 0 });
  await release(f, host, id);
  await r.event(turnResult(id, first));
  const next = randomUUID();
  await r.call('send', { sessionId: id, uuid: next, text: 'next' });
  await r.event(turnResult(id, next), 5000);
  assert.equal(await host.exited, 0);
  assert.deepEqual(transcript(f, id).map((l) => l.reply), ['echo:first', 'echo:next']);
  c.close();
  r.close();
});

test('a retiring host does not close a session at the end of a turn while a message it passed on is untaken', async () => {
  const f = fixture();
  const host = await startHost(f, { env: { FAKE_CLAUDE_IDLE_AFTER_MS: '400' } });
  const c = new Client(f.socket);
  await c.call('subscribe');
  const id = randomUUID();
  await c.call('open', { sessionId: id, cwd: f.cwd });
  const first = randomUUID();
  await c.call('send', { sessionId: id, uuid: first, text: 'SLOW 600' });
  await c.event(running(id));
  await c.call('drain');
  const r = new Client(retiringSocket(f, host));
  await r.call('subscribe', { after: 0 });
  const next = randomUUID();
  await r.call('send', { sessionId: id, uuid: next, text: 'next' });
  await release(f, host, id);
  await r.event(turnResult(id, first), 5000);
  await r.event(turnResult(id, next), 5000);
  assert.equal(await host.exited, 0);
  assert.deepEqual(transcript(f, id).map((l) => l.reply), ['slow:600', 'echo:next']);
  c.close();
  r.close();
});

test('a Claude without session state events falls back to turn results and says so', async () => {
  const f = fixture();
  const host = await startHost(f, { env: { FAKE_CLAUDE_NO_STATE_EVENTS: '1' } });
  const c = new Client(f.socket);
  await c.call('subscribe');
  const id = randomUUID();
  await c.call('open', { sessionId: id, cwd: f.cwd });
  const uuid = randomUUID();
  await c.call('send', { sessionId: id, uuid, text: 'SLOW 60000' });
  await c.call('drain');
  await sleep(200);
  assert.equal(host.exitCode, null, 'a busy session is not closed');
  const r = new Client(retiringSocket(f, host));
  await release(f, host, id);
  await r.call('interrupt', { sessionId: id });
  assert.equal(await host.exited, 0);
  assert.match(host.stderrText, /without session state events/);
  assert.deepEqual(transcript(f, id).map((l) => l.reply), ['interrupted']);
  c.close();
  r.close();
});

test('closing a session ends its open requests instead of leaving them listed', async () => {
  const f = fixture();
  await startHost(f);
  const c = new Client(f.socket);
  await c.call('subscribe');
  const { id, request } = await openPending(f, c, 'TOOL');
  await c.call('close', { sessionId: id });
  assert.equal((await c.event((e) => e.kind === 'request_resolved' && e.requestId === request.requestId)).outcome, 'ended');
  assert.deepEqual((await c.call('list')).sessions, []);
  await assert.rejects(c.call('respond', { sessionId: id, requestId: request.requestId, decision: { behavior: 'allow' } }), { code: 'not_open' });
  c.close();
});

test('close stops a busy session now: it interrupts the turn and returns once Claude has exited', async () => {
  const f = fixture();
  await startHost(f);
  const c = new Client(f.socket);
  await c.call('subscribe');
  assert.equal((await c.call('hello')).closeStops, true);
  const id = randomUUID();
  const { pid } = await c.call('open', { sessionId: id, cwd: f.cwd });
  const uuid = randomUUID();
  await c.call('send', { sessionId: id, uuid, text: 'SLOW 60000' });
  await c.event(running(id));
  const started = Date.now();
  await c.call('close', { sessionId: id });
  assert.ok(Date.now() - started < 5000, `close took ${Date.now() - started} ms`);
  assert.ok(!alive(pid), 'Claude has exited when close returns');
  assert.deepEqual(transcript(f, id).map((l) => l.reply), ['interrupted']);
  c.close();
});

test('close waits for a session that has ended while its Claude is still exiting', async () => {
  const f = fixture();
  const host = await startHost(f, { env: { FAKE_CLAUDE_LINGER_MS: '1500' } });
  const c = new Client(f.socket);
  await c.call('subscribe');
  const idle = randomUUID();
  const busy = randomUUID();
  const { pid } = await c.call('open', { sessionId: idle, cwd: f.cwd });
  await c.call('open', { sessionId: busy, cwd: f.cwd });
  await c.call('send', { sessionId: busy, uuid: randomUUID(), text: 'SLOW 60000' });
  await c.event((e) => e.sessionId === busy && e.kind === 'state' && e.state === 'busy');
  await c.call('drain');
  const r = new Client(retiringSocket(f, host));
  assert.ok(alive(pid), 'the retired Claude is still exiting');
  await r.call('close', { sessionId: idle });
  assert.ok(!alive(pid), 'Claude has exited when close returns');
  await r.call('close', { sessionId: busy });
  assert.equal(await host.exited, 0);
  c.close();
  r.close();
});

test('an idle-only close refuses a working session and leaves its turn running', async () => {
  const f = fixture();
  await startHost(f);
  const c = new Client(f.socket);
  await c.call('subscribe');
  const id = randomUUID();
  const { pid } = await c.call('open', { sessionId: id, cwd: f.cwd });
  const uuid = randomUUID();
  await c.call('send', { sessionId: id, uuid, text: 'SLOW 1500' });
  await assert.rejects(c.call('close', { sessionId: id, ifIdle: true }), { code: 'busy' });
  assert.ok(alive(pid), 'Claude still runs');
  await c.event(turnResult(id, uuid));
  assert.deepEqual(transcript(f, id).map((l) => l.reply), ['slow:1500']);
  await c.event((e) => e.sessionId === id && e.kind === 'state' && e.state === 'idle');
  await c.call('close', { sessionId: id, ifIdle: true });
  assert.ok(!alive(pid), 'an idle session closes');
  c.close();
});

test('close kills a Claude that does not exit within the grace period', async () => {
  const f = fixture();
  const host = await startHost(f, { env: { AGENTHAIL_CLAUDE_HOST_CLOSE_GRACE_MS: '300' } });
  const c = new Client(f.socket);
  await c.call('subscribe');
  const id = randomUUID();
  const { pid } = await c.call('open', { sessionId: id, cwd: f.cwd });
  await c.call('send', { sessionId: id, uuid: randomUUID(), text: 'HANG' });
  await c.event((e) => e.sessionId === id && e.kind === 'state' && e.state === 'busy');
  const started = Date.now();
  await c.call('close', { sessionId: id });
  assert.ok(Date.now() - started < 3000, `close took ${Date.now() - started} ms`);
  assert.ok(!alive(pid), 'Claude has been killed when close returns');
  assert.match(host.stderrText, /did not exit 300 ms after close; killing it/);
  assert.deepEqual((await c.call('list')).sessions, []);
  c.close();
});

test('close stops an idle Claude that outlives its input, with the shells it started', async () => {
  const f = fixture();
  await startHost(f, { env: { AGENTHAIL_CLAUDE_HOST_CLOSE_GRACE_MS: '300', FAKE_CLAUDE_OUTLIVES_INPUT: '1' } });
  const c = new Client(f.socket);
  await c.call('subscribe');
  const id = randomUUID();
  const { pid } = await c.call('open', { sessionId: id, cwd: f.cwd });
  const uuid = randomUUID();
  await c.call('send', { sessionId: id, uuid, text: 'SHELL' });
  await c.event(turnResult(id, uuid));
  const shell = Number(transcript(f, id)[0].reply.split(':')[1]);
  assert.ok(alive(shell), 'the shell runs');
  const started = Date.now();
  await c.call('close', { sessionId: id });
  assert.ok(Date.now() - started < 5000, `close took ${Date.now() - started} ms`);
  assert.ok(!alive(pid), 'Claude has exited when close returns');
  for (let i = 0; i < 40 && alive(shell); i++) await sleep(50);
  assert.ok(!alive(shell), 'the shell Claude started is gone');
  c.close();
});

test('close ends the session and a send to it is refused', async () => {
  const f = fixture();
  await startHost(f);
  const c = new Client(f.socket);
  const id = randomUUID();
  const { pid } = await c.call('open', { sessionId: id, cwd: f.cwd });
  await c.call('close', { sessionId: id });
  for (let i = 0; i < 40 && alive(pid); i++) await sleep(50);
  assert.ok(!alive(pid));
  await assert.rejects(c.call('send', { sessionId: id, uuid: randomUUID(), text: 'x' }), { code: 'not_open' });
  assert.deepEqual((await c.call('list')).sessions, []);
  c.close();
});

test('a client that hangs up before its reply leaves the host running', async () => {
  const f = fixture();
  const host = await startHost(f);
  for (let i = 0; i < 200; i++) {
    const conn = net.createConnection(f.socket);
    const connected = await new Promise((resolve) => {
      conn.once('connect', () => resolve(true));
      conn.once('error', () => resolve(false));
    });
    if (!connected) break;
    conn.end(JSON.stringify({ id: 1, method: 'hello' }) + '\n');
    conn.destroy();
  }
  await sleep(200);
  assert.equal(host.exitCode, null, host.stderrText);
  const client = new Client(f.socket);
  assert.equal((await client.call('hello')).pid, host.pid);
  client.close();
});

test('open rejects a bad request', async () => {
  const f = fixture();
  await startHost(f);
  const c = new Client(f.socket);
  await assert.rejects(c.call('open', { cwd: 'relative' }), { code: 'invalid' });
  await assert.rejects(c.call('open', { cwd: f.cwd, sessionId: 'nope' }), { code: 'invalid' });
  await assert.rejects(c.call('open', { cwd: f.cwd, permissionMode: 'yolo' }), { code: 'invalid' });
  await assert.rejects(c.call('open', { cwd: f.cwd, effort: 'extreme' }), { code: 'invalid' });
  await assert.rejects(c.call('open', { cwd: f.cwd, configDir: 'relative/claude' }), { code: 'invalid' });
  await assert.rejects(c.call('nope'), { code: 'invalid' });
  c.close();
});

test('a send with images gives Claude image blocks before the text', async () => {
  const f = fixture();
  await startHost(f);
  const c = new Client(f.socket);
  await c.call('subscribe', { after: 0 });
  const id = randomUUID();
  await c.call('open', { sessionId: id, cwd: f.cwd });
  const png = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=', 'base64');
  const image = path.join(f.cwd, 'shot.png');
  fs.writeFileSync(image, png);
  const uuid = randomUUID();
  await c.call('send', { sessionId: id, uuid, text: 'what is this?', images: [{ path: image, mediaType: 'image/png' }], origin: { kind: 'human' } });
  await c.event(turnResult(id, uuid));
  const blocks = [
    { type: 'image', source: { type: 'base64', media_type: 'image/png', data: png.toString('base64') } },
    { type: 'text', text: 'what is this?' },
  ];
  assert.equal(transcript(f, id)[0].reply, `echo:${JSON.stringify(blocks)}`);
  const imageOnly = randomUUID();
  await c.call('send', { sessionId: id, uuid: imageOnly, text: '', images: [{ path: image, mediaType: 'image/png' }] });
  await c.event(turnResult(id, imageOnly));
  assert.equal(transcript(f, id)[1].reply, `echo:${JSON.stringify(blocks.slice(0, 1))}`);
  await assert.rejects(c.call('send', { sessionId: id, uuid: randomUUID(), text: 'x', images: [{ path: 'shot.png', mediaType: 'image/png' }] }), { code: 'invalid' });
  await assert.rejects(c.call('send', { sessionId: id, uuid: randomUUID(), text: 'x', images: [{ path: image, mediaType: 'image/webp' }] }), { code: 'invalid' });
  await assert.rejects(c.call('send', { sessionId: id, uuid: randomUUID(), text: '' }), { code: 'invalid' });
  c.close();
});

test('the host lists and announces the background tasks a session runs, marking ambient ones', async () => {
  const f = fixture();
  await startHost(f);
  const c = new Client(f.socket);
  await c.call('subscribe');
  const id = randomUUID();
  await c.call('open', { sessionId: id, cwd: f.cwd });
  const shell = randomUUID();
  await c.call('send', { sessionId: id, uuid: shell, text: 'BACKGROUND 1500' });
  const started = await c.event((e) => e.sessionId === id && e.kind === 'tasks' && e.tasks.length === 1, 5000);
  assert.equal(started.tasks[0].id, `task-${shell}`);
  assert.equal(started.tasks[0].type, 'local_bash');
  assert.equal(started.tasks[0].description, 'background shell');
  assert.equal(started.tasks[0].ambient, false);
  assert.ok(!Number.isNaN(Date.parse(started.tasks[0].since)));
  await c.event(turnResult(id, shell));
  const watcher = randomUUID();
  await c.call('send', { sessionId: id, uuid: watcher, text: 'AMBIENT 1500' });
  await c.event((e) => e.sessionId === id && e.kind === 'tasks' && e.tasks.length === 2, 5000);
  const listed = (await c.call('list')).sessions.find((s) => s.sessionId === id);
  assert.deepEqual(listed.tasks.map((t) => [t.id, t.ambient]), [[`task-${shell}`, false], [`ambient-${watcher}`, true]]);
  assert.equal(listed.tasks[0].since, started.tasks[0].since);
  await c.event((e) => e.sessionId === id && e.kind === 'tasks' && e.tasks.length === 0, 5000);
  assert.deepEqual((await c.call('list')).sessions.find((s) => s.sessionId === id).tasks, []);
  c.close();
});

test('a session lists the commands a person can run, one per name, and follows what Claude reports', async () => {
  const f = fixture();
  await startHost(f, { env: { FAKE_CLAUDE_TERMINAL_COMMANDS: 'statusline' } });
  const c = new Client(f.socket);
  await c.call('subscribe');
  const id = randomUUID();
  await c.call('open', { sessionId: id, cwd: f.cwd });
  const opened = await c.call('sessionCommands', { sessionId: id });
  assert.deepEqual(opened.commands.map((x) => [x.name, x.description]), [
    ['review', 'Review a pull request'],
    ['compact', 'Compact the conversation'],
    ['statusline', 'Set up the status line'],
    ['l5-probe', 'A project skill'],
  ]);
  assert.equal(opened.commands[0].argumentHint, '[pr]');
  const turn = randomUUID();
  await c.call('send', { sessionId: id, uuid: turn, text: 'SKILLS' });
  const changed = await c.event((e) => e.sessionId === id && e.kind === 'commands' && e.commands.some((x) => x.name === 'found-later'), 5000);
  assert.ok(!changed.commands.some((x) => x.name === 'statusline'), 'a terminal-only command is not offered');
  await c.event(turnResult(id, turn));
  assert.deepEqual((await c.call('sessionCommands', { sessionId: id })).commands, changed.commands);
  const listed = (await c.call('list')).sessions.find((s) => s.sessionId === id);
  assert.equal(listed.commands, undefined, 'the listing leaves the commands out, so it stays small');
  const alone = await c.call('session', { sessionId: id });
  assert.deepEqual([alone.sessionId, alone.pid, alone.requests, alone.commands], [listed.sessionId, listed.pid, listed.requests, undefined]);
  await assert.rejects(c.call('session', { sessionId: randomUUID() }), /not open/);
  c.close();
});

test('a folder is listed by a Claude that starts without hooks, MCP servers or a conversation, once however many ask', async () => {
  const f = fixture();
  await startHost(f);
  const c = new Client(f.socket);
  const root = path.join(f.cwd, 'claude-work');
  const [first, second] = await Promise.all([c.call('commands', { cwd: f.cwd, configDir: root }), c.call('commands', { cwd: f.cwd, configDir: root })]);
  assert.deepEqual(first.commands.map((x) => x.name), ['review', 'compact', 'statusline', 'l5-probe']);
  assert.deepEqual(second, first);
  const spawns = fs.readFileSync(path.join(f.claudeDir, 'spawns.jsonl'), 'utf8').trim().split('\n').map((l) => JSON.parse(l));
  assert.equal(spawns.length, 1);
  const [spawned] = spawns;
  assert.match(spawned.sessionId, /^00000000-0000-4000-8000-[0-9a-f]{12}$/);
  assert.equal(spawned.configDir, root);
  assert.equal(spawned.claudeaiMcp, 'false');
  assert.ok(spawned.argv.includes('--strict-mcp-config'));
  const settings = spawned.argv[spawned.argv.indexOf('--settings') + 1];
  assert.equal(JSON.parse(settings).disableAllHooks, true);
  assert.ok(!fs.existsSync(transcript(f, spawned.sessionId)), 'no conversation is written');
  for (let i = 0; i < 100 && alive(spawned.pid); i++) await sleep(20);
  assert.ok(!alive(spawned.pid), 'the listing Claude exits');
  assert.deepEqual(await c.call('commands', { cwd: f.cwd, configDir: root }), first);
  assert.equal(fs.readFileSync(path.join(f.claudeDir, 'spawns.jsonl'), 'utf8').trim().split('\n').length, 1, 'a fresh listing is answered from the cache');
  c.close();
});

test('a folder listing leaves out the terminal-only commands sessions of its Claude version reported', async () => {
  const f = fixture();
  const names = async (c) => (await c.call('commands', { cwd: f.cwd })).commands.map((x) => x.name);
  const first = await startHost(f, { env: { FAKE_CLAUDE_TERMINAL_COMMANDS: 'statusline' } });
  let c = new Client(f.socket);
  assert.ok((await names(c)).includes('statusline'), 'nothing is left out before any session has reported');
  await c.call('subscribe');
  const id = randomUUID();
  await c.call('open', { sessionId: id, cwd: f.cwd });
  const turn = randomUUID();
  await c.call('send', { sessionId: id, uuid: turn, text: 'hello' });
  await c.event(turnResult(id, turn));
  assert.deepEqual(await names(c), ['review', 'compact', 'l5-probe'], 'a cached listing drops what a session reported');
  c.close();
  first.kill('SIGKILL');
  await first.exited;

  const second = await startHost(f, { env: { FAKE_CLAUDE_VERSION: '2.2.0' } });
  c = new Client(f.socket);
  assert.deepEqual(await names(c), ['review', 'compact', 'l5-probe'], 'a restarted host remembers them');
  await c.call('subscribe');
  const other = randomUUID();
  await c.call('open', { sessionId: other, cwd: f.cwd });
  const next = randomUUID();
  await c.call('send', { sessionId: other, uuid: next, text: 'hello' });
  await c.event(turnResult(other, next));
  assert.ok((await names(c)).includes('statusline'), 'a session on another Claude version replaces what an older one reported');
  c.close();
  second.kill('SIGKILL');
});

test('a retiring host and its replacement both keep the terminal-only commands their sessions report', async () => {
  const f = fixture();
  const gate = path.join(f.root, 'init-gate');
  const old = await startHost(f, { env: { FAKE_CLAUDE_TERMINAL_COMMANDS: 'statusline', FAKE_CLAUDE_INIT_GATE: gate } });
  const c = new Client(f.socket);
  await c.call('subscribe');
  const early = randomUUID();
  await c.call('open', { sessionId: early, cwd: f.cwd });
  const first = randomUUID();
  await c.call('send', { sessionId: early, uuid: first, text: 'hello' });
  await c.call('drain');
  await release(f, old, early);
  assert.ok(await lockReleased(f));

  await startHost(f, { env: { FAKE_CLAUDE_TERMINAL_COMMANDS: 'l5-probe' } });
  const d = new Client(f.socket);
  await d.call('subscribe');
  const late = randomUUID();
  await d.call('open', { sessionId: late, cwd: f.cwd });
  const second = randomUUID();
  await d.call('send', { sessionId: late, uuid: second, text: 'hello' });
  await d.event(turnResult(late, second));
  fs.writeFileSync(gate, '');
  assert.equal(await old.exited, 0, 'the retiring host ends once its session has finished the turn');
  const recorded = JSON.parse(fs.readFileSync(path.join(f.state, 'terminal-commands.json'), 'utf8'));
  assert.deepEqual(recorded.names.sort(), ['l5-probe', 'statusline']);
  assert.deepEqual((await d.call('commands', { cwd: f.cwd })).commands.map((x) => x.name), ['review', 'compact']);
  c.close();
  d.close();
});

test('a listing that does not start in time is killed and refused, and folders are listed one at a time', async () => {
  const f = fixture();
  await startHost(f, { env: { FAKE_CLAUDE_INITIALIZE_MS: '2000', AGENTHAIL_CLAUDE_HOST_LISTING_TIMEOUT_MS: '600' } });
  const c = new Client(f.socket);
  const other = path.join(f.root, 'other');
  fs.mkdirSync(other);
  const started = Date.now();
  const results = await Promise.allSettled([c.call('commands', { cwd: f.cwd }), c.call('commands', { cwd: other })]);
  assert.deepEqual(results.map((r) => r.status), ['rejected', 'rejected']);
  assert.ok(Date.now() - started >= 1200, 'the second folder waits for the first listing to end');
  assert.match(results[0].reason.message, /did not list its commands/);
  const spawns = fs.readFileSync(path.join(f.claudeDir, 'spawns.jsonl'), 'utf8').trim().split('\n').map((l) => JSON.parse(l));
  assert.equal(spawns.length, 2);
  for (const spawned of spawns) {
    for (let i = 0; i < 100 && alive(spawned.pid); i++) await sleep(20);
    assert.ok(!alive(spawned.pid), 'a listing that timed out is killed');
  }
  c.close();
});

test('a checker runs sandboxed: no built-in tools, none of the person setup, and only its report', async () => {
  const f = fixture();
  const calls = path.join(f.root, 'agenthail-calls.jsonl');
  const agenthail = path.join(f.root, 'agenthail');
  fs.writeFileSync(
    agenthail,
    `#!${process.execPath}
require('node:fs').appendFileSync(${JSON.stringify(calls)}, JSON.stringify({ argv: process.argv.slice(2), env: process.env.AGENTHAIL_CHECK_TOKEN ?? null, token: require('node:fs').readFileSync(0, 'utf8') }) + '\\n');
process.stdout.write('{"result":"reported"}');
`,
    { mode: 0o755 },
  );
  const configDir = path.join(f.root, 'person-claude');
  fs.mkdirSync(configDir);
  fs.writeFileSync(
    path.join(configDir, 'settings.json'),
    JSON.stringify({
      model: 'claude-person-default',
      permissions: { allow: ['Bash(*)'] },
      apiKeyHelper: '/usr/bin/true',
      env: { ANTHROPIC_BASE_URL: 'http://127.0.0.1:9', HTTPS_PROXY: 'http://127.0.0.1:9', CHECKER_TEST_UNRELATED: 'x', ENABLE_TOOL_SEARCH: 'true' },
    }),
  );
  await startHost(f, { agenthail, env: { CHECKER_HOST_LEAK: 'x', ENABLE_TOOL_SEARCH: 'true', AGENTHAIL_CLAUDE_HOST_CHECKER_ENV: 'ENABLE_TOOL_SEARCH,CHECKER_HOST_LEAK' } });
  const c = new Client(f.socket);
  await c.call('subscribe', { after: 0 });
  const id = randomUUID();
  const checker = { run: id, token: 'run-secret', prompt: `CHECKER ${JSON.stringify({ missing: [{ breadth: 'typo tolerance', from: 'claude-prompt:2' }] })}` };
  await assert.rejects(c.call('open', { sessionId: id, cwd: f.cwd, checker: {} }), /names its run, token and prompt/);
  await assert.rejects(c.call('open', { sessionId: id, cwd: f.cwd, permissionMode: 'bypassPermissions', checker }), /own sandbox/);
  await c.call('open', { sessionId: id, cwd: f.cwd, configDir, checker });

  const [spawned] = fs.readFileSync(path.join(f.claudeDir, 'spawns.jsonl'), 'utf8').trim().split('\n').map((l) => JSON.parse(l));
  const argv = spawned.argv;
  const value = (flag) => {
    const inline = argv.find((a) => a.startsWith(`${flag}=`));
    if (inline !== undefined) return inline.slice(flag.length + 1);
    const at = argv.indexOf(flag);
    return at >= 0 ? argv[at + 1] : undefined;
  };
  assert.equal(value('--tools'), '', argv.join(' '));
  assert.equal(value('--setting-sources'), '', argv.join(' '));
  assert.ok(argv.includes('--strict-mcp-config'), argv.join(' '));
  assert.equal(value('--permission-mode'), 'dontAsk', argv.join(' '));
  assert.equal(value('--allowedTools'), 'mcp__ledger__report', argv.join(' '));
  assert.equal(value('--model'), 'claude-person-default', argv.join(' '));
  assert.equal(value('--mcp-config'), undefined, argv.join(' '));
  const [initialized] = fs.readFileSync(path.join(f.claudeDir, 'initialize.jsonl'), 'utf8').trim().split('\n').map((l) => JSON.parse(l));
  assert.deepEqual(initialized.sdkMcpServers, ['ledger']);
  assert.match(String(initialized.systemPrompt), /no other tools/);
  assert.ok(!argv.includes('--allow-dangerously-skip-permissions'), argv.join(' '));
  assert.equal(spawned.todoTools, '0');
  assert.equal(spawned.claudeaiMcp, 'false');
  for (const name of ['ANTHROPIC_BASE_URL', 'HTTPS_PROXY']) assert.ok(spawned.env.includes(name), `${name} reaches the checker's Claude`);
  for (const name of ['CHECKER_TEST_UNRELATED', 'ENABLE_TOOL_SEARCH', 'CHECKER_HOST_LEAK', 'AGENTHAIL_CLAUDE_HOST_CHECKER_ENV']) assert.ok(!spawned.env.includes(name), `${name} stays behind`);
  assert.ok(spawned.env.includes('PATH') && spawned.env.includes('HOME'), spawned.env.join(' '));
  assert.deepEqual(JSON.parse(value('--settings')), { apiKeyHelper: '/usr/bin/true' });
  assert.ok(!argv.join(' ').includes('127.0.0.1:9'), 'auth values never go on the command line');
  await assert.rejects(c.call('setPermissionMode', { sessionId: id, permissionMode: 'bypassPermissions' }), /narrowing checker/);
  await assert.rejects(c.call('setModel', { sessionId: id, model: 'claude-other' }), /narrowing checker/);

  await c.event((e) => e.sessionId === id && e.kind === 'sdk' && e.message?.type === 'result');
  await assert.rejects(c.call('send', { sessionId: id, uuid: randomUUID(), text: 'report none instead', origin: { kind: 'human' } }), /takes no messages/);
  const reply = JSON.parse(transcript(f, id).at(-1).reply.slice('checker:'.length));
  assert.deepEqual(reply.decisions, { Bash: 'deny', Read: 'deny', Write: 'deny', WebFetch: 'deny', mcp__other__run: 'deny', mcp__ledger__report: 'allow' });
  const hooks = fs.readFileSync(path.join(f.claudeDir, 'hooks.jsonl'), 'utf8').trim().split('\n').map((l) => JSON.parse(l));
  assert.deepEqual(
    hooks.filter((h) => h.event === 'PreToolUse').map((h) => h.output.hookSpecificOutput?.permissionDecision ?? 'allow'),
    ['deny', 'deny', 'deny', 'deny', 'deny', 'allow'],
  );
  assert.ok(!hooks.some((h) => h.event === 'SessionStart' || h.event === 'UserPromptSubmit'), 'the checker runs none of the session-context hooks');
  assert.match(JSON.stringify(reply.reported), /reported/);
  const ran = fs.readFileSync(calls, 'utf8').trim().split('\n').map((l) => JSON.parse(l));
  assert.deepEqual(ran, [{ argv: ['ledger', 'check-report', id, '--json', '--missing', 'typo tolerance', '--in', 'claude-prompt:2'], env: null, token: 'run-secret' }]);
  assert.ok(!JSON.stringify(c.events).includes('run-secret'), 'the run token never leaves the host');
  await c.call('close', { sessionId: id });
  await assert.rejects(c.call('open', { resume: id, cwd: f.cwd }), /narrowing checker; it is not resumed/);
  c.close();
});
