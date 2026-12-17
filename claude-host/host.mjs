// Agenthail's Claude session host. One long-lived process runs every Claude
// session Agenthail opens, each as a streaming-input SDK query whose CLI is
// spawned detached in its own process group, so the host can exit or restart
// without ending a turn. The daemon talks to it over a unix socket with
// newline-delimited JSON requests ({id, method, params}) and responses
// ({id, result} or {id, error: {code, message}}); a subscribed connection also
// receives {event} lines.
import { query } from '@anthropic-ai/claude-agent-sdk';
import { checkerOptions } from './checker.mjs';
import { execFile, spawn, spawnSync } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import readline from 'node:readline';
import { parseArgs } from 'node:util';

const PROTOCOL = 3;
const LOCK_FD = 3;
const MAX_EVENTS = Math.min(Number(process.env.AGENTHAIL_CLAUDE_HOST_MAX_EVENTS) || 4096, 4096);
const MAX_LINE = 1 << 20;
const MAX_SUBSCRIBER_BUFFER = 8 << 20;
const MAX_IMAGE_BYTES = 5 << 20;
const IMAGE_TYPES = new Set(['image/png', 'image/jpeg', 'image/gif']);
const OPEN_TIMEOUT_MS = 60_000;
const AGENTHAIL_MCP = 'agenthail';
const AGENTHAIL_MCP_TIMEOUT_MS = 3_700_000;
const TAKE_TIMEOUT_MS = 10_000;
const HUMAN_KEPT = 64;
// How long close waits for Claude to stop its turn and exit before it kills
// the process, and how long it then waits for the killed process to exit. Both
// together stay well inside the daemon's 20 s deadline for a stop.
const CLOSE_GRACE_MS = Number(process.env.AGENTHAIL_CLAUDE_HOST_CLOSE_GRACE_MS) || 5_000;
const KILL_WAIT_MS = 2_000;
const ORPHAN_RECHECK_MS = Number(process.env.AGENTHAIL_CLAUDE_HOST_ORPHAN_RECHECK_MS) || 30_000;
const SUBSCRIBER_FLUSH_MS = 5_000;
// How long after a session's last activity a host closes it at its next
// idle point without the daemon's release: its prompt cache has expired by
// then, so no idle compaction is left to wait for. A retiring host also stops
// waiting for its background tasks then; a task a worker keeps restarting
// never ends, and the session would hold this host and its runtime for good.
const DRAIN_GRACE_MS = Number(process.env.AGENTHAIL_CLAUDE_HOST_DRAIN_GRACE_MS) || 60 * 60_000;
const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const PERMISSION_MODES = new Set(['default', 'manual', 'acceptEdits', 'bypassPermissions', 'plan', 'dontAsk', 'auto']);
const EFFORTS = new Set(['low', 'medium', 'high', 'xhigh', 'max']);

function validCompactWindow(window) {
  if (window === 'default' || window === 'auto') return true;
  return /^\d+$/.test(window) && Number(window) >= 100000 && Number(window) <= 1000000;
}

function compactWindowSetting(window) {
  return window === 'auto' ? 'auto' : Number(window);
}
const MAX_REQUEST_INPUT = 16 << 10;
const MAX_REQUEST_TEXT = 2000;
const MAX_SETTINGS = 2000;
// A command listing starts Claude for a folder without a conversation. Its
// session id starts with this prefix, so Agenthail does not take the
// process's session record for a session.
const LISTING_SESSION_PREFIX = '00000000-0000-4000-8000-';
const LISTING_FRESH_MS = 5 * 60_000;
const LISTING_TIMEOUT_MS = Number(process.env.AGENTHAIL_CLAUDE_HOST_LISTING_TIMEOUT_MS) || 15_000;
const MAX_LISTINGS = 64;
const DECLINED = 'The person declined this request.';
const WITHDRAWN = 'The request was withdrawn before anyone answered it.';
const ASK_THROUGH_AGENTHAIL = 'Agenthail did not show this to the person. Ask with agenthail_ask instead: a decision for the person (spending, a change to how they use the system, a new feature) takes decides, your scoped item and the views it rests on; a direct question about what the person meant takes decides: intent. Your turn does not wait on it.';

const { values: args } = parseArgs({
  options: {
    socket: { type: 'string' },
    state: { type: 'string' },
    claude: { type: 'string' },
    version: { type: 'string' },
    agenthail: { type: 'string' },
    'owner-grace-ms': { type: 'string' },
  },
});
for (const name of ['socket', 'state', 'claude', 'version', 'owner-grace-ms']) {
  if (!args[name]) fail(`--${name} is required`);
}
const OWNER_GRACE_MS = Number(args['owner-grace-ms']);
if (!(OWNER_GRACE_MS > 0)) fail(`--owner-grace-ms must be a positive number of milliseconds, not ${args['owner-grace-ms']}`);
holdLock(path.join(args.state, 'lock'));

const sessions = new Map();
const orphans = loadOrphans(path.join(args.state, 'state.json'));
const settings = loadSettings(path.join(args.state, 'settings.json'));
const terminalCommandsFile = path.join(args.state, 'terminal-commands.json');
const terminalCommands = { version: '', names: new Set(), stamp: '' };
const events = [];
const subscribers = new Set();
let seq = 0;
let draining = false;
let retiredAt = 0;
// Replies not yet written; a retiring host writes them before it exits.
let replying = 0;
let exiting = false;
let listening = args.socket;
let retiring = null;
let stateEventsMissing = false;
// The daemon follows this host with a subscription. A host none follows for
// the owner grace retires, letting its sessions go at their next idle point,
// and closes those still open after another grace, so a daemon that stopped
// or crashed leaves no host behind.
let ownerTimer = null;
let ownerless = false;
let ownerExpiries = 0;
let shuttingDown = false;

class HostError extends Error {
  constructor(code, message) {
    super(message);
    this.code = code;
  }
}

// StartError is a Claude process that ended before it initialized. One that
// ran and exited with an error code refused the conversation, such as a
// workspace it does not trust; one that could not be spawned or was killed
// did not get to decide.
class StartError extends Error {
  constructor(message, status) {
    super(message);
    this.refused = status.code !== null && status.code !== 0 && !status.error;
  }
}

class Session {
  constructor(id, cwd, permissionMode, model) {
    this.id = id;
    this.cwd = cwd;
    this.permissionMode = permissionMode;
    this.model = model;
    this.window = 'default';
    this.pending = new Map();
    this.pid = 0;
    this.started = '';
    this.state = 'starting';
    this.openedAt = new Date().toISOString();
    this.accepted = new Set();
    this.inbox = [];
    this.ended = false;
    this.wake = null;
    this.stderr = '';
    this.query = null;
    this.done = null;
    this.stateEvents = false;
    this.guessesIdle = false;
    this.quiet = true;
    this.released = false;
    this.leaving = 0;
    this.activeAt = Date.now();
    this.graceTimer = null;
    this.tasks = [];
    this.taskSince = new Map();
    this.owed = new Set();
    this.running = false;
    this.turnRunning = false;
    this.passed = new Map();
    this.results = 0;
    this.interruptOwed = false;
    this.human = [];
    this.preface = '';
    this.ambient = new Set();
    this.context = null;
    this.measuring = null;
    this.offered = null;
    this.commands = null;
    this.terminalCommands = new Set();
    this.mcpToken = '';
    this.agenthail = 'absent';
    this.opening = Promise.resolve();
    this.attaching = Promise.resolve();
  }

  attachAgenthail(mcp) {
    const attached = this.attaching.catch(() => {}).then(async () => {
      try {
        const result = await this.query.setMcpServers(agenthailServer(mcp));
        const failed = result?.errors?.[AGENTHAIL_MCP];
        if (failed) throw new HostError('mcp_failed', `the agenthail MCP server did not connect: ${failed}`);
      } catch (error) {
        this.agenthail = 'absent';
        throw error;
      }
      this.mcpToken = mcp.token;
      this.agenthail = 'attached';
    });
    this.attaching = attached;
    return attached;
  }

  async reconnectAgenthail() {
    await this.attaching.catch(() => {});
    const status = (await this.query.mcpServerStatus()).find((server) => server.name === AGENTHAIL_MCP)?.status;
    if (!status || status === 'connected' || status === 'disabled') return false;
    await this.query.reconnectMcpServer(AGENTHAIL_MCP);
    return true;
  }

  // setCommands keeps the commands a person can run in the session, without
  // the ones Claude says only a terminal runs.
  setCommands(commands) {
    if (Array.isArray(commands)) this.offered = commands;
    if (!this.offered) return;
    const next = runnableCommands(this.offered, this.terminalCommands);
    if (JSON.stringify(next) === JSON.stringify(this.commands)) return;
    this.commands = next;
    emit(this.id, 'commands', { commands: next });
  }

  // measureAfter records, off the message loop and one result at a time, the
  // context window Claude runs the main model with. A turn result counts
  // usage for every model the turn called, side queries included, so Claude's
  // own context report names which entry is the main model's. The transcript
  // records no window size.
  measureAfter(result) {
    const measuring = (this.measuring ?? Promise.resolve()).then(() => this.measure(result)).catch(() => {});
    this.measuring = measuring;
    measuring.then(() => {
      if (this.measuring === measuring) this.measuring = null;
    });
  }

  async measure(result) {
    const usage = await Promise.race([this.query.getContextUsage({ detail: 'summary' }), timeout(5_000, 'context report')]);
    const window = result.modelUsage?.[usage?.model]?.contextWindow;
    const context = {
      window: Number.isInteger(window) && window > 0 ? window : 0,
      model: usage?.model ?? '',
      autoCompact: autoCompactOf(usage),
    };
    if (!context.window && !context.autoCompact) return;
    if (JSON.stringify(this.context) === JSON.stringify(context)) return;
    this.context = context;
    emit(this.id, 'context', { contextWindow: context.window, contextModel: context.model, autoCompact: context.autoCompact });
  }

  async *input() {
    for (;;) {
      while (this.inbox.length) {
        const { message, taken } = this.inbox.shift();
        taken();
        yield message;
      }
      if (this.ended) return;
      await new Promise((resolve) => (this.wake = resolve));
      this.wake = null;
    }
  }

