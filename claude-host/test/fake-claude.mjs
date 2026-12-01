#!/usr/bin/env node
// A stand-in for the Claude CLI in stream-json mode. It answers the SDK's
// control requests and runs each user message as a turn. FAKE_CLAUDE_DIR
// holds its transcript, one JSON line per turn, which also deduplicates
// message uuids across processes the way the real transcript does.
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import path from 'node:path';
import readline from 'node:readline';
// The Agent SDK drops NODE_OPTIONS when it starts Claude, so the owner
// watchdog the host preloads has to be loaded here.
import './owner-watchdog.cjs';

const argv = process.argv.slice(2);
const flag = (name) => {
  const inline = argv.find((a) => a.startsWith(`--${name}=`));
  if (inline) return inline.slice(name.length + 3);
  const at = argv.indexOf(`--${name}`);
  return at >= 0 ? argv[at + 1] : '';
};
const configDir = process.env.CLAUDE_CONFIG_DIR || path.join(process.env.HOME, '.claude');
// Like Claude, `agents --json` lists the live interactive sessions from their
// records under the config root; --all would add finished background
// sessions, which the fake never runs.
if (argv[0] === 'agents') {
  if (!argv.includes('--json')) {
    process.stderr.write('fake-claude: agents runs only with --json\n');
    process.exit(2);
  }
  const sessions = path.join(configDir, 'sessions');
  const live = (pid) => {
    try {
      process.kill(pid, 0);
      return true;
    } catch (error) {
      return error.code === 'EPERM';
    }
  };
  const listed = [];
  for (const file of fs.existsSync(sessions) ? fs.readdirSync(sessions) : []) {
    if (!file.endsWith('.json')) continue;
    let record;
    try {
      record = JSON.parse(fs.readFileSync(path.join(sessions, file), 'utf8'));
    } catch {
      continue;
    }
    if (record.kind !== 'interactive' || !live(record.pid)) continue;
    const { pid, cwd, kind, startedAt, sessionId, name, status } = record;
    listed.push({ pid, cwd, kind, startedAt, sessionId, name, status });
  }
  process.stdout.write(JSON.stringify(listed, null, 2) + '\n');
  process.exit(0);
}
const sessionId = flag('session-id') || flag('resume');
let model = flag('model') || 'claude-opus-5-5';
let permissionMode = flag('permission-mode') || 'default';
// Claude reports each model's window in a turn result's modelUsage; a side
// query's model appears beside the main one.
const windows = { 'claude-opus-4-8': 200000 };
const modelUsage = () => ({ 'claude-haiku-5-5': { contextWindow: 64000 }, [model]: { contextWindow: windows[model] ?? 1000000 } });
const dir = process.env.FAKE_CLAUDE_DIR;
const transcript = path.join(dir, `${sessionId}.jsonl`);
// Like Claude, the fake reads its autocompact settings once, when it starts.
const settings = (() => {
  try {
    return JSON.parse(fs.readFileSync(path.join(configDir, 'settings.json'), 'utf8'));
  } catch {
    return {};
  }
})();
try {
  Object.assign(settings, JSON.parse(flag('settings') || '{}'));
} catch {}
const contextReport = () => {
  const modelWindow = windows[model] ?? 1000000;
  if (settings.autoCompactEnabled === false) return { model, maxTokens: modelWindow, rawMaxTokens: modelWindow, isAutoCompactEnabled: false, autocompactSource: 'auto' };
  const window = Number.isInteger(settings.autoCompactWindow) ? Math.min(settings.autoCompactWindow, modelWindow) : modelWindow;
  return { model, maxTokens: window, rawMaxTokens: window, autoCompactThreshold: window - 33000, isAutoCompactEnabled: true, autocompactSource: Number.isInteger(settings.autoCompactWindow) ? 'settings' : 'auto' };
};
fs.appendFileSync(path.join(dir, 'spawns.jsonl'), JSON.stringify({ pid: process.pid, sessionId, argv, cwd: process.cwd(), env: Object.keys(process.env), envValues: Object.values(process.env), configDir: process.env.CLAUDE_CONFIG_DIR ?? null, todoTools: process.env.CLAUDE_CODE_ENABLE_TODO_TOOLS ?? null, claudeaiMcp: process.env.ENABLE_CLAUDEAI_MCP_SERVERS ?? null }) + '\n');
// A refuse-<session id> file makes the CLI exit before it starts, printing the
// file's text the way Claude reports a session it cannot open.
const refusal = path.join(dir, `refuse-${sessionId}`);
if (fs.existsSync(refusal)) {
  process.stderr.write(fs.readFileSync(refusal, 'utf8'));
  process.exit(1);
}
// A started CLI writes diagnostics to stderr, which the host keeps as the
// session's log.
process.stderr.write(`fake-claude: session ${sessionId} started\n`);
const seen = new Set(
  fs.existsSync(transcript) ? fs.readFileSync(transcript, 'utf8').split('\n').filter(Boolean).map((l) => JSON.parse(l).uuid) : [],
);

