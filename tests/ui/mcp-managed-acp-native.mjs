import assert from 'node:assert/strict';
import { existsSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import test from 'node:test';
import { nativePage, until } from '../../scripts/reactive/cdp.mjs';

function records(log) {
  if (!existsSync(log)) return [];
  return readFileSync(log, 'utf8').trim().split(/\r?\n/).filter(Boolean).map(line => JSON.parse(line));
}

function exited(pid) {
  try {
    process.kill(pid, 0);
    return false;
  } catch (error) {
    if (error.code === 'ESRCH') return true;
    throw error;
  }
}

test('running Cockpit probes an installed managed ACP agent over stdio and reaps it', {
  skip: process.env.OSG_MCP_MANAGED_ACP !== '1',
  timeout: 30000,
}, async () => {
  const log = process.env.OSG_ACP_FIXTURE_LOG;
  assert.ok(log, 'The fixture log path must point to the copied isolated ACP fixture.');
  const hangMarker = join(dirname(log), 'mcp-managed-acp-hang');
  const page = await nativePage();
  try {
    await until(() => page.evaluate("Boolean(window.__TAURI_INTERNALS__?.invoke)"));
    const probe = () => page.evaluate("window.__TAURI_INTERNALS__.invoke('mcp_managed_acp_probe')");
    const result = await probe();
    assert.deepEqual(result, { protocolVersion: 1, agentName: 'Cockpit fixture agent' });

    const fixture = await until(() => {
      const observed = records(log);
      const started = observed.find(record => record.event === 'started');
      const requests = observed.filter(record => record.event === 'request').map(record => record.message);
      return started && requests.length >= 2 ? { started, requests } : undefined;
    }, Boolean);

    assert.notEqual(fixture.started.cwd, process.cwd(), 'The managed agent must start in an isolated temporary working directory.');
    assert.equal(fixture.started.inheritedProbeConfiguration, false, 'The child must not inherit the configured executable path.');
    assert.equal(fixture.requests[0].method, 'initialize');
    assert.equal(fixture.requests[0].params.protocolVersion, 1);
    assert.deepEqual(fixture.requests[0].params.clientCapabilities, {});
    assert.deepEqual(fixture.requests[0].params.clientInfo, {
      name: 'opensimgear-cockpit',
      title: 'OpenSimGear Cockpit',
      version: JSON.parse(readFileSync(new URL('../../package.json', import.meta.url))).version,
    });
    assert.equal(fixture.requests[1].method, 'session/new');
    assert.deepEqual(fixture.requests[1].params.mcpServers, []);
    assert.equal(fixture.requests[1].params.cwd, fixture.started.cwd);

    await until(() => exited(fixture.started.pid));
    assert.equal(existsSync(fixture.started.cwd), false);

    writeFileSync(hangMarker, '');
    const timeout = assert.rejects(probe, /did not finish its connection check in time/);
    const hung = await until(() => records(log).find(record => record.event === 'started' && record.hang));
    assert.equal(exited(hung.pid), false);
    await assert.rejects(probe, /An ACP connection check is already running/);
    await timeout;
    await until(() => exited(hung.pid));
    assert.equal(existsSync(hung.cwd), false);
  } finally {
    rmSync(hangMarker, { force: true });
    page.close();
  }
});