  push(message) {
    const taken = new Promise((resolve) => this.inbox.push({ message, taken: resolve }));
    this.wake?.();
    return taken;
  }

  // end closes Claude's input. Claude then refuses every prompt it still
  // waits on, so those requests end here rather than stay listed unanswerable.
  end() {
    this.ended = true;
    clearTimeout(this.graceTimer);
    this.endRequests();
    this.wake?.();
  }

  endRequests() {
    for (const pending of [...this.pending.values()]) pending.settle('ended', pending.refused);
  }

  // owe records work Claude was handed while idle and has yet to start a turn
  // for: a message the host passed it, or a background task that ended, which
  // Claude reports idle before it starts the turn telling the model. Claude
  // reports idle only with its queue empty, so a turn it starts takes all of
  // it; a message it answers is also known by the uuids its replies carry.
  owe(key) {
    this.owed.add(key);
  }

  // foreground is whether a turn runs. Claude 2.1.325 stays running while a
  // background agent runs after its turn's result, and takes a message then at
  // once, so the session's state follows its turns: one starts as Claude
  // leaves idle, as the host passes it a message, or as Claude answers in the
  // main thread again without having gone idle; it ends with its result. A
  // prompt from a background agent does not start one. A turn that ends
  // while a message the host passed is still untaken leaves Claude about to
  // start the next: passed holds those until a turn names them in its
  // user_message_uuids, or Claude, idle with its queue empty, has taken all.
  // Claude reports idle just after a turn's result, so its idle covers only
  // the messages passed before that result: one passed after it is still
  // Claude's next turn, and the session stays busy for it.
  foreground(running) {
    this.turnRunning = running;
    this.setState(running ? 'busy' : 'idle');
  }

  turnStarted() {
    const owedTask = this.taskTurnOwed();
    this.owed.clear();
    if (owedTask) this.emitTasks();
    if (this.interruptOwed) {
      this.interruptOwed = false;
      this.query?.interrupt().catch((error) => log(`interrupt Claude ${this.pid} as its turn started: ${error.message}`));
    }
  }

  // interrupt stops the running turn. Claude ignores an interrupt that comes
  // before it starts the turn for a message it took, so that one is sent
  // again as the turn starts. A turn owed for a finished background task may
  // start first, so then the interrupt is not sent again.
  async interrupt() {
    const owed = [...this.owed];
    if (!this.running && owed.length > 0 && owed.every((key) => !key.startsWith('task:'))) this.interruptOwed = true;
    await this.query.interrupt();
  }

  // emitTasks tells subscribers the session's background work changed: its
  // live tasks, or the turn owed for one that ended.
  emitTasks() {
    emit(this.id, 'tasks', { tasks: this.describeTasks(), taskTurnOwed: this.taskTurnOwed() });
  }

  setState(state) {
    if (this.state === state) return;
    this.state = state;
    if (state === 'idle') this.idleSince = new Date().toISOString();
    if (state !== 'idle') this.unrelease();
    this.activeAt = Date.now();
    this.armGrace();
    emit(this.id, 'state', { state });
    this.retireIfDone();
  }

  // A host leaves a session, retiring or to apply a new compact window, only
  // once Claude is idle with no open request, no background task and no turn
  // owed, since closing ends the process and every task it runs, and only once
  // the daemon has released it or the session's grace is over: the daemon
  // keeps a session whose prompt cache it can still compact. The next message
  // resumes the conversation, on the new host when this one retires.
  // A Claude that ended a turn without reporting its states leaves idle a
  // guess that a turn it started itself may still be running, so such a
  // session retires only as a turn result arrives.
  // settled is no turn running, no open request, no background task and no
  // turn owed.
  settled() {
    return this.state === 'idle' && this.pending.size === 0 && this.tasks.length === 0 && this.owed.size === 0;
  }

  // A turn ends at its result, but Claude reports itself idle only later, and
  // keeps running while a background agent does. A message passed in that gap
  // starts Claude's next turn, so the host leaves a session only once Claude
  // itself is idle.
  leavable() {
    return this.settled() && !this.running;
  }

  // A release holds for what the daemon saw when it decided. New work or a
  // new compact window starts a new leaving generation, which the daemon
  // decides again: one it releases with an older generation is refused.
  unrelease() {
    this.released = false;
    this.leaving++;
  }

  // The grace runs from the session's last activity, and on a retiring host
  // from the retire at the earliest.
  graceOver() {
    return Date.now() - Math.max(this.activeAt, retiredAt) >= DRAIN_GRACE_MS;
  }

  armGrace() {
    clearTimeout(this.graceTimer);
    this.graceTimer = null;
    if (this.ended || (!draining && this.pendingWindow === undefined)) return;
    const left = Math.max(this.activeAt, retiredAt) + DRAIN_GRACE_MS - Date.now();
    this.graceTimer = setTimeout(() => this.retireIfDone(), Math.max(left, 0) + 10);
    this.graceTimer.unref();
  }

  // Once a retiring host's grace for the session is over, live background
  // tasks no longer keep it; it still retires only idle with no open request
  // and no turn owed.
  retirable() {
    if (this.leavable()) return true;
    return this.graceOver() && this.state === 'idle' && !this.running && this.pending.size === 0 && this.owed.size === 0;
  }

  retireIfDone({ turnEnded = false } = {}) {
    if (this.guessesIdle && !turnEnded && !this.quiet) return;
    const free = this.released || ownerless || this.graceOver();
    const leaving = draining ? free && this.retirable() : this.pendingWindow !== undefined && free && this.leavable();
    if (this.ended || !this.query || !leaving) return;
    if (this.measuring) {
      this.measuring.then(() => this.retireIfDone({ turnEnded }));
      return;
    }
    const stopped = this.describeTasks();
    if (!draining) log(`closing session ${this.id} (pid ${this.pid}) so its next message opens it with compact window ${this.pendingWindow}`);
    else log(`retiring session ${this.id} (pid ${this.pid}), now idle${stopped.length ? `, stopping ${stopped.length} background tasks` : ''}`);
    if (stopped.length) emit(this.id, 'retired', { notice: retiredNotice(stopped) });
    this.end();
    this.query.close();
  }

  // ask holds a permission request or question until a person answers it.
  ask(tool, input, options) {
    if (tool === 'AskUserQuestion' && this.agenthail === 'attached') return Promise.resolve({ behavior: 'deny', message: ASK_THROUGH_AGENTHAIL });
    return this.hold(permissionRequest(tool, input, options), { input, suggestions: options.suggestions }, options.signal, { behavior: 'deny', message: WITHDRAWN });
  }

  // elicit holds an MCP server's request for input until a person answers it.
  // One nobody answered is cancelled, which MCP gives a dismissed request.
  elicit(elicitation, options) {
    return this.hold(elicitationRequest(elicitation, options), {}, options.signal, { action: 'cancel' });
  }

  // hold keeps a request open until a person answers it. It has no deadline:
  // it ends only with an answer, Claude withdrawing it (an interrupt or a turn
  // that ended), or the session's end, which settle it as refused.
  hold(request, held, signal, refused) {
    if (this.ended) return Promise.resolve(refused);
    return new Promise((resolve) => {
      const withdraw = () => settle('withdrawn', refused);
      const settle = (outcome, result) => {
        if (!this.pending.delete(request.requestId)) return;
        signal?.removeEventListener('abort', withdraw);
        emit(this.id, 'request_resolved', { requestId: request.requestId, outcome });
        resolve(result);
        this.retireIfDone();
      };
      this.pending.set(request.requestId, { request, ...held, refused, settle });
      emit(this.id, 'request_opened', { request });
      if (signal?.aborted) withdraw();
      else signal?.addEventListener('abort', withdraw, { once: true });
    });
  }

  remember() {
    settings.set(this.id, { permissionMode: this.permissionMode, model: this.model, ...(this.effort ? { effort: this.effort } : {}), ...(typeof this.autoCompactEnabled === 'boolean' ? { autoCompactEnabled: this.autoCompactEnabled } : {}), ...(this.window !== 'default' ? { autoCompactWindow: this.window } : {}), ...(this.pendingWindow !== undefined ? { pendingAutoCompactWindow: this.pendingWindow } : {}), ...(this.checker ? { checker: this.checker } : {}), updatedAt: new Date().toISOString() });
    writeSettings();
  }

  describe() {
    return {
      sessionId: this.id,
      pid: this.pid,
      cwd: this.cwd,
      state: this.state,
      openedAt: this.openedAt,
      permissionMode: this.permissionMode,
      model: this.model,
      modelPrefix: this.modelPrefix ?? '',
      effort: this.effort ?? '',
      ...(this.checker ? { checker: this.checker } : {}),
      contextWindow: this.context?.window ?? 0,
      contextModel: this.context?.model ?? '',
      autoCompact: this.context?.autoCompact ?? null,
      autoCompactEnabled: this.autoCompactEnabled ?? null,
      autoCompactWindow: this.window ?? 'default',
      pendingAutoCompactWindow: this.pendingWindow ?? null,
      leaving: this.leaving,
      requests: [...this.pending.values()].map((p) => p.request),
      tasks: this.describeTasks(),
      taskTurnOwed: this.taskTurnOwed(),
      turn: this.turnRunning ? 'running' : 'ended',
      ...(this.idleSince ? { idleSince: this.idleSince } : {}),
    };
  }

  // taskTurnOwed is a background task that ended while Claude was idle and
  // whose turn telling the model has not started: its work is not done yet.
  taskTurnOwed() {
    for (const key of this.owed) if (key.startsWith('task:')) return true;
    return false;
  }

  // describeTasks lists the live background tasks Claude last reported, with
  // when this host first saw each one.
  describeTasks() {
    return this.tasks.map((task) => ({
      id: task.task_id,
      type: task.task_type ?? '',
      description: task.description ?? '',
      parentId: task.parent_task_id ?? '',
      ambient: task.ambient === true,
      since: this.taskSince.get(task.task_id),
    }));
  }
}