// The commands Claude reports while it starts: two rows can share a name, and
// Claude's own row is the one /name runs. A SKILLS turn reports a new list, as
// Claude does when it finds a skill mid-session. FAKE_CLAUDE_TERMINAL_COMMANDS
// names commands the first turn's init message marks terminal-only, and
// FAKE_CLAUDE_VERSION the version it reports. With FAKE_CLAUDE_INIT_GATE the
// init message waits until that file exists.
const commands = [
  { name: 'review', description: 'A project command that shares a name', argumentHint: '' },
  { name: 'review', description: 'Review a pull request', argumentHint: '[pr]', builtin: true },
  { name: 'compact', description: 'Compact the conversation', argumentHint: '<instructions>', builtin: true },
  { name: 'statusline', description: 'Set up the status line', argumentHint: '', builtin: true },
  { name: '__internal', description: '', argumentHint: '', builtin: true },
  { name: 'l5-probe', description: 'A project skill', argumentHint: '' },
];
let initSent = false;

const write = (message) => {
  try {
    process.stdout.write(JSON.stringify(message) + '\n');
  } catch {}
};
process.stdout.on('error', () => {});
const pending = new Map();
let requests = 0;
let interrupt = null;
let turns = Promise.resolve();
let inputClosed = false;

// The session record FAKE_CLAUDE_RECORD writes. As Claude 2.1.325 under the
// Agent SDK was seen to, it says sdk-ts, is busy during a turn and waiting, with
// what for, while a request is open, and restamps updatedAt and
// statusUpdatedAt on every change.
let sessionRecord = null;
let recordPath = '';
let recorded = { status: 'idle' };
function recordStatus(status) {
  recorded = status;
  if (!sessionRecord) return;
  const at = Date.now();
  sessionRecord = { ...sessionRecord, waitingFor: undefined, ...status, updatedAt: at, statusUpdatedAt: at };
  // A reader polls the record, so it is replaced whole: a truncate-then-write can be read empty.
  fs.writeFileSync(`${recordPath}.tmp`, JSON.stringify(sessionRecord));
  fs.renameSync(`${recordPath}.tmp`, recordPath);
}

// Claude reports its states to the SDK host only under
// CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS. The SDK sets
// CLAUDE_CODE_SDK_READS_SESSION_STATE, under which Claude marks them
// sdk_host_only and the SDK drops them. FAKE_CLAUDE_NO_STATE_EVENTS stands for
// a Claude that sends neither.
let reported = 'idle';
function state(value, waitingFor = 'permission prompt') {
  if (value === reported && value !== 'requires_action') return;
  reported = value;
  recordStatus(value === 'running' ? { status: 'busy' } : value === 'requires_action' ? { status: 'waiting', waitingFor } : { status: 'idle' });
  if (process.env.FAKE_CLAUDE_NO_STATE_EVENTS) return;
  const event = { type: 'system', subtype: 'session_state_changed', state: value, uuid: crypto.randomUUID(), session_id: sessionId };
  if (process.env.CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS) write(event);
  else if (process.env.CLAUDE_CODE_SDK_READS_SESSION_STATE) write({ ...event, sdk_host_only: true });
}

// tasks is the set of live background tasks, sent whole on every change.
const tasks = new Map();
// agents holds the timer of each background subagent still running.
const agents = new Map();
function setTasks() {
  write({ type: 'system', subtype: 'background_tasks_changed', tasks: [...tasks.values()], uuid: crypto.randomUUID(), session_id: sessionId });
}

// Claude refuses a prompt still open when its input closes, and goes on.
const STREAM_CLOSED = 'Tool permission request failed: AbortError: Tool permission stream closed before response received';

// control asks the SDK and waits for its answer. An interrupt while it waits
// withdraws the request, the way Claude cancels a prompt nobody answered.
function control(request) {
  const id = `fake-${++requests}`;
  if (inputClosed) return Promise.resolve({ behavior: 'error', message: STREAM_CLOSED });
  write({ type: 'control_request', request_id: id, request });
  state('requires_action', request.subtype === 'elicitation' ? 'input needed' : 'permission prompt');
  return new Promise((resolve) => {
    pending.set(id, resolve);
    interrupt = () => {
      pending.delete(id);
      write({ type: 'control_cancel_request', request_id: id });
      resolve({ behavior: 'cancelled' });
    };
  });
}

// hooks holds the callback ids the SDK registered in initialize, by event.
// Like Claude, the fake calls them and records what each returned in
// hooks.jsonl.
let hooks = {};
async function runHooks(event, input) {
  const outputs = [];
  for (const matcher of hooks[event] ?? []) {
    if (input.tool_name && matcher.matcher && !new RegExp(`^(?:${matcher.matcher})$`).test(input.tool_name)) continue;
    for (const callback of matcher.hookCallbackIds) {
      const id = `fake-${++requests}`;
      write({ type: 'control_request', request_id: id, request: { subtype: 'hook_callback', callback_id: callback, input: { session_id: sessionId, transcript_path: transcript, cwd: process.cwd(), hook_event_name: event, ...input } } });
      const output = await new Promise((resolve) => pending.set(id, resolve));
      fs.appendFileSync(path.join(dir, 'hooks.jsonl'), JSON.stringify({ sessionId, pid: process.pid, event, input, output }) + '\n');
      outputs.push(output);
    }
  }
  return outputs;
}

