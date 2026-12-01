import { appendFileSync, existsSync } from 'node:fs';
import { spawnSync } from 'node:child_process';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { createInterface } from 'node:readline';

const log = join(dirname(fileURLToPath(import.meta.url)), 'mcp-managed-acp-fixture.log');
const hang = existsSync(join(dirname(log), 'mcp-managed-acp-hang'));
const hangPrompt = existsSync(join(dirname(log), 'mcp-managed-acp-hang-prompt'));
const release = join(dirname(log), 'mcp-managed-acp-release');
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