const methods = {
  // closeStops tells clients that close interrupts a running turn, so they need
  // not interrupt first.
  hello: () => ({ protocol: PROTOCOL, hostVersion: args.version, pid: process.pid, closeStops: true }),
  open,
  send,
  // interrupt stops the running turn and is refused when none runs: Claude
  // 2.1.325 stops the background agents of a session whose turn has ended.
  interrupt: async ({ sessionId }) => {
    const s = session(sessionId);
    if (!s.turnRunning) throw new HostError('idle', `Claude session ${s.id} has no turn running`);
    await s.interrupt();
    return {};
  },
  respond: ({ sessionId, requestId, decision }) => {
    const s = session(sessionId);
    const pending = s.pending.get(requestId);
    if (!pending) throw new HostError('stale', `request ${requestId} is not open in session ${sessionId}: it was answered or withdrawn`);
    const { outcome, result } = decide(pending, decision);
    pending.settle(outcome, result);
    return { outcome };
  },
  setModel: async ({ sessionId, model }) => {
    if (typeof model !== 'string' || model === '' || /\s/.test(model)) throw new HostError('invalid', 'model must be one model name');
    const s = unsandboxed(sessionId);
    await s.query.setModel(await prefixedModel(s, s.modelPrefix, model));
    s.model = model;
    s.remember();
    return s.describe();
  },
  reconnectAgenthail: async () => {
    const attached = [...sessions.values()].filter((s) => s.agenthail === 'attached' && s.query && !s.ended);
    const outcomes = await Promise.all(attached.map((s) => s.reconnectAgenthail().then((done) => (done ? s.id : ''), (error) => ({ id: s.id, error: error.message }))));
    return {
      reconnected: outcomes.filter((outcome) => typeof outcome === 'string' && outcome),
      failed: outcomes.filter((outcome) => typeof outcome === 'object'),
    };
  },
  replaceMcp: async ({ sessionId, mcp }) => {
    validMcp(mcp);
    const s = unsandboxed(sessionId);
    await s.opening;
    await s.attachAgenthail(mcp);
    return s.describe();
  },
  setModelPrefix: async ({ sessionId, modelPrefix }) => {
    validModelPrefix(modelPrefix);
    const s = unsandboxed(sessionId);
    await s.opening;
    const model = await prefixedModel(s, modelPrefix, s.model);
    await s.query.setModel(model || undefined);
    s.modelPrefix = modelPrefix;
    return s.describe();
  },
  setEffort: async ({ sessionId, effort }) => {
    if (!EFFORTS.has(effort)) throw new HostError('invalid', `unknown effort: ${effort}`);
    const s = unsandboxed(sessionId);
    await s.query.applyFlagSettings({ effortLevel: effort });
    s.effort = effort;
    s.remember();
    return s.describe();
  },
  setAutoCompact: async ({ sessionId, enabled }) => {
    if (typeof enabled !== 'boolean') throw new HostError('invalid', 'enabled must be true or false');
    const s = unsandboxed(sessionId);
    await s.query.applyFlagSettings({ autoCompactEnabled: enabled });
    s.autoCompactEnabled = enabled;
    s.remember();
    await s.measure({ modelUsage: s.context?.model ? { [s.context.model]: { contextWindow: s.context.window } } : {} }).catch(() => {});
    return s.describe();
  },
  setAutoCompactWindow: async ({ sessionId, window }) => {
    if (typeof window !== 'string' || !validCompactWindow(window)) throw new HostError('invalid', 'window is default, auto or a token count from 100000 to 1000000');
    if (typeof sessionId !== 'string' || !UUID.test(sessionId)) throw new HostError('invalid', `session id must be a uuid: ${sessionId}`);
    const kept = sessions.has(sessionId) ? undefined : (settings.get(sessionId) ?? {});
    if (kept && !kept.checker) {
      const { pendingAutoCompactWindow, ...rest } = kept;
      const current = kept.autoCompactWindow ?? 'default';
      settings.set(sessionId, window === current ? rest : { ...rest, pendingAutoCompactWindow: window });
      writeSettings();
      return { sessionId, autoCompactWindow: current, pendingAutoCompactWindow: window === current ? null : window };
    }
    const s = unsandboxed(sessionId);
    s.pendingWindow = window === s.window ? undefined : window;
    s.unrelease();
    s.remember();
    s.armGrace();
    s.retireIfDone();
    return s.describe();
  },
  setPermissionMode: async ({ sessionId, permissionMode }) => {
    if (!PERMISSION_MODES.has(permissionMode)) throw new HostError('invalid', `unknown permission mode: ${permissionMode}`);
    const s = unsandboxed(sessionId);
    await s.query.setPermissionMode(permissionMode);
    s.permissionMode = permissionMode;
    s.remember();
    emit(s.id, 'permission_mode', { permissionMode });
    return s.describe();
  },
  // logs is the tail of what the session's Claude process wrote to stderr,
  // which the host keeps while the session is open.
  logs: ({ sessionId }) => {
    const s = session(sessionId);
    return { sessionId: s.id, pid: s.pid, stderr: s.stderr };
  },
  // close stops the session now: it interrupts a running turn, closes
  // Claude's input and returns once the process has exited, killing it if it
  // has not within the grace period. A session that has ended but whose
  // Claude is still exiting is waited for the same way.
  // With ifIdle it closes only a settled session and refuses one that is
  // working, deciding in the same step that ends its input.
  close: async ({ sessionId, ifIdle = false }) => {
    const s = sessions.get(sessionId) ?? session(sessionId);
    if (ifIdle && !s.ended && !s.settled()) throw new HostError('busy', `Claude session ${s.id} is working`);
    const deadline = Date.now() + CLOSE_GRACE_MS;
    if (!s.ended && s.state !== 'idle') {
      s.endRequests();
      await by(deadline, s.query?.interrupt());
    }
    s.end();
    if (!(await by(deadline, s.done.then(() => true)))) {
      log(`Claude ${s.pid} for session ${s.id} did not exit ${CLOSE_GRACE_MS} ms after close; killing it`);
      killSession(s);
      if (!(await by(Date.now() + KILL_WAIT_MS, s.done.then(() => true)))) {
        throw new HostError('stuck', `Claude ${s.pid} for session ${s.id} did not exit after it was killed`);
      }
    }
    // done also settles when Claude ends its output but its process lingers.
    killSession(s);
    return {};
  },
  // release lets the host close a session it keeps for the daemon, retiring
  // or waiting to apply a new compact window, at the session's next idle
  // point. leaving is the session's leaving generation the daemon decided on.
  release: ({ sessionId, leaving }) => {
    const s = session(sessionId);
    if (!draining && s.pendingWindow === undefined) throw new HostError('not_leaving', 'the host keeps this session; only one it retires or reopens for a new compact window is released');
    if (leaving !== s.leaving) throw new HostError('stale', `the release was decided at leaving generation ${leaving}, and the session has since worked or changed its compact window (now ${s.leaving})`);
    s.released = true;
    s.retireIfDone();
    return {};
  },
  commands: listCommands,
  session: ({ sessionId }) => session(sessionId).describe(),
  sessionCommands: ({ sessionId }) => ({ commands: session(sessionId).commands }),
  list: () => ({
    sessions: [...sessions.values()].map((s) => s.describe()),
    orphans: liveOrphans(),
    draining,
  }),
  drain: async () => {
    retiring ??= retire().catch((error) => {
      retiring = null;
      throw error;
    });
    await retiring;
    for (const s of [...sessions.values()]) s.retireIfDone();
    setTimeout(exitWhenDrained, 100);
    return { sessions: sessions.size };
  },
};