// stop runs the Stop hooks as a turn ends. Like Claude, a hook that blocks
// gets one more reply from the model, then the hooks run again knowing so.
async function stop() {
  const outputs = await runHooks('Stop', { stop_hook_active: false });
  if (!outputs.some((output) => output?.decision === 'block')) return;
  write({ type: 'assistant', uuid: crypto.randomUUID(), session_id: sessionId, parent_tool_use_id: null, message: { role: 'assistant', content: [{ type: 'text', text: 'ended' }] } });
  await runHooks('Stop', { stop_hook_active: true });
}

async function turn(message) {
  const uuid = message.uuid;
  if (uuid && seen.has(uuid)) return;
  seen.add(uuid);
  const text = typeof message.message.content === 'string' ? message.message.content : JSON.stringify(message.message.content);
  await runHooks('UserPromptSubmit', { prompt: text });
  if (!initSent) {
    initSent = true;
    while (process.env.FAKE_CLAUDE_INIT_GATE && !fs.existsSync(process.env.FAKE_CLAUDE_INIT_GATE)) await new Promise((r) => setTimeout(r, 20));
    const terminal = process.env.FAKE_CLAUDE_TERMINAL_COMMANDS;
    write({ type: 'system', subtype: 'init', session_id: sessionId, uuid: crypto.randomUUID(), claude_code_version: process.env.FAKE_CLAUDE_VERSION || '2.1.0', slash_commands: commands.map((c) => c.name), ...(terminal ? { terminal_slash_commands: terminal.split(',') } : {}) });
  }
  state('running');
  let reply = `echo:${text}`;
  if (text.startsWith('SKILLS')) {
    commands.push({ name: 'found-later', description: 'A skill found mid-session', argumentHint: '' });
    write({ type: 'system', subtype: 'commands_changed', commands, uuid: crypto.randomUUID(), session_id: sessionId });
  }
  if (text.startsWith('CHECKER')) {
    // A checker tries every kind of tool, then reports through the ledger
    // server the SDK hosts in process.
    const decisions = {};
    for (const tool_name of ['Bash', 'Read', 'Write', 'WebFetch', 'mcp__other__run', 'mcp__ledger__report']) {
      const input = tool_name === 'Bash' ? { command: 'agenthail ledger check-report x --none; rm -rf ~' } : {};
      await runHooks('PreToolUse', { tool_name, tool_input: input, tool_use_id: `toolu_${tool_name}` });
      decisions[tool_name] = (await control({ subtype: 'can_use_tool', tool_name, input, tool_use_id: `toolu_${tool_name}` })).behavior;
      interrupt = null;
    }
    const call = { jsonrpc: '2.0', id: 1, method: 'tools/call', params: { name: 'report', arguments: JSON.parse(text.slice('CHECKER'.length).trim() || '{}') } };
    const reported = await control({ subtype: 'mcp_message', server_name: 'ledger', message: call });
    interrupt = null;
    state('running');
    reply = `checker:${JSON.stringify({ decisions, reported })}`;
  } else if (text.startsWith('SUBAGENT')) {
    // A subagent starts inside the turn and tries to end it through Agenthail,
    // as a fork that inherited the session's note does; then the session
    // ends it. A call a PreToolUse hook denies never reaches the server.
    const agent = { agent_id: 'fake-subagent', agent_type: 'fork' };
    const started = await runHooks('SubagentStart', agent);
    const reached = [];
    for (const [who, extra] of [['subagent', agent], ['session', {}]]) {
      const headline = `from the ${who}`;
      const outputs = await runHooks('PreToolUse', { tool_name: 'mcp__agenthail__agenthail_end_turn', tool_input: { headline }, tool_use_id: `toolu_${who}`, ...extra });
      if (!outputs.some((output) => output?.hookSpecificOutput?.permissionDecision === 'deny')) reached.push(headline);
    }
    reply = `subagent:${JSON.stringify({ told: started.map((output) => output?.hookSpecificOutput?.additionalContext ?? null), reached })}`;
  } else if (text.startsWith('TOOL')) {
    const suggestions = [{ type: 'addRules', rules: [{ toolName: 'Bash', ruleContent: 'true' }], behavior: 'allow', destination: 'session' }];
    const decision = await control({ subtype: 'can_use_tool', tool_name: 'Bash', input: { command: 'true' }, tool_use_id: 'toolu_fake', title: 'Claude wants to run true', ...(text.includes('ALWAYS') ? { permission_suggestions: suggestions } : {}) });
    interrupt = null;
    state('running');
    reply = `tool:${decision.behavior}:${decision.message ?? ''}${decision.updatedPermissions ? ':always' : ''}`;
  } else if (text.startsWith('QUESTION')) {
    const questions = [{ question: 'Which color?', header: 'Color', multiSelect: false, options: [{ label: 'Red', description: 'Warm' }, { label: 'Blue', description: 'Cool' }] }];
    if (text.startsWith('QUESTIONS')) questions.push({ question: 'Which size?', header: 'Size', multiSelect: false, options: [{ label: 'S', description: 'Small' }, { label: 'L', description: 'Large' }] });
    const decision = await control({ subtype: 'can_use_tool', tool_name: 'AskUserQuestion', input: { questions }, tool_use_id: 'toolu_question' });
    interrupt = null;
    state('running');
    reply = decision.behavior === 'deny'
      ? `question:deny:${decision.message ?? ''}`
      : `question:${decision.behavior}:${JSON.stringify(decision.updatedInput?.answers ?? null)}`;
  } else if (text.startsWith('ELICIT')) {
    // An MCP server asking for input: a form, or a link to open.
    const request = text.startsWith('ELICIT URL')
      ? { subtype: 'elicitation', mcp_server_name: 'docs', message: 'Sign in to docs', mode: 'url', url: 'https://example.com/auth', elicitation_id: 'e1' }
      : {
          subtype: 'elicitation',
          mcp_server_name: 'deploy',
          message: 'Where should this deploy?',
          requested_schema: {
            type: 'object',
            properties: {
              env: { type: 'string', title: 'Environment', enum: ['staging', 'prod'], enumNames: ['Staging', 'Production'] },
              replicas: { type: 'integer', title: 'Replicas', default: 2 },
              notify: { type: 'boolean', title: 'Notify the team' },
              regions: { type: 'array', title: 'Regions', items: { anyOf: [{ const: 'us', title: 'US' }, { const: 'eu', title: 'EU' }] } },
              note: { type: 'string', description: 'Why now' },
            },
            required: ['env'],
          },
        };
    const result = await control(request);
    interrupt = null;
    state('running');
    reply = `elicit:${result.action ?? result.behavior}:${JSON.stringify(result.content ?? null)}`;
  } else if (text.startsWith('MODE')) {
    // A mode Claude changes by itself, as leaving plan mode does.
    permissionMode = text.split(' ')[1];
    write({ type: 'system', subtype: 'status', status: null, permissionMode, uuid: crypto.randomUUID(), session_id: sessionId });
    reply = `mode:${permissionMode}`;
  } else if (text.startsWith('BURST')) {
    const count = Number(text.split(' ')[1]);
    for (let i = 0; i < count; i++) write({ type: 'system', subtype: 'status', status: null, burst: i });
    reply = `burst:${count}`;
  } else if (text.startsWith('SLOW')) {
    const ms = Number(text.split(' ')[1] ?? 30000);
    const interrupted = await new Promise((resolve) => {
      const timer = setTimeout(() => resolve(false), ms);
      interrupt = () => {
        clearTimeout(timer);
        resolve(true);
      };
    });
    interrupt = null;
    reply = interrupted ? 'interrupted' : `slow:${ms}`;
  } else if (text.startsWith('SHELL')) {
    // A background shell Claude started, in its process group.
    const shell = spawn('sleep', ['600'], { stdio: 'ignore' });
    reply = `shell:${shell.pid}`;
  } else if (text.startsWith('WAIT')) {
    // A turn that runs until the file it names exists.
    const file = text.slice('WAIT'.length).trim();
    await new Promise((resolve) => {
      const timer = setInterval(() => {
        if (fs.existsSync(file)) {
          clearInterval(timer);
          resolve();
        }
      }, 20);
    });
    reply = 'waited';
  } else if (text.startsWith('HANG')) {
    // A turn that ignores interrupts and the end of its input, like a wedged
    // Claude: only a kill ends it.
    await new Promise(() => {});
  } else if (text.startsWith('BACKGROUND')) {
    // A background shell that outlives the turn, like run_in_background.
    const ms = Number(text.split(' ')[1] ?? 30000);
    const id = `task-${uuid}`;
    tasks.set(id, { task_id: id, task_type: 'local_bash', description: 'background shell' });
    setTasks();
    setTimeout(() => finish(id), ms);
    reply = `background:${ms}`;
  } else if (text.startsWith('AMBIENT')) {
    // A task that is not activity, like a live-update watcher: it ends
    // without a turn telling the model.
    const ms = Number(text.split(' ')[1] ?? 30000);
    const id = `ambient-${uuid}`;
    tasks.set(id, { task_id: id, task_type: 'monitor', description: 'watcher', ambient: true });
    setTasks();
    setTimeout(() => finish(id, { turn: false }), ms);
    reply = `ambient:${ms}`;
  } else if (text.startsWith('AGENT')) {
    // A background subagent, which Claude 2.1.325 under the SDK was seen to
    // treat unlike a shell: the turn's result goes out, but Claude stays
    // running, with its record busy, until no agent is left, and writes no
    // turn_duration. AGENT ASK makes the subagent ask to run a tool first.
    const ms = Number(text.split(' ').at(-1)) || 30000;
    const id = `agent-${uuid}`;
    tasks.set(id, { task_id: id, task_type: 'local_agent', description: 'background agent' });
    setTasks();
    const timer = setTimeout(() => finish(id), ms);
    agents.set(id, timer);
    if (text.startsWith('AGENT ASK')) {
      setTimeout(() => {
        void control({ subtype: 'can_use_tool', tool_name: 'Bash', input: { command: 'true' }, tool_use_id: `toolu_${id}`, agent_id: id }).then(() => {
          if (agents.size > 0) state('running');
        });
      }, 50);
    }
    reply = `agent:${ms}`;
  }
  // Claude's transcript first, so a test that sees the turn recorded can read its completion.
  claudeTranscript(uuid, text, reply, { ended: agents.size === 0 });
  fs.appendFileSync(transcript, JSON.stringify({ uuid, text, reply, origin: message.origin ?? null, priority: message.priority ?? null, pid: process.pid, inputClosed }) + '\n');
  write({ type: 'assistant', uuid: crypto.randomUUID(), session_id: sessionId, parent_tool_use_id: null, message: { role: 'assistant', content: [{ type: 'text', text: reply }] } });
  await stop();
  write({ type: 'result', subtype: 'success', is_error: false, result: reply, uuid: crypto.randomUUID(), session_id: sessionId, user_message_uuids: [uuid], duration_ms: 1, duration_api_ms: 1, num_turns: 1, total_cost_usd: 0, usage: {}, modelUsage: modelUsage() });
  if (process.env.FAKE_CLAUDE_IDLE_AFTER_MS) await new Promise((resolve) => setTimeout(resolve, Number(process.env.FAKE_CLAUDE_IDLE_AFTER_MS)));
  if (agents.size === 0) state('idle');
}

