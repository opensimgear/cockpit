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
  const releaseMarker = join(dirname(log), 'mcp-managed-acp-release');
  rmSync(releaseMarker, { force: true });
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

    const requestCount = records(log).filter(record => record.event === 'request').length;
    await assert.rejects(page.evaluate("window.__TAURI_INTERNALS__.invoke('mcp_managed_acp_probe', { prompt: '   ' })"));
    await assert.rejects(page.evaluate("window.__TAURI_INTERNALS__.invoke('mcp_managed_acp_probe', { prompt: 'x'.repeat(8193) })"));
    assert.equal(records(log).filter(record => record.event === 'request').length, requestCount,
      'Invalid prompts must be rejected before another provider is spawned.');

    const prompt = 'Say hello exactly.';
    await page.evaluate(`(async()=>{
      const {Channel}=await import('/node_modules/@tauri-apps/api/core.js');
      window.__acpChunks=[];
      const onText=new Channel(value=>window.__acpChunks.push(value));
      window.__acpPrompt=window.__TAURI_INTERNALS__.invoke('mcp_managed_acp_probe', {prompt:${JSON.stringify(prompt)},onText});
    })()`);
    const prompting = await until(() => {
      const observed = records(log);
      const started = observed.filter(record => record.event === 'started').at(-1);
      const firstChunk = observed.find(record => record.event === 'first-chunk-sent');
      return started && firstChunk ? started : undefined;
    }, Boolean);
    await until(() => page.evaluate('window.__acpChunks.length === 1'));
    assert.deepEqual(await page.evaluate('window.__acpChunks'), ['Hello '],
      'The first message chunk must arrive before the fixture releases its final response; wrong-session and thought chunks are ignored.');
    assert.equal(existsSync(releaseMarker), false);
    writeFileSync(releaseMarker, '');
    const answer = await page.evaluate('window.__acpPrompt');
    assert.deepEqual(answer, { protocolVersion: 1, agentName: 'Cockpit fixture agent', answer: { text: 'Hello world', stopReason: 'end_turn' } });
    assert.deepEqual(await page.evaluate('window.__acpChunks'), ['Hello ', 'world']);
    const prompted = await until(() => {
      const observed = records(log);
      const started = observed.find(record => record.pid === prompting.pid);
      const requests = observed.filter(record => record.event === 'request' && record.message.method === 'session/prompt');
      const released = observed.some(record => record.event === 'release-observed');
      return started && requests.length && released ? { started, request: requests[0].message } : undefined;
    }, Boolean);
    assert.deepEqual(prompted.request.params, {
      sessionId: 'fixture-session-1',
      prompt: [{ type: 'text', text: prompt }],
    });
    await until(() => exited(prompted.started.pid));
    assert.equal(existsSync(prompted.started.cwd), false);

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
    rmSync(releaseMarker, { force: true });
    page.close();
  }
});