async function open(params) {
  if (draining) throw new HostError('draining', 'the Claude host is shutting down; open again on the next host');
  if (params.resume && params.sessionId) throw new HostError('invalid', 'pass resume or sessionId, not both');
  const id = params.resume || params.sessionId || randomUUID();
  if (!UUID.test(id)) throw new HostError('invalid', `session id must be a uuid: ${id}`);
  if (params.permissionMode && !PERMISSION_MODES.has(params.permissionMode)) {
    throw new HostError('invalid', `unknown permission mode: ${params.permissionMode}`);
  }
  if (params.effort && !EFFORTS.has(params.effort)) throw new HostError('invalid', `unknown effort: ${params.effort}`);
  for (const name of ['model', 'agent', 'name', 'preface']) {
    if (params[name] !== undefined && typeof params[name] !== 'string') throw new HostError('invalid', `${name} must be a string`);
  }
  if (params.checker !== undefined) {
    for (const name of ['run', 'token', 'prompt']) {
      if (typeof params.checker?.[name] !== 'string' || !params.checker[name].trim()) throw new HostError('invalid', `a checker names its run, token and prompt; ${name} is missing`);
    }
    if (params.resume || params.permissionMode || params.agent) {
      throw new HostError('invalid', 'a checker starts fresh in its own sandbox, without resume, permission mode or agent');
    }
  }
  if (params.configDir !== undefined && (typeof params.configDir !== 'string' || !path.isAbsolute(params.configDir))) {
    throw new HostError('invalid', `configDir must be an absolute path: ${params.configDir}`);
  }
  if (params.modelPrefix !== undefined) validModelPrefix(params.modelPrefix);
  if (params.env !== undefined) {
    validEnv(params.env);
    if (params.checker !== undefined) throw new HostError('invalid', 'a checker runs with its own environment');
  }
  if (params.mcp !== undefined) {
    validMcp(params.mcp);
    if (params.checker !== undefined) throw new HostError('invalid', 'a checker runs without the agenthail MCP server');
  }
  const extraArgs = {
    ...(params.name ? { name: params.name } : {}),
  };
  const existing = sessions.get(id);
  if (existing) {
    await existing.opening;
    if (params.mcp && params.mcp.token !== existing.mcpToken) {
      const failed = await existing.attachAgenthail(params.mcp).then(() => '', (error) => error.message);
      if (failed) return { ...existing.describe(), mcpError: failed };
    }
    return existing.describe();
  }
  await refuseRunningOrphan(id);
  const cwd = params.cwd;
  if (typeof cwd !== 'string' || !path.isAbsolute(cwd) || !fs.statSync(cwd, { throwIfNoEntry: false })?.isDirectory()) {
    throw new HostError('invalid', `cwd must be an existing absolute directory: ${cwd}`);
  }

  // Claude starts a resumed conversation in the settings' default mode and
  // model, so a resume without them reopens in the ones it last ran with here.
  const kept = params.resume ? settings.get(id) : undefined;
  if (kept?.checker) throw new HostError('invalid', `session ${id} was a narrowing checker; it is not resumed`);
  const checker = params.checker ? checkerOptions({ run: params.checker.run, token: params.checker.token, configDir: params.configDir, agenthail: args.agenthail }) : null;
  const permissionMode = checker?.permissionMode || params.permissionMode || kept?.permissionMode || '';
  const model = params.model || checker?.model || kept?.model || '';
  const effort = params.effort || kept?.effort || '';
  const s = new Session(id, cwd, permissionMode, model);
  s.effort = effort;
  if (typeof kept?.autoCompactEnabled === 'boolean') s.autoCompactEnabled = kept.autoCompactEnabled;
  const keptWindow = validCompactWindow(kept?.autoCompactWindow ?? '') ? kept.autoCompactWindow : 'default';
  const pendingWindow = validCompactWindow(kept?.pendingAutoCompactWindow ?? '') ? kept.pendingAutoCompactWindow : undefined;
  s.window = pendingWindow ?? keptWindow;
  const flagSettings = {
    ...(typeof s.autoCompactEnabled === 'boolean' ? { autoCompactEnabled: s.autoCompactEnabled } : {}),
    ...(s.window !== 'default' ? { autoCompactWindow: compactWindowSetting(s.window) } : {}),
  };
  s.checker = params.checker?.run ?? '';
  s.preface = params.preface ?? '';
  // Claude runs SessionStart before the server is attached, so a conversation opened with it counts as having it.
  if (params.mcp) s.agenthail = 'attached';
  let opened;
  s.opening = new Promise((resolve, reject) => (opened = { resolve, reject }));
  s.opening.catch(() => {});
  sessions.set(id, s);
  let exited;
  const exit = new Promise((resolve) => (exited = resolve));
  let init;
  try {
    const { env: checkerEnv, ...checkerQuery } = checker ?? {};
    const conduct = checker
      ? { ...checkerQuery, ...(model ? { model } : {}), sessionId: id }
      : {
          // Without a system prompt the SDK sends an empty one and Claude runs
          // with a minimal prompt instead of Claude Code's. A conversation keeps
          // the prompt it started with until it is compacted.
          systemPrompt: { type: 'preset', preset: 'claude_code' },
          settingSources: ['user', 'project', 'local'],
          ...(params.resume ? { resume: id } : { sessionId: id }),
          ...(permissionMode ? { permissionMode } : {}),
          ...(model ? { model } : {}),
          ...(effort ? { effort } : {}),
          ...(Object.keys(flagSettings).length ? { settings: flagSettings } : {}),
          ...(params.agent ? { agent: params.agent } : {}),
          extraArgs,
          // Every session may be switched into bypassPermissions later, which
          // Claude allows only when it started with consent to it. Claude still
          // asks canUseTool for questions in bypassPermissions.
          allowDangerouslySkipPermissions: true,
          ...(params.mcp ? { allowedTools: [`mcp__${AGENTHAIL_MCP}`] } : {}),
          ...(args.agenthail ? { hooks: sessionContextHooks(s) } : s.preface ? { hooks: { UserPromptSubmit: [{ hooks: [prefaceHook(s)] }] } } : {}),
          canUseTool: (toolName, input, options) => s.ask(toolName, input, options),
        };
    s.query = query({
      prompt: s.input(),
      options: {
        cwd,
        // Claude reports its own idle, busy and requires_action states only
        // when asked; the SDK otherwise reads them and drops them. It offers
        // its task tools (TaskCreate, TaskList and the rest) to an SDK
        // session only when asked too, though a terminal session has them;
        // the host's own environment can still turn them off. Agenthail's
        // hooks in the person's settings stand aside for the host's own
        // when AGENTHAIL_CLAUDE_HOSTED names their own conversation; a Claude
        // the conversation's tools start inherits it under another id.
        env: inRoot(checker ? checkerEnv : { CLAUDE_CODE_ENABLE_TODO_TOOLS: '1', ...process.env, ...params.env, CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS: '1', AGENTHAIL_CLAUDE_HOSTED: id }, params.configDir),
        pathToClaudeCodeExecutable: args.claude,
        ...conduct,
        onElicitation: (elicitation, options) => s.elicit(elicitation, options),
        spawnClaudeCodeProcess: (options) => spawnDetached(s, options, exited),
      },
    });
    s.done = run(s, exit);
    init = await Promise.race([
      s.query.initializationResult(),
      exit.then((status) => Promise.reject(new StartError(`Claude exited while starting: ${s.stderr.trim() || 'no output'}`, status))),
      timeout(OPEN_TIMEOUT_MS, 'Claude did not start'),
    ]);
  } catch (error) {
    s.end();
    s.query?.close();
    if (!s.done) sessions.delete(id);
    let message = error.message;
    if (pendingWindow !== undefined) {
      const { pendingAutoCompactWindow, ...rest } = kept;
      settings.set(id, rest);
      writeSettings();
      message += `; the session keeps compact window ${keptWindow} instead of ${pendingWindow}`;
    }
    const failure = new HostError(error instanceof StartError && error.refused ? 'refused' : 'open_failed', message);
    opened.reject(failure);
    throw failure;
  }
  s.setCommands(init.commands);
  // The credential goes over the control channel: --mcp-config would put it in Claude's argv.
  let mcpError = '';
  let modelPrefixError = '';
  if (params.mcp) {
    const gone = exit.then((status) => Promise.reject(new StartError(`Claude exited while starting: ${s.stderr.trim() || 'no output'}`, status)));
    try {
      await Promise.race([s.attachAgenthail(params.mcp), gone]);
    } catch (error) {
      if (error instanceof StartError) {
        const failure = new HostError('open_failed', error.message);
        opened.reject(failure);
        throw failure;
      }
      mcpError = error.message;
    }
  }
  if (params.modelPrefix && !s.checker) {
    try {
      await s.query.setModel(await prefixedModel(s, params.modelPrefix, model));
      s.modelPrefix = params.modelPrefix;
    } catch (error) {
      modelPrefixError = error.message;
    }
  }
  if (params.permissionMode || params.model || s.checker || pendingWindow !== undefined) s.remember();
  s.setState('idle');
  opened.resolve();
  if (s.checker) await take(s, { uuid: randomUUID(), text: params.checker.prompt });
  return { ...s.describe(), ...(mcpError ? { mcpError } : {}), ...(modelPrefixError ? { modelPrefixError } : {}) };
}

function validEnv(env) {
  if (env === null || typeof env !== 'object' || Array.isArray(env)) throw new HostError('invalid', 'env must be an object of names to strings');
  for (const [name, value] of Object.entries(env)) {
    if (!/^[A-Za-z_][A-Za-z0-9_]*$/.test(name) || typeof value !== 'string' || value.includes('\0')) throw new HostError('invalid', `env ${name} must be a name with a string value`);
  }
}

function validModelPrefix(prefix) {
  if (typeof prefix !== 'string' || /[\s/]/.test(prefix)) throw new HostError('invalid', 'modelPrefix must be one name without a slash');
}

// A proxy serves a pinned account's models only under the account's prefix,
// and knows no aliases, so an alias or the default goes as Claude's wire id.
async function prefixedModel(s, prefix, model) {
  if (!prefix) return model;
  const wanted = model || 'default';
  const row = (await s.query.supportedModels()).find((r) => r.value === wanted);
  const wire = row?.resolvedModel || (wanted.startsWith('claude-') ? wanted : '');
  if (!wire) throw new HostError('invalid', `Claude names no model id for ${wanted}, so it cannot go through the account with prefix ${prefix}`);
  return `${prefix}/${wire}`;
}

// runnableCommands is one entry per name a person can type. Rows can share a
// name, and /name runs Claude's own command when one has it. Names Claude
// keeps for itself start with two underscores.
function runnableCommands(commands, terminal) {
  const byName = new Map();
  for (const command of commands) {
    const name = typeof command?.name === 'string' ? command.name : '';
    if (!name || name.startsWith('__') || terminal.has(name)) continue;
    if (byName.has(name) && !command.builtin) continue;
    byName.set(name, {
      name,
      description: typeof command.description === 'string' ? command.description : '',
      argumentHint: typeof command.argumentHint === 'string' ? command.argumentHint : '',
    });
  }
  return [...byName.values()];
}

// listings caches, per folder and config directory, the commands Claude
// offers a session started there. A listing older than LISTING_FRESH_MS is
// answered from the cache while a new one runs. Listings run one at a time,
// each killed after LISTING_TIMEOUT_MS, and the same folder is listed once
// however many ask.
const listings = new Map();
let listingQueue = Promise.resolve();

// inRoot is env for a Claude run against configDir, or env itself when no
// root is asked for. The default root is reached with CLAUDE_CONFIG_DIR unset,
// whatever the host's own: Claude Code on macOS keys its keychain credentials
// on whether the variable is set.
function inRoot(env, configDir) {
  if (!configDir) return env;
  const { CLAUDE_CONFIG_DIR: _, ...rest } = env;
  return rootIdentity(configDir) === rootIdentity(path.join(os.homedir(), '.claude')) ? rest : { ...rest, CLAUDE_CONFIG_DIR: configDir };
}

function rootIdentity(dir) {
  try {
    return fs.realpathSync(dir);
  } catch {
    return path.resolve(dir);
  }
}