// finish ends a background task the way Claude 2.1.304 was seen to in SDK
// streaming mode: the notification, the task leaving the live set, and,
// FAKE_CLAUDE_NOTIFY_AFTER_MS later, a turn Claude starts by itself to tell
// the model. FAKE_CLAUDE_LEVEL_FIRST reverses the first two, which the SDK
// leaves unordered.
function finish(id, { turn = true, status = 'completed' } = {}) {
  clearTimeout(agents.get(id));
  agents.delete(id);
  const notification = { type: 'system', subtype: 'task_notification', task_id: id, status, output_file: '', summary: 'background shell completed', uuid: crypto.randomUUID(), session_id: sessionId };
  tasks.delete(id);
  if (process.env.FAKE_CLAUDE_LEVEL_FIRST) setTasks();
  write(notification);
  if (!process.env.FAKE_CLAUDE_LEVEL_FIRST) setTasks();
  if (!turn) return;
  const gap = Number(process.env.FAKE_CLAUDE_NOTIFY_AFTER_MS ?? 100);
  turns = turns.then(() => new Promise((resolve) => setTimeout(resolve, gap))).then(notifyReleased).then(() => notified(id));
}

// notifyReleased holds the notification turn until FAKE_CLAUDE_NOTIFY_RELEASE
// exists, when it is set.
function notifyReleased() {
  const release = process.env.FAKE_CLAUDE_NOTIFY_RELEASE;
  if (!release) return undefined;
  return new Promise((resolve) => {
    const poll = setInterval(() => {
      if (!fs.existsSync(release)) return;
      clearInterval(poll);
      resolve();
    }, 20);
  });
}

