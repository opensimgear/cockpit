// Real HTTP observation clients used by the Windows Raw Input fixture.
import assert from 'node:assert/strict';
import {randomUUID} from 'node:crypto';

export function readMcpEvents(response) {
  const reader = response.body.getReader();
  const decoder = new TextDecoder();
  let buffer = '';
  return {
    async next(predicate, allowEnd = false) {
      for (;;) {
        const newline = buffer.indexOf('\n');
        if (newline < 0) {
          const {value, done} = await reader.read();
          if (done && allowEnd) return null;
          assert.equal(done, false, 'MCP stream ended before the expected frame');
          buffer += decoder.decode(value, {stream:true});
          continue;
        }
        const line = buffer.slice(0, newline);
        buffer = buffer.slice(newline + 1);
        if (!line.startsWith('data:')) continue;
        const event = JSON.parse(line.slice(5));
        assert.ok(!event.error, JSON.stringify(event.error));
        if (predicate(event)) return event;
      }
    },
    close: () => reader.cancel(),
  };
}

export async function mcpVjoyObservation(page, owner, {nodeId = 'fixture-vjoy', capturePhysical = true,
  streamTimeoutMs = 30000} = {}) {
  const invoke = (command, args = {}) => page.evaluate(
    `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)},${JSON.stringify(args)})`,
  );
  const initial = await invoke('mcp_settings_get');
  const physicalSources = () => page.evaluate(`(async()=>{
    const {gatewayRequest}=await import('/src/lib/gateway.ts');
    const {controllers}=await gatewayRequest({command:'controller_list',offset:0,limit:32});
    return controllers.sources.filter(source=>source.online&&source.baselineReady&&source.vendorId!==0x1234);
  })()`);
  const settings = async enabled => {
    const current = await invoke('mcp_settings_get');
    return invoke('mcp_settings_update', {settings:{enabled, port:initial.port, expectedSettingsRevision:current.settingsRevision}});
  };
  const abort = new AbortController();
  const streams = [];
  let credential;
  const close = async () => {
    abort.abort();
    await Promise.allSettled(streams.map(stream => stream.close()));
    try {
      if (credential) {
        const current = await invoke('mcp_settings_get');
        await invoke('mcp_credential_revoke', {id:credential.credential.id, expectedSettingsRevision:current.settingsRevision});
      }
    } finally {
      await settings(initial.enabled);
    }
  };
  try {
    credential = await invoke('mcp_credential_create', {
      name:'Temporary slow-reader fixture', scope:'write', expectedSettingsRevision:initial.settingsRevision,
    });
    const {endpoint} = await settings(true);
    const version = '2026-07-28';
    const post = (method, params) => fetch(endpoint, {
      method:'POST',
      signal:AbortSignal.any([abort.signal, AbortSignal.timeout(
        method === 'subscriptions/listen' ? streamTimeoutMs : 30000)]),
      headers:{
        Authorization:`Bearer ${credential.token}`,
        Accept:'application/json, text/event-stream',
        'Content-Type':'application/json',
        'MCP-Protocol-Version':version,
        'Mcp-Method':method,
        ...(params.name ? {'Mcp-Name':params.name} : {}),
      },
      body:JSON.stringify({jsonrpc:'2.0', id:randomUUID(), method, params:{...params, _meta:{
        'io.modelcontextprotocol/protocolVersion':version,
        'io.modelcontextprotocol/clientInfo':{name:'Cockpit Raw Input isolation fixture',version:'1'},
        'io.modelcontextprotocol/clientCapabilities':{},
      }}}),
    });
    const topic = await page.evaluate(`import('/src/lib/profile-samples/models.ts').then(
      ({profileNodeSamplesTopic}) => profileNodeSamplesTopic(${JSON.stringify(owner)},${JSON.stringify(nodeId)}))`);
    const uri = 'cockpit://observations/' + topic;
    const sampleFrame = event => event.params?._meta?.['opensimgear.com/observation'];
    const subscribe = async () => {
      const response = await post('subscriptions/listen', {notifications:{resourceSubscriptions:[uri]}});
      assert.equal(response.status, 200);
      assert.match(response.headers.get('content-type'), /text\/event-stream/);
      const stream = readMcpEvents(response);
      streams.push(stream);
      await stream.next(event => event.method === 'notifications/subscriptions/acknowledged');
      await stream.next(event => event.params?.uri === uri && sampleFrame(event)?.kind === 'snapshot');
      return stream;
    };
    let slow, slowPausedAt, slowRotations=0;
    const openSlow=async()=>{
      slow=await subscribe(); // Keep the response open with no further reads until Stop.
      slowPausedAt=performance.now();
    };
    await openSlow();
    const captureBefore = capturePhysical
      ? (await physicalSources()).sort((a,b) => b.controlCount-a.controlCount)[0]
      : undefined;
    const fast = await subscribe();
    const retired = event => event.params?.uri === uri && sampleFrame(event)?.kind === 'loss';
    let fastRetirement, fastUpdates = 0;
    const matches = (port, {portId, value}) => port.endpoint.portId === portId && port.sample.value?.value === value;
    async function samplePorts(expected) {
      const event = await fast.next(event => {
        const ports = sampleFrame(event)?.payload?.ports;
        return event.params?.uri === uri && expected.every(sample => ports?.some(port => matches(port, sample)));
      });
      const {kind, topic, generation, revision} = sampleFrame(event);
      return expected.map(sample => ({...sample, kind, topic, generation, revision}));
    }
    return {
      async sample(value, portId = 'button-1') {
        const [sample] = await samplePorts([{value, portId}]);
        return sample;
      },
      samplePorts,
      async refreshSlow(){
        await slow.close();
        await openSlow();
        slowRotations++;
      },
      drainFast() {
        fastRetirement = fast.next(event => {
          if (retired(event)) return true;
          if (event.params?.uri === uri && sampleFrame(event)) fastUpdates++;
          return false;
        });
        void fastRetirement.catch(() => {});
      },
      fastUpdates: () => fastUpdates,
      async stop() {
        const startedAt = performance.now();
        const response = await post('tools/call', {name:'profile_stop', arguments:{operationId:randomUUID()}});
        assert.equal(response.status, 200);
        assert.equal((await response.json()).result.structuredContent.ok, true);
        const stopReplyMs = performance.now() - startedAt;
        await (fastRetirement ?? fast.next(retired));
        return stopReplyMs;
      },
      async resumeSlow({allowClosed = false} = {}) {
        const captureAfter = captureBefore && (await physicalSources()).find(source => source.id === captureBefore.id);
        const unreadMs = performance.now() - slowPausedAt;
        const retirement = await slow.next(retired, allowClosed);
        return {unreadMs, retired:Boolean(retirement), slowRotations, captureBefore, captureAfter};
      },
      close,
    };
  } catch (error) {
    await close();
    throw error;
  }
}
