import { appendFileSync, existsSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { createInterface } from 'node:readline';

const log = join(dirname(fileURLToPath(import.meta.url)), 'mcp-managed-acp-fixture.log');
const hang = existsSync(join(dirname(log), 'mcp-managed-acp-hang'));
const release = join(dirname(log), 'mcp-managed-acp-release');
const record = value => appendFileSync(log, JSON.stringify(value) + '\n');
const input = createInterface({ input: process.stdin, crlfDelay: Infinity });

record({
  event: 'started',
  pid: process.pid,
  cwd: process.cwd(),
  executable: process.execPath,
  inheritedProbeConfiguration: Boolean(process.env.OSG_DEV_ACP_EXECUTABLE || process.env.OSG_DEV_ACP_SCRIPT),
  hang,
});

for await (const line of input) {
  const message = JSON.parse(line);
  record({ event: 'request', message });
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
    const chunk = (sessionId, update) => process.stdout.write(JSON.stringify({
      jsonrpc: '2.0', method: 'session/update', params: { sessionId, update },
    }) + '\n');
    chunk('wrong-session', { sessionUpdate: 'agent_message_chunk', content: { type: 'text', text: 'wrong' } });
    chunk('fixture-session-1', { sessionUpdate: 'agent_thought_chunk', content: { type: 'text', text: 'thought' } });
    chunk('fixture-session-1', { sessionUpdate: 'agent_message_chunk', content: { type: 'text', text: 'Hello ' } });
    record({ event: 'first-chunk-sent', sessionId: 'fixture-session-1' });
    while (!existsSync(release)) await new Promise(resolve => setTimeout(resolve, 10));
    record({ event: 'release-observed' });
    chunk('fixture-session-1', { sessionUpdate: 'agent_message_chunk', content: { type: 'text', text: 'world' } });
    chunk('fixture-session-1', { sessionUpdate: 'end_turn' });
    result = { stopReason: 'end_turn' };
  } else {
    record({ event: 'unexpected-method', method: message.method });
    result = null;
  }
  process.stdout.write(JSON.stringify({ jsonrpc: '2.0', id: message.id, result }) + '\n');
}