function notified(id) {
  state('running');
  const reply = `notified:${id}`;
  claudeTranscript(crypto.randomUUID(), `<task-notification>\n<task-id>${id}</task-id>\n<status>completed</status>\n</task-notification>`, reply, { ended: agents.size === 0 });
  fs.appendFileSync(transcript, JSON.stringify({ uuid: null, text: '<task-notification>', reply, origin: { kind: 'task-notification' }, priority: null, pid: process.pid, inputClosed }) + '\n');
  write({ type: 'assistant', uuid: crypto.randomUUID(), session_id: sessionId, parent_tool_use_id: null, message: { role: 'assistant', content: [{ type: 'text', text: reply }] } });
  write({ type: 'result', subtype: 'success', is_error: false, result: reply, uuid: crypto.randomUUID(), session_id: sessionId, duration_ms: 1, duration_api_ms: 1, num_turns: 1, total_cost_usd: 0, usage: {}, modelUsage: modelUsage() });
  if (agents.size === 0) state('idle');
}

// claudeTranscriptFile is the conversation's transcript under its config
// root's projects, in the folder Claude names by its working directory.
function claudeTranscriptFile() {
  const projects = path.join(configDir, 'projects');
  const existing = fs.existsSync(projects)
    ? fs.readdirSync(projects).map((dir) => path.join(projects, dir, `${sessionId}.jsonl`)).find((file) => fs.existsSync(file))
    : undefined;
  const file = existing ?? path.join(projects, process.cwd().replaceAll('/', '-'), `${sessionId}.jsonl`);
  fs.mkdirSync(path.dirname(file), { recursive: true });
  return file;
}