async function listCommands({ cwd, configDir } = {}) {
  if (typeof cwd !== 'string' || !path.isAbsolute(cwd) || !fs.statSync(cwd, { throwIfNoEntry: false })?.isDirectory()) {
    throw new HostError('invalid', `cwd must be an existing absolute directory: ${cwd}`);
  }
  if (configDir !== undefined && configDir !== '' && (typeof configDir !== 'string' || !path.isAbsolute(configDir))) {
    throw new HostError('invalid', `configDir must be an absolute path: ${configDir}`);
  }
  const key = `${configDir || ''}\0${cwd}`;
  let entry = listings.get(key);
  if (!entry) {
    entry = { offered: null, listedAt: 0, running: null };
    listings.set(key, entry);
    while (listings.size > MAX_LISTINGS) listings.delete(listings.keys().next().value);
  }
  if (!entry.running && Date.now() - entry.listedAt > LISTING_FRESH_MS) {
    const listed = listingQueue.then(() => listFolder(cwd, configDir || ''));
    listingQueue = listed.catch(() => {});
    entry.running = listed.then(
      (commands) => {
        entry.offered = commands;
        entry.listedAt = Date.now();
      },
      (error) => log(`listing Claude's commands for ${cwd} failed: ${error.message}`),
    ).finally(() => {
      entry.running = null;
    });
  }
  if (!entry.offered) await entry.running;
  if (!entry.offered) throw new HostError('listing_failed', `Claude did not list its commands for ${cwd}`);
  readTerminalCommands();
  return { commands: runnableCommands(entry.offered, terminalCommands.names), listedAt: new Date(entry.listedAt).toISOString() };
}

// listFolder starts Claude in cwd without a prompt and reads the commands it
// reports while starting. Without a turn Claude writes no conversation and
// calls no model. Hooks and MCP servers stay off: neither changes which
// commands exist, and a hook could take the process for a session.
async function listFolder(cwd, configDir) {
  const abort = new AbortController();
  const listing = query({
    prompt: (async function* () {
      await new Promise((resolve) => abort.signal.addEventListener('abort', resolve));
    })(),
    options: {
      cwd,
      sessionId: LISTING_SESSION_PREFIX + randomUUID().slice(-12),
      abortController: abort,
      env: inRoot({ ...process.env, ENABLE_CLAUDEAI_MCP_SERVERS: 'false' }, configDir),
      pathToClaudeCodeExecutable: args.claude,
      settingSources: ['user', 'project', 'local'],
      extraArgs: { 'strict-mcp-config': null, settings: JSON.stringify({ disableAllHooks: true }) },
    },
  });
  try {
    const init = await Promise.race([listing.initializationResult(), timeout(LISTING_TIMEOUT_MS, 'Claude did not list its commands')]);
    return Array.isArray(init.commands) ? init.commands : [];
  } finally {
    abort.abort();
    listing.close();
  }
}

function permissionRequest(tool, input, options) {
  const request = {
    requestId: typeof options.requestId === 'string' && options.requestId ? options.requestId : randomUUID(),
    toolUseId: options.toolUseID ?? '',
    tool,
    kind: tool === 'AskUserQuestion' ? 'question' : 'approval',
    createdAt: new Date().toISOString(),
    alwaysAllow: Array.isArray(options.suggestions) && options.suggestions.length > 0 && !options.suppressAlwaysAllowRule,
  };
  for (const name of ['title', 'displayName', 'description', 'decisionReason', 'blockedPath']) {
    if (typeof options[name] === 'string' && options[name] !== '') request[name] = options[name].slice(0, MAX_REQUEST_TEXT);
  }
  if (typeof options.agentID === 'string' && options.agentID !== '') request.agentId = options.agentID;
  if (request.kind === 'question') {
    request.questions = (Array.isArray(input?.questions) ? input.questions : []).map((q) => ({
      question: String(q?.question ?? ''),
      header: String(q?.header ?? ''),
      multiSelect: q?.multiSelect === true,
      options: (Array.isArray(q?.options) ? q.options : []).map((o) => ({ label: String(o?.label ?? ''), description: String(o?.description ?? '') })),
    }));
  } else {
    const text = JSON.stringify(input ?? {});
    request.input = text.length <= MAX_REQUEST_INPUT ? (input ?? {}) : { truncated: text.slice(0, MAX_REQUEST_INPUT) };
  }
  return request;
}

// elicitationRequest is an MCP server's request for input as a request a
// person answers: a form of flat fields, or a link to open. MCP limits a
// form's fields to strings, numbers, booleans and lists of choices.
function elicitationRequest(elicitation, options) {
  const mode = elicitation?.mode === 'url' ? 'url' : 'form';
  const request = {
    requestId: typeof options.requestId === 'string' && options.requestId ? options.requestId : randomUUID(),
    toolUseId: '',
    tool: '',
    kind: 'input',
    createdAt: new Date().toISOString(),
    alwaysAllow: false,
    elicitation: {
      server: requestText(elicitation?.serverName),
      message: requestText(elicitation?.message),
      mode,
      ...(mode === 'url' ? { url: typeof elicitation?.url === 'string' ? elicitation.url.slice(0, MAX_REQUEST_INPUT) : '' } : { fields: elicitationFields(elicitation?.requestedSchema) }),
    },
  };
  for (const name of ['title', 'displayName', 'description']) {
    if (typeof elicitation?.[name] === 'string' && elicitation[name] !== '') request[name] = requestText(elicitation[name]);
  }
  return request;
}

function requestText(value) {
  return typeof value === 'string' ? value.slice(0, MAX_REQUEST_TEXT) : '';
}

// elicitationFields lists a form's fields in the order the server gave them.
// A string with enum or oneOf, or a list of those, offers its choices; a
// property of a type MCP does not define is taken as text.
function elicitationFields(schema) {
  const properties = schema?.properties && typeof schema.properties === 'object' && !Array.isArray(schema.properties) ? schema.properties : {};
  const required = new Set(Array.isArray(schema?.required) ? schema.required : []);
  return Object.entries(properties).map(([name, property]) => {
    const multiSelect = property?.type === 'array';
    const choices = elicitationChoices(multiSelect ? property?.items : property);
    const type = multiSelect || choices ? 'string' : ['number', 'integer', 'boolean'].includes(property?.type) ? property.type : 'string';
    const field = { name, title: requestText(property?.title), description: requestText(property?.description), type, required: required.has(name), multiSelect };
    if (choices) field.options = choices;
    if (property?.default !== undefined && fieldAccepts(field, property.default)) field.default = property.default;
    return field;
  });
}

function elicitationChoices(schema) {
  if (Array.isArray(schema?.enum)) {
    const labels = Array.isArray(schema.enumNames) ? schema.enumNames : [];
    return schema.enum.map((value, index) => ({ value: String(value), label: requestText(String(labels[index] ?? value)) }));
  }
  const listed = Array.isArray(schema?.oneOf) ? schema.oneOf : Array.isArray(schema?.anyOf) ? schema.anyOf : null;
  return listed ? listed.map((choice) => ({ value: String(choice?.const ?? ''), label: requestText(String(choice?.title ?? choice?.const ?? '')) })) : null;
}

function fieldAccepts(field, value) {
  const values = field.options?.map((option) => option.value);
  if (field.multiSelect) return Array.isArray(value) && value.every((v) => typeof v === 'string' && (!values || values.includes(v)));
  switch (field.type) {
    case 'boolean':
      return typeof value === 'boolean';
    case 'number':
      return typeof value === 'number' && Number.isFinite(value);
    case 'integer':
      return Number.isInteger(value);
    default:
      return typeof value === 'string' && (!values || values.includes(value));
  }
}

// decideInput turns a person's decision into the MCP server's result. A form
// is accepted with a value for each required field, and only its own fields;
// a link is accepted with no content, once the person chose to open it.
function decideInput({ elicitation }, decision) {
  if (decision?.behavior === 'deny') return { outcome: 'declined', result: { action: 'decline' } };
  if (decision?.behavior !== 'allow') throw new HostError('invalid', 'decision.behavior must be allow or deny');
  if (decision.always || decision.answers !== undefined) throw new HostError('invalid', "an MCP server's request takes content, not answers or a rule");
  if (elicitation.mode === 'url') {
    if (decision.content !== undefined) throw new HostError('invalid', 'a link takes no content');
    return { outcome: 'accepted', result: { action: 'accept' } };
  }
  const content = decision.content ?? {};
  if (!content || typeof content !== 'object' || Array.isArray(content)) throw new HostError('invalid', 'content must be an object of field values');
  for (const name of Object.keys(content)) {
    if (!elicitation.fields.some((field) => field.name === name)) throw new HostError('invalid', `not a field of this request: ${name}`);
  }
  for (const field of elicitation.fields) {
    const value = content[field.name];
    if (value === undefined) {
      if (field.required) throw new HostError('invalid', `no value for: ${field.name}`);
    } else if (!fieldAccepts(field, value)) {
      throw new HostError('invalid', `not a value ${field.name} takes: ${JSON.stringify(value)}`);
    }
  }
  return { outcome: 'accepted', result: { action: 'accept', content } };
}

// decide turns a person's decision into Claude's permission result. A question
// is answered only with an answer to each of its questions, keyed by the
// question's text; a free-text answer stands for Claude's own "Other".
function decide({ request, input, suggestions }, decision) {
  if (request.kind === 'input') return decideInput(request, decision);
  if (decision?.behavior === 'deny') {
    const message = typeof decision.message === 'string' && decision.message.trim() !== '' ? decision.message.trim() : DECLINED;
    return { outcome: 'denied', result: { behavior: 'deny', message } };
  }
  if (decision?.behavior !== 'allow') throw new HostError('invalid', 'decision.behavior must be allow or deny');
  if (request.kind === 'question') {
    const answers = decision.answers;
    if (!answers || typeof answers !== 'object' || Array.isArray(answers)) throw new HostError('invalid', 'a question is answered with answers');
    for (const key of Object.keys(answers)) {
      if (!request.questions.some((q) => q.question === key)) throw new HostError('invalid', `not a question of this request: ${key}`);
    }
    for (const q of request.questions) {
      if (typeof answers[q.question] !== 'string' || answers[q.question].trim() === '') throw new HostError('invalid', `no answer to: ${q.question}`);
    }
    return { outcome: 'answered', result: { behavior: 'allow', updatedInput: { ...input, answers } } };
  }
  if (decision.answers !== undefined) throw new HostError('invalid', 'only a question takes answers');
  if (decision.content !== undefined) throw new HostError('invalid', "only an MCP server's request takes content");
  if (decision.always) {
    if (!request.alwaysAllow) throw new HostError('invalid', 'this request offers no rule to always allow');
    return { outcome: 'allowed_always', result: { behavior: 'allow', updatedInput: input, updatedPermissions: suggestions } };
  }
  return { outcome: 'allowed', result: { behavior: 'allow', updatedInput: input } };
}

