import '../../scripts/test-home.mjs';
import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import readline from 'node:readline';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

const fake = path.join(path.dirname(fileURLToPath(import.meta.url)), 'fake-claude.mjs');

async function until(read, done) {
  for (let i = 0; i < 250; i++) {
    const value = read();
    if (value !== undefined && done(value)) return value;
    await new Promise((resolve) => setTimeout(resolve, 20));
  }
  assert.fail(`never reached: ${JSON.stringify(read())}`);
}

test('the fake reports its session in its record and in agents --json the way Claude does', async (t) => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'fake-claude-'));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  const env = { ...process.env, HOME: root, CLAUDE_CONFIG_DIR: path.join(root, 'claude'), FAKE_CLAUDE_DIR: root, FAKE_CLAUDE_RECORD: '1' };
  const sessionId = crypto.randomUUID();
  const child = spawn(process.execPath, [fake, `--session-id=${sessionId}`], { cwd: root, env, stdio: ['pipe', 'pipe', 'ignore'] });
  t.after(() => child.kill());
  const requests = [];
  readline.createInterface({ input: child.stdout }).on('line', (line) => {
    const message = JSON.parse(line);
    if (message.type === 'control_request') requests.push(message);
  });
  const recordFile = path.join(root, 'claude', 'sessions', `${child.pid}.json`);
  const record = () => (fs.existsSync(recordFile) ? JSON.parse(fs.readFileSync(recordFile, 'utf8')) : undefined);
  const agents = () => JSON.parse(execFileSync(process.execPath, [fake, 'agents', '--json', '--all'], { env, encoding: 'utf8' }));
  const send = (text) => child.stdin.write(JSON.stringify({ type: 'user', uuid: crypto.randomUUID(), message: { role: 'user', content: text } }) + '\n');

  const idle = await until(record, (r) => r.status === 'idle');
  assert.equal(idle.entrypoint, 'sdk-ts');
  assert.ok(idle.updatedAt >= idle.startedAt && idle.statusUpdatedAt === idle.updatedAt);
  assert.ok(idle.peerFeatures.includes('notify_idle'));

  const release = path.join(root, 'release');
  send(`WAIT ${release}`);
  const busy = await until(record, (r) => r.status === 'busy');
  assert.ok(busy.updatedAt >= idle.updatedAt);
  assert.deepEqual(agents(), [{ pid: child.pid, cwd: fs.realpathSync(root), kind: 'interactive', startedAt: idle.startedAt, sessionId, name: idle.name, status: 'busy' }]);
  fs.writeFileSync(release, '');
  await until(record, (r) => r.status === 'idle');

  send('TOOL');
  const waiting = await until(record, (r) => r.status === 'waiting');
  assert.equal(waiting.waitingFor, 'permission prompt');
  const ask = await until(() => requests.find((r) => r.request.subtype === 'can_use_tool'), Boolean);
  child.stdin.write(JSON.stringify({ type: 'control_response', response: { subtype: 'success', request_id: ask.request_id, response: { behavior: 'deny', message: 'no' } } }) + '\n');
  const settled = await until(record, (r) => r.status === 'idle');
  assert.equal(settled.waitingFor, undefined);

  child.stdin.end();
  await new Promise((resolve) => child.once('exit', resolve));
  assert.deepEqual(agents(), []);
});