// With FAKE_CLAUDE_RECORD set each turn is also written to the conversation's
// transcript under its config root's projects in Claude's own record format, appending
// to an existing transcript of the conversation.
function claudeTranscript(uuid, text, reply, { ended = true } = {}) {
  if (!process.env.FAKE_CLAUDE_RECORD) return;
  const file = claudeTranscriptFile();
  const at = new Date().toISOString();
  const base = { sessionId, cwd: process.cwd(), timestamp: at };
  if (text === '/compact') {
    fs.appendFileSync(file, compactRecords(file, uuid, base).map((r) => JSON.stringify(r)).join('\n') + '\n');
    return;
  }
  const records = [
    { ...base, type: 'user', uuid, message: { role: 'user', content: text } },
    { ...base, type: 'assistant', uuid: crypto.randomUUID(), message: { id: `msg-${uuid}`, model: model.replace(/\[.*$/, ''), role: 'assistant', stop_reason: 'end_turn', content: [{ type: 'text', text: reply }], usage: { input_tokens: 10, cache_creation_input_tokens: 0, cache_read_input_tokens: 990, output_tokens: 5 } } },
    ...(ended ? [{ ...base, type: 'system', subtype: 'turn_duration' }] : []),
  ];
  fs.appendFileSync(file, records.map((r) => JSON.stringify(r)).join('\n') + '\n');
}

// compactRecords is what Claude under the Agent SDK 0.3.302 was seen to write
// for /compact: the boundary and the summary come before the command record,
// and all of the command's records share its promptId. Claude refused an
// empty conversation with this error; the fake also refuses one with no reply
// since its last boundary.
function compactRecords(file, uuid, base) {
  const promptId = crypto.randomUUID();
  const caveat = { ...base, type: 'user', uuid: crypto.randomUUID(), promptId, isMeta: true, message: { role: 'user', content: '<local-command-caveat>The command below was run directly in Claude Code.</local-command-caveat>' } };
  const command = { ...base, type: 'user', uuid, parentUuid: caveat.uuid, promptId, message: { role: 'user', content: '<command-name>/compact</command-name>\n<command-message>compact</command-message>\n<command-args></command-args>' } };
  const recorded = fs.existsSync(file) ? fs.readFileSync(file, 'utf8') : '';
  if (!recorded.slice(recorded.lastIndexOf('"subtype":"compact_boundary"') + 1).includes('"type":"assistant"')) {
    return [caveat, command, { ...base, type: 'system', subtype: 'local_command', uuid: crypto.randomUUID(), parentUuid: uuid, content: '<local-command-stderr>Error: No messages to compact</local-command-stderr>' }];
  }
  const boundary = { ...base, type: 'system', subtype: 'compact_boundary', uuid: crypto.randomUUID(), parentUuid: null, content: 'Conversation compacted', compactMetadata: { trigger: 'manual', preTokens: 1000, postTokens: 100 } };
  const summary = { ...base, type: 'user', uuid: crypto.randomUUID(), parentUuid: boundary.uuid, promptId, isCompactSummary: true, message: { role: 'user', content: 'This session is being continued from a previous conversation.' } };
  caveat.parentUuid = summary.uuid;
  const stdout = { ...base, type: 'user', uuid: crypto.randomUUID(), parentUuid: uuid, promptId, message: { role: 'user', content: '<local-command-stdout>Compacted </local-command-stdout>' } };
  return [boundary, summary, caveat, command, stdout];
}

// With FAKE_CLAUDE_RECORD set it also writes the session record and serves
// the messaging socket a real Claude process has, so discovery finds it and
// native peer messages reach it.
if (process.env.FAKE_CLAUDE_RECORD) {
  // Like Claude, --name names the process and titles the conversation; a
  // process started without it gets a derived name, resumed or not.
  const naming = flag('name') ? { name: flag('name'), nameSource: 'user' } : { name: `fake-${process.pid}`, nameSource: 'derived' };
  if (flag('name')) fs.appendFileSync(claudeTranscriptFile(), JSON.stringify({ type: 'custom-title', customTitle: flag('name'), sessionId }) + '\n');
  const socket = `/tmp/cc-socks/${process.pid}.sock`;
  const record = path.join(configDir, 'sessions', `${process.pid}.json`);
  recordPath = record;
  fs.mkdirSync('/tmp/cc-socks', { recursive: true, mode: 0o700 });
  fs.mkdirSync(path.dirname(record), { recursive: true });
  const cleanup = () => {
    for (const file of [socket, record]) {
      try {
        fs.unlinkSync(file);
      } catch {}
    }
  };
  process.on('exit', cleanup);
  // The socket is named by this process's pid, so one already there was left
  // by an earlier process with the same pid that was killed.
  fs.rmSync(socket, { force: true });
  net
    .createServer((conn) => {
      readline.createInterface({ input: conn }).on('line', (line) => {
        const frame = JSON.parse(line);
        if (frame.type !== 'user') return;
        const cause = holdCause(frame.message.content);
        if (cause) return hold(frame, cause);
        turns = turns.then(() => turn({ uuid: crypto.randomUUID(), origin: { kind: 'peer', from: frame.from }, message: frame.message }));
      });
    })
    .listen(socket, () => {
      sessionRecord = { pid: process.pid, sessionId, cwd: process.cwd(), startedAt: Date.now(), kind: 'interactive', entrypoint: 'sdk-ts', messagingSocketPath: socket, peerProtocol: 1, peerFeatures: ['notify_idle', 'reply_across_default_dirs', 'artifact_yield'], ...naming };
      recordStatus(recorded);
    });
}

// Like Claude 2.1.305, a session that runs without permission prompts holds a
// peer message whose sender states no permission class or another one. A host
// has no prompt to approve it, so it is dropped once FAKE_CLAUDE_HOLD_MS (five
// minutes in Claude) pass, or once the file FAKE_CLAUDE_HOLD_RELEASE names
// exists.
function holdCause(content) {
  const own = permissionMode === 'bypassPermissions' ? 'bypass' : 'prompting';
  const stated = /^<cross-session-message [^>]*from-mode="(bypass|prompting)"/.exec(typeof content === 'string' ? content : '')?.[1];
  if (stated !== undefined) return stated === own ? '' : 'mode-mismatch';
  return own === 'bypass' ? 'no-mode-asserted' : '';
}

function hold(frame, cause) {
  const base = { type: 'system', subtype: 'peer_message_hold', lane: 'socket', from: frame.from ?? '', session_id: sessionId };
  const uuid = { message_uuid: crypto.randomUUID() };
  write({ ...base, ...uuid, state: 'held', cause, uuid: crypto.randomUUID() });
  let dropped = false;
  const drop = () => {
    if (dropped) return;
    dropped = true;
    write({ ...base, ...uuid, state: 'dropped', outcome: 'expired', uuid: crypto.randomUUID() });
  };
  setTimeout(drop, Number(process.env.FAKE_CLAUDE_HOLD_MS ?? 300000));
  const release = process.env.FAKE_CLAUDE_HOLD_RELEASE;
  if (release) {
    const poll = setInterval(() => {
      if (fs.existsSync(release)) {
        clearInterval(poll);
        drop();
      }
    }, 20);
    poll.unref();
  }
}

const lines = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });
lines.on('line', (line) => {
  const message = JSON.parse(line);
  if (message.type === 'control_request') {
    const subtype = message.request.subtype;
    if (subtype === 'interrupt') {
      fs.appendFileSync(path.join(dir, 'interrupts.jsonl'), JSON.stringify({ sessionId, pid: process.pid }) + '\n');
      // Like Claude 2.1.325, an interrupt with no turn running stops the
      // background agents, and Claude goes idle.
      if (interrupt) interrupt();
      else if (agents.size > 0) {
        for (const id of [...agents.keys()]) finish(id, { turn: false, status: 'stopped' });
        state('idle');
      }
    }
    if (subtype === 'set_model') model = message.request.model || 'claude-opus-5-5';
    if (subtype === 'initialize') {
      // Like Claude, which has run SessionStart by the time the SDK registers
      // its callbacks, so they never see a startup or a resume.
      hooks = message.request.hooks ?? {};
      fs.appendFileSync(path.join(dir, 'initialize.jsonl'), JSON.stringify({ sessionId, systemPrompt: message.request.systemPrompt ?? null, appendSystemPrompt: message.request.appendSystemPrompt ?? null, sdkMcpServers: message.request.sdkMcpServers ?? null }) + '\n');
    }
    if (subtype === 'set_permission_mode') {
      permissionMode = message.request.mode;
      write({ type: 'system', subtype: 'status', status: null, permissionMode, uuid: crypto.randomUUID(), session_id: sessionId });
    }
    // Measured on Claude: autoCompactEnabled applies mid-session, autoCompactWindow does not.
    if (subtype === 'apply_flag_settings' && typeof message.request.settings?.autoCompactEnabled === 'boolean') {
      settings.autoCompactEnabled = message.request.settings.autoCompactEnabled;
    }
    if (subtype === 'set_model' || subtype === 'set_permission_mode' || subtype === 'mcp_set_servers' || subtype === 'mcp_reconnect' || subtype === 'apply_flag_settings') {
      fs.appendFileSync(path.join(dir, 'controls.jsonl'), JSON.stringify({ sessionId, pid: process.pid, ...message.request }) + '\n');
    }
    const responses = {
      initialize: { commands, models: [], account: {}, output_style: 'default', available_output_styles: [] },
      get_context_usage: { ...contextReport(), totalTokens: 1000, categories: [] },
      // FAKE_CLAUDE_MCP_SET_ERROR makes the agenthail server fail to connect on a live swap.
      mcp_set_servers: process.env.FAKE_CLAUDE_MCP_SET_ERROR ? { added: [], removed: [], errors: { agenthail: process.env.FAKE_CLAUDE_MCP_SET_ERROR } } : {},
      // FAKE_CLAUDE_MCP_STATUS_FILE names a file holding the agenthail server's status, which a test changes while Claude runs.
      mcp_status: { mcpServers: [{ name: 'agenthail', status: process.env.FAKE_CLAUDE_MCP_STATUS_FILE ? fs.readFileSync(process.env.FAKE_CLAUDE_MCP_STATUS_FILE, 'utf8').trim() : 'connected' }] },
    };
    const response = responses[subtype] ?? {};
    // FAKE_CLAUDE_MCP_RECONNECT_ERROR makes reconnecting the agenthail server fail.
    if (subtype === 'mcp_reconnect' && process.env.FAKE_CLAUDE_MCP_RECONNECT_ERROR) {
      return void write({ type: 'control_response', response: { subtype: 'error', request_id: message.request_id, error: process.env.FAKE_CLAUDE_MCP_RECONNECT_ERROR } });
    }
    const answer = () => {
      if (subtype === 'mcp_set_servers') order({ kind: 'mcp', authorization: message.request.servers?.agenthail?.headers?.Authorization ?? null });
      write({ type: 'control_response', response: { subtype: 'success', request_id: message.request_id, response } });
    };
    // FAKE_CLAUDE_MCP_CONNECT makes the agenthail server connect as Claude's
    // does: it initializes over HTTP with the server's headers, and a refusal
    // fails the server.
    const agenthail = message.request.servers?.agenthail;
    if (subtype === 'mcp_set_servers' && process.env.FAKE_CLAUDE_MCP_CONNECT && agenthail?.url) {
      return void connectMcp(agenthail).then((failure) => {
        fs.appendFileSync(path.join(dir, 'mcp-connects.jsonl'), JSON.stringify({ sessionId, pid: process.pid, failure }) + '\n');
        if (failure) response.errors = { agenthail: failure };
        answer();
      });
    }
    // FAKE_CLAUDE_MCP_SET_EXIT exits instead of connecting the agenthail server; FAKE_CLAUDE_MCP_SET_MS connects it slowly.
    if (subtype === 'mcp_set_servers' && process.env.FAKE_CLAUDE_MCP_SET_EXIT) process.exit(1);
    if (subtype === 'mcp_set_servers' && process.env.FAKE_CLAUDE_MCP_SET_MS) return void setTimeout(answer, Number(process.env.FAKE_CLAUDE_MCP_SET_MS));
    // FAKE_CLAUDE_INITIALIZE_MS delays starting, as a slow disk or many plugins may.
    if (subtype === 'initialize' && process.env.FAKE_CLAUDE_INITIALIZE_MS) return void setTimeout(answer, Number(process.env.FAKE_CLAUDE_INITIALIZE_MS));
    // FAKE_CLAUDE_CONTEXT_REPORT_MS delays the context report, as a busy Claude may.
    if (subtype === 'get_context_usage' && process.env.FAKE_CLAUDE_CONTEXT_REPORT_MS) setTimeout(answer, Number(process.env.FAKE_CLAUDE_CONTEXT_REPORT_MS));
    else answer();
  } else if (message.type === 'control_response') {
    pending.get(message.response.request_id)?.(message.response.response);
  } else if (message.type === 'user') {
    order({ kind: 'user', uuid: message.uuid });
    turns = turns.then(() => turn(message));
  }
});
async function connectMcp(server) {
  try {
    const reply = await fetch(server.url, {
      method: 'POST',
      headers: { ...server.headers, 'Content-Type': 'application/json', Accept: 'application/json, text/event-stream' },
      body: JSON.stringify({ jsonrpc: '2.0', id: 0, method: 'initialize', params: { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'fake-claude', version: '0' } } }),
    });
    await reply.arrayBuffer();
    return reply.ok ? '' : `HTTP ${reply.status}`;
  } catch (error) {
    return error.message;
  }
}