// With ifIdle, send passes the message on only while Claude is idle and
// refuses it as busy otherwise, in the same step, so a message its sender
// wants queued behind a running turn never joins that turn.
async function send(params) {
  const s = session(params.sessionId);
  if (s.checker) throw new HostError('invalid', `session ${s.id} is a narrowing checker; it takes no messages`);
  await s.opening;
  return take(s, params);
}

async function take(s, params) {
  if (typeof params.uuid !== 'string' || !UUID.test(params.uuid)) throw new HostError('invalid', 'uuid must be a uuid');
  const images = params.images ?? [];
  if (!Array.isArray(images)) throw new HostError('invalid', 'images must be a list');
  if (typeof params.text !== 'string' || (params.text.trim() === '' && images.length === 0)) throw new HostError('invalid', 'text is required');
  if (s.accepted.has(params.uuid)) return { accepted: true, duplicate: true };
  if (params.ifIdle && s.state !== 'idle') throw new HostError('busy', `Claude session ${s.id} is working`);
  const message = {
    type: 'user',
    uuid: params.uuid,
    session_id: s.id,
    parent_tool_use_id: null,
    message: { role: 'user', content: images.length === 0 ? params.text : userContent(params.text, images) },
  };
  if (params.priority) {
    if (!['now', 'next', 'later'].includes(params.priority)) throw new HostError('invalid', `unknown priority: ${params.priority}`);
    message.priority = params.priority;
  }
  if (params.origin) message.origin = origin(params.origin);
  s.accepted.add(params.uuid);
  s.owe(params.uuid);
  if (message.origin?.kind === 'human') s.human = [...s.human, { uuid: params.uuid, text: params.text.trim() }].slice(-HUMAN_KEPT);
  const taken = s.push(message);
  s.passed.set(params.uuid, s.results);
  s.turnRunning = true;
  s.setState('busy');
  try {
    await Promise.race([taken, timeout(TAKE_TIMEOUT_MS, 'Claude did not take the message')]);
  } catch (error) {
    throw new HostError('unknown', `${error.message}; it is delivered if Claude takes it later`);
  }
  return { accepted: true, duplicate: false };
}

// Images come first, as Claude Code records a pasted image before the text.
function userContent(text, images) {
  const blocks = images.map((image) => {
    if (!IMAGE_TYPES.has(image?.mediaType)) throw new HostError('invalid', `unsupported image type: ${image?.mediaType}`);
    if (typeof image.path !== 'string' || !path.isAbsolute(image.path)) throw new HostError('invalid', 'image path must be absolute');
    let data;
    try {
      data = fs.readFileSync(image.path);
    } catch (error) {
      throw new HostError('invalid', `read attached image: ${error.message}`);
    }
    if (data.length > MAX_IMAGE_BYTES) throw new HostError('invalid', 'attached image is larger than 5 MB');
    return { type: 'image', source: { type: 'base64', media_type: image.mediaType, data: data.toString('base64') } };
  });
  if (text !== '') blocks.push({ type: 'text', text });
  return blocks;
}

function origin(value) {
  switch (value?.kind) {
    case 'human':
      return { kind: 'human' };
    case 'peer':
      if (typeof value.from !== 'string' || value.from === '') throw new HostError('invalid', 'peer origin needs from');
      return { kind: 'peer', from: value.from, ...(value.name ? { name: String(value.name) } : {}) };
    case 'channel':
      if (typeof value.server !== 'string' || value.server === '') throw new HostError('invalid', 'channel origin needs server');
      return { kind: 'channel', server: value.server };
    default:
      throw new HostError('invalid', `unknown origin kind: ${value?.kind}`);
  }
}

// sessionContextHooks tells the session who it is inside Agenthail, as the
// session-context hook does for a terminal Claude. The command is keyed by the
// Claude process, so a copy of it from the person's settings prints nothing
// more. Every failure adds nothing.
function validMcp(mcp) {
  if (!/^https?:\/\//.test(mcp?.url ?? '') || typeof mcp?.token !== 'string' || !mcp.token) {
    throw new HostError('invalid', 'mcp names the agenthail server url and the session token');
  }
}

function agenthailServer(mcp) {
  return {
    [AGENTHAIL_MCP]: { type: 'http', url: mcp.url, headers: { Authorization: `Bearer ${mcp.token}` }, timeout: AGENTHAIL_MCP_TIMEOUT_MS },
  };
}

function sessionContextHooks(s) {
  const run = (input, _toolUseID, { signal }) =>
    new Promise((resolve) => {
      const child = execFile(args.agenthail, ['hook', 'session-context', ...(s.pid ? ['--claude-pid', String(s.pid)] : [])], { signal, timeout: 8_000, maxBuffer: 1 << 20 }, (error, stdout) => {
        let context;
        try {
          context = JSON.parse(stdout)?.hookSpecificOutput?.additionalContext;
        } catch {}
        if (error || typeof context !== 'string') return resolve({});
        resolve({ hookSpecificOutput: { hookEventName: input.hook_event_name, additionalContext: context } });
      });
      child.stdin.on('error', () => {});
      child.stdin.end(JSON.stringify(withAgenthailTools(s, withMessageUUID(s, input))));
    });
  const prompt = async (input, toolUseID, options) => withPreface(s, input, await run(input, toolUseID, options));
  return {
    SessionStart: [{ hooks: [run] }],
    UserPromptSubmit: [{ hooks: [prompt] }],
    SubagentStart: [{ hooks: [subagent] }],
    PreToolUse: [{ matcher: `mcp__${AGENTHAIL_MCP}__.*`, hooks: [subagent] }],
  };
}

// A preface is what the daemon tells a conversation it reopens, such as the
// folder it now runs in. Claude reads it with the first prompt, whichever route
// it came by: Claude runs UserPromptSubmit for a peer message too, but runs
// SessionStart before the SDK registers its callbacks, so they see it only
// after a compaction.
function prefaceHook(s) {
  return async (input) => withPreface(s, input, {});
}

function withPreface(s, input, output) {
  const preface = s.preface;
  s.preface = '';
  if (!preface) return output;
  const context = [output.hookSpecificOutput?.additionalContext, preface].filter(Boolean).join('\n\n');
  return { hookSpecificOutput: { hookEventName: input.hook_event_name, additionalContext: context } };
}

// subagent tells a Claude subagent it works inside this session and refuses
// it the Agenthail tools that would act in the session's name, as the
// subagent hook does for a terminal Claude. Every failure adds nothing.
function subagent(input, _toolUseID, { signal }) {
  if (!input.agent_id) return Promise.resolve({});
  return new Promise((resolve) => {
    const child = execFile(args.agenthail, ['hook', 'subagent', '--host'], { signal, timeout: 8_000, maxBuffer: 1 << 20 }, (error, stdout) => {
      let output;
      try {
        output = JSON.parse(stdout)?.hookSpecificOutput;
      } catch {}
      if (error || output?.hookEventName !== input.hook_event_name) return resolve({});
      resolve({ hookSpecificOutput: output });
    });
    child.stdin.on('error', () => {});
    child.stdin.end(JSON.stringify(input));
  });
}

// The hooks teach a conversation by the tools it has, which only the host knows.
function withAgenthailTools(s, input) {
  return { ...input, agenthail_tools: s.agenthail };
}

// Claude names a prompt by its own id, so the host says which message it took.
function withMessageUUID(s, input) {
  if (input.hook_event_name !== 'UserPromptSubmit' || typeof input.prompt !== 'string') return input;
  const prompt = input.prompt.trim();
  const index = s.human.findIndex((entry) => entry.text === prompt);
  if (index < 0) return input;
  const [taken] = s.human.splice(index, 1);
  return { ...input, agenthail_message_uuid: taken.uuid };
}

function spawnDetached(s, options, exited) {
  const child = spawn(options.command, options.args, {
    cwd: options.cwd,
    env: options.env,
    stdio: ['pipe', 'pipe', 'pipe'],
    detached: true,
  });
  child.stderr.on('data', (chunk) => {
    s.stderr = (s.stderr + chunk).slice(-4096);
  });
  child.stderr.on('error', () => {});
  // The SDK signals every Claude process it spawned when the host exits. These
  // outlive the host, so a running turn finishes after it.
  const kill = child.kill.bind(child);
  child.kill = (signal) => !exiting && kill(signal);
  child.on('exit', (code, signal) => exited({ code, signal }));
  child.on('error', (error) => exited({ code: null, signal: null, error: error.message }));
  options.signal?.addEventListener('abort', () => {
    if (child.exitCode === null && child.signalCode === null) child.kill('SIGTERM');
  });
  if (!child.pid) return child;
  s.pid = child.pid;
  s.child = child;
  s.started = processStart(s.pid);
  if (!s.started) {
    child.kill('SIGKILL');
    throw new Error(`cannot read the start time of Claude process ${s.pid}, so a later host could not tell it from a reused pid`);
  }
  writeState();
  emit(s.id, 'opened', { pid: s.pid, cwd: s.cwd });
  return child;
}

