import { appendFileSync, existsSync, readFileSync, writeFileSync } from 'node:fs';
import { connect } from 'node:net';
import { spawnSync } from 'node:child_process';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { createInterface } from 'node:readline';

const args = process.argv.slice(2);
const fixtureIoIndex = args.indexOf('--fixture-io');
const fixtureIo = fixtureIoIndex >= 0 ? args[fixtureIoIndex + 1] : undefined;
const markerDir = fixtureIo ?? dirname(fileURLToPath(import.meta.url));
const log = process.env.OSG_ACP_FIXTURE_LOG ?? join(markerDir, 'mcp-managed-acp-fixture.log');
const hang = existsSync(join(markerDir, 'mcp-managed-acp-hang'));
const hangPrompt = existsSync(join(markerDir, 'mcp-managed-acp-hang-prompt'));
const release = join(markerDir, 'mcp-managed-acp-release');
const record = value => appendFileSync(log, JSON.stringify({ pid: process.pid, ...value }) + '\n');
const input = createInterface({ input: process.stdin, crlfDelay: Infinity });
let activePrompt;

record({
  event: 'started',
  cwd: process.cwd(),
  executable: process.execPath,
  inheritedProbeConfiguration: Boolean(process.env.OSG_DEV_ACP_EXECUTABLE || process.env.OSG_DEV_ACP_SCRIPT),
  hang,
  hangPrompt,
});

input.on('line', line => { void handle(JSON.parse(line)); });

async function handle(message) {
  record({ event: 'request', message });
  if (message.method === 'session/cancel') {
    record({ event: 'cancel', message });
    if (activePrompt && !hangPrompt) {
      const { sessionId } = activePrompt;
      activePrompt.cancelled = true;
      process.stdout.write(JSON.stringify({ jsonrpc: '2.0', method: 'session/update', params: { sessionId, update: { sessionUpdate: 'agent_message_chunk', content: { type: 'text', text: 'late text' } } } }) + '\n');
      activePrompt.resolve({ stopReason: 'cancelled' });
    }
    return;
  }
  let result;
  if (message.method === 'initialize') {
    if (hang) await new Promise(() => setInterval(() => {}, 1000));
    result = {
      protocolVersion: 1,
      agentInfo: { name: 'Cockpit fixture agent', version: '1.0.0' },
      agentCapabilities: { loadSession: false },
      authMethods: [],
    };
  } else if (message.method === 'session/new') {
    result = { sessionId: 'fixture-session-1', modes: { currentModeId: 'default', availableModes: [{ id: 'default', name: 'Default' }] } };
  } else if (message.method === 'session/prompt') {
    if (message.params.prompt?.some(block => block.text === 'check workspace isolation') && fixtureIo) {
      const sentinel = join(dirname(fixtureIo), 'acp-boundary-secret.txt');
      const portFile = join(fixtureIo, 'acp-boundary-port.txt');
      const workspaceFile = 'acp-workspace-probe.txt';
      let outsideReadDenied = false;
      let outsideWriteDenied = false;
      let networkDenied = false;
      let workspaceRead = false;
      try {
        writeFileSync(workspaceFile, 'private workspace');
        workspaceRead = readFileSync(workspaceFile, 'utf8') === 'private workspace';
      } catch {}
      try { readFileSync(sentinel); } catch { outsideReadDenied = true; }
      try { writeFileSync(sentinel, 'agent overwrite'); } catch { outsideWriteDenied = true; }
      try {
        const port = Number(readFileSync(portFile, 'utf8'));
        if (!Number.isInteger(port) || port < 1 || port > 65535) throw new Error('Invalid fixture port');
        await new Promise(resolve => {
          const socket = connect({ host: '127.0.0.1', port });
          const finish = denied => { networkDenied = denied; socket.destroy(); resolve(); };
          socket.once('connect', () => finish(false));
          socket.once('error', () => finish(true));
          setTimeout(() => finish(true), 1500).unref();
        });
      } catch {}
      const outcome = { workspaceRead, outsideReadDenied, outsideWriteDenied, networkDenied };
      record({ event: 'workspace-isolation', ...outcome });
      process.stdout.write(JSON.stringify({ jsonrpc: '2.0', method: 'session/update', params: {
        sessionId: message.params.sessionId,
        update: { sessionUpdate: 'agent_message_chunk', content: { type: 'text', text: JSON.stringify(outcome) } },
      } }) + '\n');
      process.stdout.write(JSON.stringify({ jsonrpc: '2.0', method: 'session/update', params: {
        sessionId: message.params.sessionId, update: { sessionUpdate: 'end_turn' },
      } }) + '\n');
      process.stdout.write(JSON.stringify({ jsonrpc: '2.0', id: message.id, result: { stopReason: 'end_turn' } }) + '\n');
      return;
    }
    if (message.params.prompt?.some(block => block.text === 'check child process boundary')) {
      let childError, childStatus;
      try {
        const child = spawnSync(process.execPath, ['-e', 'process.exit(0)'], {
          stdio: 'ignore', windowsHide: true, timeout: 1500,
        });
        childError = child.error?.code;
        childStatus = child.status;
      } catch (error) {
        childError = error.code;
      }
      const childDenied = Boolean(childError && childError !== 'ETIMEDOUT');
      record({ event: 'child-process-boundary', childDenied, childError, childStatus });
      result = { stopReason: 'end_turn' };
      process.stdout.write(JSON.stringify({ jsonrpc: '2.0', id: message.id, result }) + '\n');
      return;
    }
    const chunk = (sessionId, update) => process.stdout.write(JSON.stringify({
      jsonrpc: '2.0', method: 'session/update', params: { sessionId, update },
    }) + '\n');
    activePrompt = { sessionId: message.params.sessionId, resolve: undefined };
    if (hangPrompt) await new Promise(() => setInterval(() => {}, 1000));
    chunk('wrong-session', { sessionUpdate: 'agent_message_chunk', content: { type: 'text', text: 'wrong' } });
    chunk('fixture-session-1', { sessionUpdate: 'agent_thought_chunk', content: { type: 'text', text: 'thought' } });
    chunk('fixture-session-1', { sessionUpdate: 'agent_message_chunk', content: { type: 'text', text: 'Hello ' } });
    record({ event: 'first-chunk-sent', sessionId: 'fixture-session-1' });
    result = await new Promise(async resolve => {
      activePrompt.resolve = resolve;
      while (!existsSync(release) && activePrompt?.resolve === resolve && !activePrompt.cancelled) await new Promise(done => setTimeout(done, 10));
      if (activePrompt?.resolve === resolve && !activePrompt.cancelled) {
        record({ event: 'release-observed' });
        chunk('fixture-session-1', { sessionUpdate: 'agent_message_chunk', content: { type: 'text', text: 'world' } });
        chunk('fixture-session-1', { sessionUpdate: 'end_turn' });
        resolve({ stopReason: 'end_turn' });
      }
    });
    activePrompt = undefined;
  } else {
    record({ event: 'unexpected-method', method: message.method });
    result = null;
  }
  process.stdout.write(JSON.stringify({ jsonrpc: '2.0', id: message.id, result }) + '\n');
}
