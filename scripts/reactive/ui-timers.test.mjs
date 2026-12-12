import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { copyFileSync, mkdirSync, mkdtempSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { checkUiTimers } from './ui-timers.mjs';

test('current timing scan refuses to replace the historical inventory', () => {
  const audit = fileURLToPath(new URL('./audit.mjs', import.meta.url));
  const result = spawnSync(process.execPath, [audit, '--output=docs/reactive/refresh-sites.json'], {encoding:'utf8'});
  assert.equal(result.status, 1);
  assert.match(result.stderr, /Current timing scans cannot replace the historical inventory/);
});

test('frontend interval guard detects multiline direct and property calls', () => {
  for (const callee of ['setInterval', 'window.setInterval', 'window["setInterval"]']) {
    assert.throws(() => checkUiTimers([['src/Test.svelte',
      `<script lang="ts">const timer = ${callee}\n(() => fetch('/status'), 1000);</script>`]]),
    /unclassified setInterval/);
  }
  assert.doesNotThrow(() => checkUiTimers([['src/Deadline.ts',
    'const label = "setInterval(fetch, 1)";']]));
});

test('an approved deadline cannot be replaced or duplicated', () => {
  const file = 'apps/browser-companion/src/worker-session.ts';
  const allowed = 'timer = clock.setTimeout(maintain, Math.max(0, Math.ceil(next - now())));';
  const retry = 'retry = clock.setTimeout(() => { retry = undefined; void connect(); }, 1000);';
  assert.doesNotThrow(() => checkUiTimers([[file, allowed + retry]]));
  assert.throws(() => checkUiTimers([[file, allowed + retry + allowed]]), /unclassified setTimeout/);
  assert.throws(() => checkUiTimers([[file, retry + allowed.replace('maintain', '() => fetch("/status")')]]),
    /unclassified setTimeout/);
});

test('a self-scheduling timeout requires an explicit owner', () => {
  for (const callee of ['setTimeout', 'window.setTimeout', 'globalThis["setTimeout"]', 'globalThis[`setTimeout`]']) {
    assert.throws(() => checkUiTimers([['src/Repeat.ts',
      `async function refresh(){ await fetch('/status'); ${callee}(refresh, 250); }`]]),
    /unclassified setTimeout/);
  }
});

test('whitespace in timer arguments is ignored only outside string literals', () => {
  const file = 'apps/browser-companion/src/socket-transport.ts';
  const connect = "setTimeout(() => { socket.close(); reject(new Error('Cockpit connection timed out')); }, 3000);";
  const reply = "setTimeout(() => { this.fail(new Error('Cockpit reply timed out')); this.socket?.close(); }, 4000);";
  assert.doesNotThrow(() => checkUiTimers([[file, connect + reply]]));
  assert.throws(() => checkUiTimers([[file, connect.replace('connection timed', 'connectiontimed') + reply]]),
    /unclassified setTimeout/);
  assert.throws(() => checkUiTimers([[file, connect]]), /stale setTimeout/);
});

test('a frame loop requires a reviewed rendering owner', () => {
  for (const callee of ['requestAnimationFrame', 'window.requestAnimationFrame', 'window["requestAnimationFrame"]']) {
    assert.throws(() => checkUiTimers([['src/Repeat.ts',
      `function refresh(){ fetch('/status'); ${callee}(refresh); }`]]),
    /unclassified requestAnimationFrame/);
  }
  const file = 'packages/companion-ui/src/CompiledWidget.svelte';
  const script = '<script>requestAnimationFrame(() => { raf = undefined; tickClock(); });</script>';
  const timedScript = script.replace('</script>',
    'setTimeout(() => { deadline = timeout = undefined; tickClock(); }, Math.max(0, Math.ceil(next - performance.now())));</script>');
  assert.doesNotThrow(() => checkUiTimers([[file, timedScript]]));
  assert.throws(() => checkUiTimers([[file, timedScript.replace('tickClock()', 'refresh()')]]),
    /unclassified requestAnimationFrame/);
});

test('the working-tree audit follows unstaged moves and still checks the new source', t => {
  const scratch = fileURLToPath(new URL('../../.research/', import.meta.url));
  mkdirSync(scratch, { recursive: true });
  const cwd = mkdtempSync(join(scratch, 'timer-audit-'));
  t.after(() => rmSync(cwd, { recursive: true, force: true }));
  const env = { ...process.env };
  for (const key of ['GIT_DIR', 'GIT_WORK_TREE', 'GIT_INDEX_FILE', 'GIT_COMMON_DIR']) delete env[key];
  const options = { cwd, env, encoding: 'utf8' };
  const scripts = join(cwd, 'scripts/reactive');
  mkdirSync(scripts, { recursive: true });
  for (const name of ['audit.mjs', 'ui-timers.mjs']) {
    copyFileSync(new URL(name, import.meta.url), join(scripts, name));
  }
  execFileSync('git', ['init', '--quiet'], options);
  mkdirSync(join(cwd, 'src'));
  writeFileSync(join(cwd, 'src/before.ts'), 'export const value = 1;');
  execFileSync('git', ['add', '--force', 'src/before.ts'], options);
  const moved = join(cwd, 'src/after.ts');
  renameSync(join(cwd, 'src/before.ts'), moved);
  const audit = () => spawnSync(process.execPath, ['scripts/reactive/audit.mjs', '--check-ui-timers'], options);

  const clean = audit();
  assert.equal(clean.status, 0, clean.stderr);
  writeFileSync(moved, 'setInterval(refresh, 1000);');
  const violation = audit();
  assert.equal(violation.status, 1);
  assert.match(violation.stderr, /src\/after\.ts: unclassified setInterval/);
});