async function run(s, exit) {
  let error = '';
  try {
    for await (const message of s.query) {
      for (const uuid of message.user_message_uuids ?? []) {
        s.owed.delete(uuid);
        s.passed.delete(uuid);
      }
      if (message.type === 'result') s.results++;
      if (message.type !== 'system') s.quiet = message.type === 'result';
      if (message.type === 'result') s.measureAfter(message);
      if (message.type === 'system' && (message.subtype === 'init' || message.subtype === 'status') && PERMISSION_MODES.has(message.permissionMode) && message.permissionMode !== s.permissionMode) {
        s.permissionMode = message.permissionMode;
        emit(s.id, 'permission_mode', { permissionMode: s.permissionMode });
      }
      if (message.type === 'system' && message.subtype === 'init') learnTerminalCommands(message);
      if (message.type === 'system' && message.subtype === 'init' && Array.isArray(message.terminal_slash_commands)) {
        s.terminalCommands = new Set(message.terminal_slash_commands);
        s.setCommands();
      } else if (message.type === 'system' && message.subtype === 'commands_changed') {
        s.setCommands(message.commands);
      }
      if (message.type === 'system' && message.subtype === 'session_state_changed') {
        s.stateEvents = true;
        const leftIdle = !s.running;
        s.running = message.state !== 'idle';
        if (!s.running) {
          for (const [uuid, at] of s.passed) if (at < s.results) s.passed.delete(uuid);
          if (s.passed.size === 0) s.interruptOwed = false;
        }
        if (message.state === 'running' && leftIdle) s.turnStarted();
        s.foreground(s.running ? leftIdle || s.turnRunning : s.passed.size > 0);
        if (!s.running) s.retireIfDone();
      } else if (message.type === 'system' && message.subtype === 'background_tasks_changed') {
        const tasks = Array.isArray(message.tasks) ? message.tasks : [];
        const live = new Set(tasks.map((task) => task.task_id));
        for (const task of tasks) if (task.ambient) s.ambient.add(task.task_id);
        for (const task of s.tasks) if (!task.ambient && !live.has(task.task_id) && s.state === 'idle') s.owe(`task:${task.task_id}`);
        s.tasks = tasks;
        for (const id of [...s.taskSince.keys()]) if (!live.has(id)) s.taskSince.delete(id);
        for (const id of live) if (!s.taskSince.has(id)) s.taskSince.set(id, new Date().toISOString());
        s.emitTasks();
        s.retireIfDone();
      } else if (message.type === 'system' && message.subtype === 'task_notification') {
        // An ambient task is not activity, so its end owes no turn. Its
        // notification carries no flag; the live set said so while it ran.
        if (!s.ambient.delete(message.task_id) && s.state === 'idle') {
          const owedTask = s.taskTurnOwed();
          s.owe(`task:${message.task_id}`);
          if (!owedTask) s.emitTasks();
        }
      } else if (s.stateEvents && message.type === 'result') {
        s.foreground(s.passed.size > 0);
      } else if (s.stateEvents && s.running && !s.turnRunning && (message.type === 'assistant' || message.type === 'stream_event') && !message.parent_tool_use_id) {
        s.turnStarted();
        s.foreground(true);
      } else if (message.type === 'result' && !s.stateEvents && s.inbox.length === 0) {
        // A result while the host thought Claude idle is a turn Claude
        // started itself, which the daemon has not decided on yet.
        if (s.state === 'idle') {
          s.unrelease();
          s.activeAt = Date.now();
          s.armGrace();
        }
        s.guessesIdle = true;
        s.interruptOwed = false;
        s.passed.clear();
        s.turnStarted();
        if (!stateEventsMissing) {
          stateEventsMissing = true;
          log(`Claude ${s.pid} sent a turn result without session state events; idle is read from turn results, which miss turns Claude starts itself`);
        }
        s.setState('idle');
        s.retireIfDone({ turnEnded: true });
      }
      emit(s.id, 'sdk', { message });
    }
  } catch (e) {
    error = e?.message ?? String(e);
  }
  s.ended = true;
  for (const pending of [...s.pending.values()]) pending.settle('ended', pending.refused);
  const status = await Promise.race([exit, timeout(10_000, 'exit').catch(() => ({ code: null, signal: null }))]);
  sessions.delete(s.id);
  writeState();
  emit(s.id, 'exited', { code: status.code, signal: status.signal, error: error || status.error || '', stderr: s.stderr.slice(-1024) });
  exitWhenDrained();
}

function session(id) {
  const s = sessions.get(id);
  if (!s || s.ended) {
    refuseOrphaned(id);
    throw new HostError('not_open', `Claude session ${id} is not open in the host`);
  }
  return s;
}

function unsandboxed(id) {
  const s = session(id);
  if (s.checker) throw new HostError('invalid', `session ${id} is a narrowing checker; its model and permissions do not change`);
  return s;
}

function emit(sessionId, kind, data) {
  const event = { seq: ++seq, at: Date.now(), sessionId, kind, ...data };
  events.push(event);
  if (events.length > MAX_EVENTS) events.shift();
  const line = JSON.stringify({ event }) + '\n';
  for (const socket of subscribers) {
    if (socket.writableLength > MAX_SUBSCRIBER_BUFFER) {
      socket.destroy();
      subscribers.delete(socket);
    } else {
      socket.write(line);
    }
  }
}

function subscribe(socket, id, after) {
  if (draining && !socket.ownSocket) {
    const message = `pid ${process.pid} has retired; subscribe through ${args.socket} again to follow the host that replaced it`;
    socket.end(JSON.stringify({ id, error: { code: 'retired', message } }) + '\n');
    return;
  }
  const oldest = events.length ? events[0].seq : seq + 1;
  const gap = Number.isInteger(after) && after < oldest - 1;
  socket.write(JSON.stringify({ id, result: { seq, gap } }) + '\n');
  for (const event of events) if (event.seq > (after ?? seq)) socket.write(JSON.stringify({ event }) + '\n');
  subscribers.add(socket);
  clearTimeout(ownerTimer);
  ownerTimer = null;
  ownerless = false;
  ownerExpiries = 0;
}

function armOwner() {
  if (subscribers.size > 0 || ownerTimer) return;
  ownerTimer = setTimeout(unowned, OWNER_GRACE_MS);
}

// A retire that cannot listen on its own socket still counts, so the next
// expiry closes the sessions and exits either way.
async function unowned() {
  ownerTimer = null;
  if (subscribers.size > 0) return;
  ownerless = true;
  if (!draining && ownerExpiries++ === 0) {
    log(`no daemon has followed this host for ${OWNER_GRACE_MS} ms; retiring`);
    await methods.drain().catch((error) => log(`retire with no daemon: ${error.message}`));
    armOwner();
    return;
  }
  log(`no daemon has followed this host for another ${OWNER_GRACE_MS} ms; closing its ${sessions.size} sessions`);
  const closes = [...sessions.values()].map((s) => methods.close({ sessionId: s.id }).catch((error) => log(`close ${s.id}: ${error.message}`)));
  await Promise.all(closes);
  if (subscribers.size === 0) shutdown(0);
}

// A client may hang up before its reply is written. The write then fails
// with EPIPE, which the socket reports and readline repeats on its interface;
// both are that client's loss, not the host's, so neither may end the host.
function serve(socket) {
  socket.on('error', () => {});
  socket.on('close', () => {
    subscribers.delete(socket);
    armOwner();
  });
  const lines = readline.createInterface({ input: socket, crlfDelay: Infinity });
  lines.on('error', () => {});
  lines.on('line', async (line) => {
    if (line.length > MAX_LINE) return socket.destroy();
    let request;
    try {
      request = JSON.parse(line);
    } catch {
      return socket.destroy();
    }
    const { id, method, params = {} } = request;
    if (method === 'subscribe') return subscribe(socket, id, params.after);
    const handler = Object.hasOwn(methods, method) ? methods[method] : null;
    replying++;
    let reply;
    try {
      if (!handler) throw new HostError('invalid', `unknown method: ${method}`);
      reply = { id, result: await handler(params) };
    } catch (error) {
      reply = { id, error: { code: error.code ?? 'internal', message: error.message } };
    }
    socket.write(JSON.stringify(reply) + '\n', () => {
      replying--;
      exitWhenDrained();
    });
  });
}

// The daemon takes the host lock and passes it as fd 3, so only one host runs
// per home and the lock lives exactly as long as this process. Node opens
// descriptors of its own, so the check is that fd 3 is that lock file.
function holdLock(lockPath) {
  let held;
  let expected;
  try {
    held = fs.fstatSync(LOCK_FD);
    expected = fs.statSync(lockPath);
  } catch {}
  if (!held || !expected || held.ino !== expected.ino || held.dev !== expected.dev) {
    fail('the Claude host runs only under the Agenthail daemon, which passes its lock');
  }
}

function loadOrphans(statePath) {
  let state;
  try {
    state = JSON.parse(fs.readFileSync(statePath, 'utf8'));
  } catch {
    return new Map();
  }
  const out = new Map();
  for (const [sessionId, entry] of Object.entries(state.sessions ?? {})) {
    if (alive(entry.pid) && entry.started) out.set(sessionId, { sessionId, pid: entry.pid, started: entry.started, cwd: entry.cwd, openedAt: entry.openedAt });
  }
  return out;
}

// settings keeps the permission mode and model each conversation last ran
// with here, so a resume reopens in them. It is bounded to the most recent.
function loadSettings(settingsPath) {
  try {
    const state = JSON.parse(fs.readFileSync(settingsPath, 'utf8'));
    return new Map(Object.entries(state.sessions ?? {}));
  } catch {
    return new Map();
  }
}

// Claude names its terminal-only commands only on a turn's init message, which
// a folder listing never gets, so the host keeps the names its sessions report
// and a listing leaves them out. A session on another Claude version replaces
// them; sessions of one version add theirs, since project and plugin commands
// differ by folder. A retiring host still runs sessions while its replacement
// starts new ones, so each write merges what the file holds, and a listing
// reads the file again when it has changed.
function readTerminalCommands() {
  let stat;
  try {
    stat = fs.statSync(terminalCommandsFile);
  } catch {
    return;
  }
  const stamp = `${stat.mtimeMs}:${stat.size}:${stat.ino}`;
  if (stamp === terminalCommands.stamp) return;
  try {
    const state = JSON.parse(fs.readFileSync(terminalCommandsFile, 'utf8'));
    terminalCommands.version = typeof state.version === 'string' ? state.version : '';
    terminalCommands.names = new Set((Array.isArray(state.names) ? state.names : []).filter((n) => typeof n === 'string'));
  } catch {
    terminalCommands.version = '';
    terminalCommands.names = new Set();
  }
  terminalCommands.stamp = stamp;
}