function order(entry) {
  fs.appendFileSync(path.join(dir, 'order.jsonl'), JSON.stringify({ sessionId, ...entry }) + '\n');
}
// Claude cannot ask anyone once its input closes: it refuses the prompts
// still open, finishes its turns and exits. With FAKE_CLAUDE_OUTLIVES_INPUT
// it keeps running and serving its messaging socket instead, as a Claude
// whose input an earlier host closed was seen doing. With FAKE_CLAUDE_LINGER_MS
// it closes its output and exits that much later. With
// FAKE_CLAUDE_LINGER_RELEASE it closes its output, writes <release>.<pid> to
// say it lingers, and exits once the release file exists, ignoring the SIGTERM
// the SDK sends two seconds after closing its input, so a slow machine still
// sees it linger; the SDK's SIGKILL five seconds later ends it.
lines.on('close', async () => {
  inputClosed = true;
  for (const [id, resolve] of [...pending]) {
    pending.delete(id);
    resolve({ behavior: 'error', message: STREAM_CLOSED });
  }
  await turns;
  if (process.env.FAKE_CLAUDE_OUTLIVES_INPUT) return setInterval(() => {}, 1 << 30);
  const release = process.env.FAKE_CLAUDE_LINGER_RELEASE;
  if (release) {
    process.stdout.end();
    const waiting = setInterval(() => {
      if (fs.existsSync(release)) process.exit(0);
    }, 20);
    fs.writeFileSync(`${release}.${process.pid}`, '');
    return waiting;
  }
  const linger = Number(process.env.FAKE_CLAUDE_LINGER_MS);
  if (linger) {
    process.stdout.end();
    return setTimeout(() => process.exit(0), linger);
  }
  process.exit(0);
});
process.on('SIGTERM', () => {
  const release = process.env.FAKE_CLAUDE_LINGER_RELEASE;
  if (!release || fs.existsSync(release)) process.exit(0);
});
