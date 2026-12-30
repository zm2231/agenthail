// The host as the background service runs it: an extension and a project's plugin change the same ledger.
import '../../scripts/test-home.mjs';
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import fs from 'node:fs/promises';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const SECRET = 's'.repeat(40);
const STEPS = [['scope', 'Scope'], ['build', 'Build'], ['ship', 'Ship']].map(([id, label]) => ({ id, label, phase: id }));

test('an extension and a project plugin both change the steps of that project alone', async t => {
  const home = await fs.realpath(await fs.mkdtemp('/tmp/ahx-'));
  t.after(() => fs.rm(home, { recursive: true, force: true }));
  const write = async (file, text) => {
    await fs.mkdir(path.dirname(path.join(home, file)), { recursive: true });
    await fs.writeFile(path.join(home, file), text);
  };
  await write('ext/label/server.ts', `export default ah => ah.change('agenthail.ledger.steps', steps => steps.map(step => step.id === 'ship' ? { ...step, label: 'Released' } : step), { project: 'one' });`);
  await write('one/.agenthail/plugins/qa/plugin.json', '{"name": "acme.qa", "title": "QA"}');
  await write('one/.agenthail/plugins/qa/server.ts', `import { LedgerSteps, plugin } from '@agenthail/api';
export default plugin('acme.qa').server(ah => ah.change(LedgerSteps, steps => steps.toSpliced(2, 0, { id: 'qa', label: 'QA', phase: 'verify', tag: 'qa' })));`);

  const socket = path.join(home, 's');
  const child = spawn(process.execPath, ['--no-warnings', fileURLToPath(new URL('../host.mjs', import.meta.url)), '--socket', socket, '--version', 't', '--store', path.join(home, 'store.db'), '--plugins', path.join(home, 'core')], { stdio: ['pipe', 'inherit', 'inherit'] });
  t.after(() => child.kill('SIGKILL'));
  child.stdin.write(`${SECRET}\n`);
  const call = (method, params) => new Promise((resolve, reject) => {
    const to = net.connect(socket);
    let text = '';
    to.on('error', reject).on('data', part => (text += part)).on('end', () => {
      const { result, error } = JSON.parse(text);
      error ? reject(new Error(error.message)) : resolve(result);
    });
    to.write(`${JSON.stringify({ id: 1, token: SECRET, method, params })}\n`);
  });
  for (;;) {
    if (await call('hello').then(() => true, () => false)) break;
    await new Promise(done => setTimeout(done, 20));
  }
  const labels = async () => {
    const { steps } = await call('ledgerSteps', { projects: ['one', 'two'].map(project => ({ project, steps: STEPS })) });
    return Object.fromEntries(Object.entries(steps).map(([project, all]) => [project, all.map(({ label }) => label).join(' ')]));
  };
  await call('pluginProjects', { projects: ['one', 'two'].map(id => ({ id, root: path.join(home, id) })) });
  const loaded = await call('load', { extensions: [{ id: 'label', dir: path.join(home, 'ext/label') }] });
  assert.equal(loaded.extensions[0].state, 'loaded', loaded.extensions[0].error);
  assert.deepEqual(await labels(), { one: 'Scope Build Released' });
  const { seq, plugins } = await call('plugins');
  assert.deepEqual(plugins.map(({ name, home, allowed }) => [name, home, allowed]), [['acme.qa', 'project:one', false]]);
  const waiting = call('pluginsWait', { after: seq });
  await call('pluginAllow', { plugin: 'acme.qa', home: 'project:one', on: true });
  assert.notEqual((await waiting).seq, seq);
  assert.deepEqual(await labels(), { one: 'Scope Build QA Released' });
  await call('pluginSwitch', { plugin: 'label', place: 'project:one', on: false });
  assert.deepEqual(await labels(), { one: 'Scope Build QA Ship' });
  child.stdin.end();
  assert.equal(await new Promise(done => child.on('exit', done)), 0);
});