function learnTerminalCommands(init) {
  readTerminalCommands();
  const version = typeof init.claude_code_version === 'string' ? init.claude_code_version : '';
  const reported = (Array.isArray(init.terminal_slash_commands) ? init.terminal_slash_commands : []).filter((n) => typeof n === 'string');
  const same = version === terminalCommands.version;
  const names = new Set(same ? [...terminalCommands.names, ...reported] : reported);
  if (same && names.size === terminalCommands.names.size) return;
  terminalCommands.version = version;
  terminalCommands.names = names;
  const temp = `${terminalCommandsFile}.${process.pid}.tmp`;
  try {
    fs.writeFileSync(temp, JSON.stringify({ version, names: [...names] }) + '\n', { mode: 0o600 });
    fs.renameSync(temp, terminalCommandsFile);
  } catch (error) {
    log(`recording Claude's terminal-only commands failed: ${error.message}`);
  }
}

function writeSettings() {
  const entries = [...settings.entries()].sort((a, b) => String(b[1].updatedAt).localeCompare(String(a[1].updatedAt)));
  for (const [id] of entries.splice(MAX_SETTINGS)) settings.delete(id);
  const target = path.join(args.state, 'settings.json');
  const temp = `${target}.${process.pid}.tmp`;
  fs.writeFileSync(temp, JSON.stringify({ sessions: Object.fromEntries(entries) }) + '\n', { mode: 0o600 });
  fs.renameSync(temp, target);
}

function refuseOrphaned(id) {
  const orphan = liveOrphans().find((o) => o.sessionId === id);
  if (orphan) throw new HostError('held', `Claude process ${orphan.pid} from an earlier host still runs this session`);
}

async function refuseRunningOrphan(id) {
  const orphan = orphans.get(id);
  if (orphan && !(await runsNow(orphan))) orphans.delete(id);
  refuseOrphaned(id);
}

// liveOrphans answers every listing, so it spawns nothing: a busy machine can
// take a tenth of a second per ps, and a ps per orphan per listing stalls the
// host's event loop until it stops accepting. A dead pid drops here at once;
// a reused pid drops at the next start-time recheck.
function liveOrphans() {
  for (const [id, orphan] of orphans) if (!alive(orphan.pid)) orphans.delete(id);
  return [...orphans.values()];
}

let recheckingOrphans = null;
function recheckOrphans() {
  recheckingOrphans ??= Promise.all(
    [...orphans].map(async ([id, orphan]) => {
      if (!(await runsNow(orphan)) && orphans.get(id) === orphan) orphans.delete(id);
    }),
  ).finally(() => {
    recheckingOrphans = null;
  });
  return recheckingOrphans;
}

// A retiring host stops recording: state.json belongs to the host that
// replaced it, which holds this host's sessions as running processes.
function writeState() {
  if (draining) return;
  const entries = {};
  for (const o of liveOrphans()) entries[o.sessionId] = { pid: o.pid, started: o.started, cwd: o.cwd, openedAt: o.openedAt };
  for (const s of sessions.values()) if (s.pid) entries[s.id] = { pid: s.pid, started: s.started, cwd: s.cwd, openedAt: s.openedAt };
  const target = path.join(args.state, 'state.json');
  const temp = `${target}.${process.pid}.tmp`;
  fs.writeFileSync(temp, JSON.stringify({ pid: process.pid, sessions: entries }) + '\n', { mode: 0o600 });
  fs.renameSync(temp, target);
}

// A recorded Claude process still runs only if its pid has the start time it
// had when the host spawned it; a reused pid belongs to another process.
async function runsNow(entry) {
  return alive(entry.pid) && entry.started !== '' && entry.started === (await processStartLater(entry.pid));
}

const PS_ENV = { ...process.env, LC_ALL: 'C', TZ: 'UTC0' };

function processStart(pid) {
  const ps = spawnSync('ps', ['-o', 'lstart=', '-p', String(pid)], { encoding: 'utf8', env: PS_ENV });
  return ps.status === 0 ? ps.stdout.trim() : '';
}

function processStartLater(pid) {
  return new Promise((resolve) => {
    execFile('ps', ['-o', 'lstart=', '-p', String(pid)], { encoding: 'utf8', env: PS_ENV, timeout: 30_000 }, (error, stdout) => resolve(error ? '' : stdout.trim()));
  });
}

// killSession kills a session's Claude process and the processes it started
// in its group, such as background shells, if Claude still runs. Until Node
// reaps the child and records its exit, its pid and process group cannot be
// reused. Claude is spawned detached, so it leads its own process group.
function killSession(s) {
  if (!s.child || s.child.exitCode !== null || s.child.signalCode !== null) return;
  try {
    process.kill(-s.pid, 'SIGKILL');
  } catch {
    try {
      process.kill(s.pid, 'SIGKILL');
    } catch {}
  }
}

function alive(pid) {
  if (!Number.isInteger(pid) || pid <= 0) return false;
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    return error.code === 'EPERM';
  }
}

// When autocompact is off, Claude reports the model's window as maxTokens,
// which is not a compaction point.
function autoCompactOf(usage) {
  if (typeof usage?.isAutoCompactEnabled !== 'boolean') return null;
  if (!usage.isAutoCompactEnabled) return { enabled: false };
  const report = { enabled: true };
  if (Number.isInteger(usage.maxTokens) && usage.maxTokens > 0) report.window = usage.maxTokens;
  if (Number.isInteger(usage.autoCompactThreshold) && usage.autoCompactThreshold > 0) report.threshold = usage.autoCompactThreshold;
  if (typeof usage.autocompactSource === 'string' && usage.autocompactSource) report.decidedBy = usage.autocompactSource;
  return report;
}

function timeout(ms, what) {
  return new Promise((_, reject) => setTimeout(() => reject(new Error(`${what} within ${ms / 1000}s`)), ms).unref());
}

// by settles with the promise's value, or with false once the deadline passes
// or the promise fails.
function by(deadline, promise) {
  let timer;
  return Promise.race([
    Promise.resolve(promise).catch(() => false),
    new Promise((resolve) => (timer = setTimeout(() => resolve(false), Math.max(0, deadline - Date.now())))),
  ]).finally(() => clearTimeout(timer));
}

function exitWhenDrained() {
  if (draining && sessions.size === 0 && replying === 0) shutdown(0);
}

// shutdown writes out what subscribers have yet to read, such as the notice
// for a session a retiring host closed, before the process exits, and waits
// at most SUBSCRIBER_FLUSH_MS for a subscriber that does not read.
function shutdown(code) {
  if (shuttingDown) return;
  shuttingDown = true;
  server.close();
  try {
    fs.unlinkSync(listening);
  } catch {}
  const flushed = [...subscribers].map((socket) => new Promise((resolve) => {
    socket.once('finish', resolve);
    socket.once('close', resolve);
    socket.end();
  }));
  by(Date.now() + SUBSCRIBER_FLUSH_MS, Promise.all(flushed)).then(() => process.exit(code));
}

function retiredNotice(tasks) {
  const lines = tasks.map((task) => `- ${task.description || task.type || 'background task'} (${task.id})`);
  return `[agenthail] Agenthail moved this session to its updated Claude host, which stopped these background tasks:\n${lines.join('\n')}\nStart again any you still need.`;
}

// retire hands the daemon's socket and the host lock to the next host while
// this one keeps serving its own sessions on a socket of its own, named by its
// pid beside the daemon's, until the last one closes. It refuses new sessions.
async function retire() {
  const socket = `${args.socket.replace(/\.sock$/, '')}.${process.pid}.sock`;
  const next = net.createServer((client) => {
    client.ownSocket = true;
    serve(client);
  });
  next.on('error', (error) => log(`${error.message}`));
  try {
    fs.unlinkSync(socket);
  } catch {}
  await new Promise((resolve, reject) => {
    next.once('error', reject);
    next.listen(socket, resolve);
  });
  fs.chmodSync(socket, 0o600);
  draining = true;
  retiredAt = Date.now();
  for (const s of sessions.values()) s.armGrace();
  server.close();
  try {
    fs.unlinkSync(args.socket);
  } catch {}
  server = next;
  listening = socket;
  // A subscriber came in through the daemon's socket and follows whichever
  // host serves it. It gets no more events from this host and is closed once
  // any reply it waits on is written, so it reconnects to the new host, and
  // follows this one on its own socket if it still wants to.
  const following = [...subscribers];
  subscribers.clear();
  armOwner();
  setImmediate(() => {
    for (const subscriber of following) subscriber.end();
  });
  fs.closeSync(LOCK_FD);
  log(`pid ${process.pid} retiring with ${sessions.size} sessions on ${socket}`);
}

function fail(message) {
  log(`${message}`);
  process.exit(2);
}

await recheckOrphans();
try {
  fs.unlinkSync(args.socket);
} catch {}
let server = net.createServer(serve);
// A host that cannot listen exits with the reason. Once listening, a failed
// accept costs that one client, not the sessions this host runs.
server.on('error', (error) => {
  if (!server.listening) fail(`cannot listen on ${args.socket}: ${error.message}`);
  log(`${error.message}`);
});
server.listen(args.socket, () => {
  fs.chmodSync(args.socket, 0o600);
  setInterval(() => recheckOrphans().catch(() => {}), ORPHAN_RECHECK_MS).unref();
  writeState();
  armOwner();
  log(`pid ${process.pid} protocol ${PROTOCOL} version ${args.version} listening on ${args.socket}`);
});
process.on('exit', () => {
  exiting = true;
});
process.on('SIGTERM', () => shutdown(0));
// The daemon sends SIGHUP to a host that stopped answering on its socket.
process.on('SIGHUP', () => {
  if (!draining) methods.drain().catch((error) => log(`retire on SIGHUP: ${error.message}`));
});
process.on('SIGINT', () => shutdown(0));
// stderr is host.log. A log that cannot be written loses lines, not sessions.
process.stderr.on('error', () => {});

function log(message) {
  process.stderr.write(`${new Date().toISOString()} claude-host: ${message}\n`);
}
