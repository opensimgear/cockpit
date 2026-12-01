import assert from 'node:assert/strict';
import { existsSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { connect, createServer } from 'node:net';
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
  const hangPromptMarker = join(dirname(log), 'mcp-managed-acp-hang-prompt');
  const releaseMarker = join(dirname(log), 'mcp-managed-acp-release');
  rmSync(releaseMarker, { force: true });
  const page = await nativePage();
  try {
    await until(() => page.evaluate("Boolean(window.__TAURI_INTERNALS__?.invoke)"));
    const probe = () => page.evaluate("window.__TAURI_INTERNALS__.invoke('mcp_managed_acp_probe')");
    const stop = requestId => page.evaluate(`window.__TAURI_INTERNALS__.invoke('mcp_managed_acp_stop', ${JSON.stringify({ requestId })})`);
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
    rmSync(releaseMarker);

    if (process.platform === 'win32') {
      const boundaryPrompt = 'check child process boundary';
      const boundaryResult = await page.evaluate(`window.__TAURI_INTERNALS__.invoke('mcp_managed_acp_probe', {prompt:${JSON.stringify(boundaryPrompt)}})`);
      assert.deepEqual(boundaryResult.answer, { text: '', stopReason: 'end_turn' });
      const boundary = await until(() => {
        const observed = records(log);
        const outcome = observed.find(record => record.event === 'child-process-boundary');
        const started = outcome && observed.find(record => record.pid === outcome.pid && record.event === 'started');
        return started && { outcome, started };
      }, Boolean);
      assert.equal(boundary.outcome.childDenied, true,
        'The Windows job process limit must deny a managed agent from launching a child process.');
      await until(() => exited(boundary.started.pid));
      assert.equal(existsSync(boundary.started.cwd), false);

      const observationDir = dirname(log);
      const sentinel = join(dirname(observationDir), 'acp-boundary-secret.txt');
      const portFile = join(observationDir, 'acp-boundary-port.txt');
      const sentinelContents = 'host-only sentinel';
      let acceptedConnections = 0;
      const broker = createServer(socket => { acceptedConnections++; socket.destroy(); });
      writeFileSync(sentinel, sentinelContents);
      try {
        await new Promise((resolve, reject) => {
          broker.once('error', reject);
          broker.listen(0, '127.0.0.1', resolve);
        });
        const port = broker.address().port;
        await new Promise((resolve, reject) => {
          const socket = connect({ host: '127.0.0.1', port });
          socket.once('error', reject);
          socket.once('close', resolve);
        });
        assert.equal(acceptedConnections, 1, 'The fixture broker must accept a host connection.');
        writeFileSync(portFile, String(port));
        const isolationPrompt = 'check workspace isolation';
        const isolationResult = await page.evaluate(`window.__TAURI_INTERNALS__.invoke('mcp_managed_acp_probe', {prompt:${JSON.stringify(isolationPrompt)}})`);
        assert.deepEqual(JSON.parse(isolationResult.answer.text), {
          workspaceRead: true,
          outsideReadDenied: true,
          outsideWriteDenied: true,
          networkDenied: true,
        });
        const isolation = await until(() => records(log).find(record => record.event === 'workspace-isolation'));
        const isolated = await until(() => records(log).find(record => record.pid === isolation.pid && record.event === 'started'));
        await until(() => exited(isolated.pid));
        assert.equal(existsSync(isolated.cwd), false);
        assert.equal(readFileSync(sentinel, 'utf8'), sentinelContents, 'The fixture must not change the host sentinel.');
        assert.equal(acceptedConnections, 1, 'The AppContainer agent must not connect to the loopback broker.');
      } finally {
        rmSync(sentinel, { force: true });
        rmSync(portFile, { force: true });
        await new Promise(resolve => broker.close(resolve));
      }
    }

    const requestId = '7db394f9-b08e-41c9-92ec-d4564ca35563';
    await page.evaluate(`(async()=>{
      const {Channel}=await import('/node_modules/@tauri-apps/api/core.js');
      window.__cancelChunks=[];
      const onText=new Channel(value=>window.__cancelChunks.push(value));
      window.__cancelPrompt=window.__TAURI_INTERNALS__.invoke('mcp_managed_acp_probe', {prompt:'cancel this',requestId:${JSON.stringify(requestId)},onText});
    })()`);
    const canceling = await until(() => {
      const observed = records(log);
      const started = observed.filter(record => record.event === 'started').at(-1);
      const promptRequest = observed.find(record => record.pid === started?.pid && record.event === 'request'
        && record.message.method === 'session/prompt' && record.message.params.prompt[0]?.text === 'cancel this');
      return started && promptRequest && started.pid !== prompted.started.pid ? started : undefined;
    }, Boolean);
    await until(() => page.evaluate('window.__cancelChunks.length === 1'));
    assert.equal(await stop('00000000-0000-4000-8000-000000000000'), false);
    assert.equal(await stop(requestId), true);
    const cancelled = await page.evaluate('window.__cancelPrompt');
    assert.deepEqual(cancelled, { protocolVersion: 1, agentName: 'Cockpit fixture agent', answer: { text: 'Hello ', stopReason: 'cancelled' } });
    await new Promise(resolve => setTimeout(resolve, 100));
    assert.deepEqual(await page.evaluate('window.__cancelChunks'), ['Hello '], 'Late text after cancellation must be filtered.');
    assert.equal(await stop(requestId), false);
    const cancelRecord = await until(() => records(log).find(record => record.pid === canceling.pid && record.event === 'cancel'));
    assert.equal(cancelRecord.message.id, undefined, 'session/cancel must be a notification without a JSON-RPC id.');
    assert.deepEqual(cancelRecord.message.params, { sessionId: 'fixture-session-1' });
    await until(() => exited(canceling.pid));
    assert.equal(existsSync(canceling.cwd), false);

    writeFileSync(hangPromptMarker, '');
    const hungRequestId = '2a0a9ba6-6d10-44e1-a999-956e0d1db7fe';
    await page.evaluate(`(async()=>{
      const {Channel}=await import('/node_modules/@tauri-apps/api/core.js');
      const onText=new Channel(()=>{});
      window.__hungPrompt=window.__TAURI_INTERNALS__.invoke('mcp_managed_acp_probe', {prompt:'hang until stopped',requestId:${JSON.stringify(hungRequestId)},onText});
    })()`);
    const hungPrompt = await until(() => records(log).find(record => record.event === 'started' && record.hangPrompt));
    await until(() => records(log).some(record => record.pid === hungPrompt.pid && record.event === 'request' && record.message.method === 'session/prompt'));
    const stoppedAt = Date.now();
    assert.equal(await stop(hungRequestId), true);
    const hungResult = await page.evaluate('window.__hungPrompt');
    assert.deepEqual(hungResult.answer, { text: '', stopReason: 'cancelled' });
    await until(() => exited(hungPrompt.pid), Boolean, 3000);
    assert.ok(Date.now() - stoppedAt <= 3000, 'A non-cooperative agent must be killed and reaped promptly.');
    assert.equal(records(log).filter(record => record.pid === hungPrompt.pid && record.event === 'cancel').length, 1);
    assert.equal(existsSync(hungPrompt.cwd), false);
    rmSync(hangPromptMarker);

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
    rmSync(hangPromptMarker, { force: true });
    rmSync(releaseMarker, { force: true });
    page.close();
  }
});
