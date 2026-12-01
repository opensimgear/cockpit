import assert from 'node:assert/strict';
import {createHash, randomUUID} from 'node:crypto';
import {createServer} from 'node:net';
import test from 'node:test';
import {Client} from '@modelcontextprotocol/sdk/client/index.js';
import {StreamableHTTPClientTransport} from '@modelcontextprotocol/sdk/client/streamableHttp.js';
import {nativePage, until} from '../../scripts/reactive/cdp.mjs';
import {compileWidget, createToggleSource} from '../../packages/widget-compiler/src/index.ts';
import {compilePanelDraft, newCompiledDraft} from '../../src/lib/compiled-companion-library.ts';

async function unusedPort() {
  const server = createServer();
  await new Promise((resolve,reject) => server.once('error',reject).listen(0,'127.0.0.1',resolve));
  const {port} = server.address();
  await new Promise(resolve => server.close(resolve));
  return port;
}

test('native MCP compiles browser widgets and panels into private immutable artifacts', {
  skip: process.env.OSG_MCP_DESIGNER_COMPILER_NATIVE !== '1', timeout: 60_000,
}, async () => {
  const page = await nativePage();
  const invoke = (name,args = {}) => page.evaluate(
    `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(name)},${JSON.stringify(args)})`,
  );
  const settings = () => invoke('mcp_settings_get');
  const configure = async (enabled,port) => invoke('mcp_settings_update', {settings:{
    enabled,port,expectedSettingsRevision:(await settings()).settingsRevision,
  }});
  const credentials = [], clients = [];
  let initial;
  const connect = async (endpoint,scope) => {
    const record = await invoke('mcp_credential_create', {
      name:`Designer compiler ${scope} fixture`,scope,expectedSettingsRevision:(await settings()).settingsRevision,
    });
    credentials.push(record.credential.id);
    const client = new Client({name:`Designer compiler ${scope} fixture`,version:'1'});
    clients.push(client);
    await client.connect(new StreamableHTTPClientTransport(new URL(endpoint), {
      requestInit:{headers:{Authorization:`Bearer ${record.token}`}},reconnectionOptions:{maxRetries:0},
    }));
    return client;
  };
  const call = async (client,name,args) => (await client.callTool({name,arguments:args})).structuredContent;
  try {
    await until(() => page.evaluate('typeof window.__TAURI_INTERNALS__?.invoke === "function"'));
    initial = await settings();
    assert.equal(initial.enabled,false,'Use an isolated dev Cockpit instance');
    const {endpoint} = await configure(true,await unusedPort());
    const writer = await connect(endpoint,'write'), reader = await connect(endpoint,'read');
    const tools = (await writer.listTools()).tools;
    assert.ok(tools.some(tool => tool.name === 'designer_compile_start'),'MCP exposes the shared designer compiler');
    await assert.rejects(() => invoke('designer_compiler_take'),/not allowed|cannot operate/i);
    const target = {kind:'browser',motion:false,audio:false};
    const source = createToggleSource();
    const request = {operationId:randomUUID(),input:{kind:'widget',source,parameters:{},width:24,height:24},target};
    await assert.rejects(() => call(reader,'designer_compile_start',request),/does not permit changes/i);
    const submit = async arguments_ => {
      const start = await call(writer,'designer_compile_start',arguments_);
      assert.equal(start.ok,true,JSON.stringify(start));
      const {compileId} = start.data;
      assert.equal((await call(writer,'designer_compile_start',arguments_)).data.compileId,compileId);
      assert.equal((await call(reader,'designer_compile_status',{compileId})).ok,false);
      const status = await until(() => call(writer,'designer_compile_status',{compileId}),
        current => ['completed','failed','cancelled'].includes(current?.data?.state), 30_000);
      assert.equal(status.data.state,'completed',JSON.stringify(status));
      const {artifactId,artifactHash,byteLength} = status.data.result;
      assert.match(artifactHash,/^sha256:[a-f0-9]{64}$/);
      const chunks = [];
      let offset = 0;
      do {
        const chunk = await call(writer,'designer_compiled_read',{artifactId,expectedHash:artifactHash,offset});
        assert.equal(chunk.ok,true,JSON.stringify(chunk));
        const bytes = Buffer.from(chunk.data.base64,'base64');
        assert.ok(bytes.length <= 48 * 1024);
        chunks.push(bytes);
        offset = chunk.data.nextOffset;
      } while (offset !== null);
      const artifact = Buffer.concat(chunks);
      assert.equal(artifact.length,byteLength);
      assert.equal('sha256:'+createHash('sha256').update(artifact).digest('hex'),artifactHash);
      assert.equal((await call(reader,'designer_compiled_read',{artifactId,expectedHash:artifactHash,offset:0})).ok,false);
      return {artifact:JSON.parse(artifact.toString('utf8')),compileId,artifactId,artifactHash};
    };
    const before = await call(writer,'designer_workspace_read',{});
    const widgetResult = await submit(request);
    const widget = widgetResult.artifact;
    assert.ok(widget.artifact?.frames?.length > 0);
    assert.deepEqual(widget,await compileWidget(source,{width:24,height:24,motion:false,audio:false}));
    const draft = newCompiledDraft('Compiler fixture',320,320);
    draft.widgets.push({id:'toggle',sourceId:source.id,pageId:draft.pages[0].id,label:'Toggle',
      parameters:{},bounds:{x:.125,y:.125,width:.125,height:.125}});
    const input = {kind:'panel',draft,sources:[source]};
    const inputBytes = Buffer.from(JSON.stringify(input));
    const upload = await call(writer,'designer_compile_upload_begin',{operationId:randomUUID(),
      byteLength:inputBytes.length,expectedHash:'sha256:'+createHash('sha256').update(inputBytes).digest('hex')});
    assert.equal(upload.ok,true,JSON.stringify(upload));
    const chunk = {uploadId:upload.data.uploadId,offset:0,base64:inputBytes.toString('base64')};
    assert.equal((await call(reader,'designer_compile_status',{compileId:widgetResult.compileId})).ok,false);
    assert.equal((await call(writer,'designer_compile_upload_chunk',chunk)).data.complete,true);
    assert.equal((await call(writer,'designer_compile_upload_chunk',chunk)).data.offset,inputBytes.length);
    const panel = await submit({operationId:randomUUID(),input:{kind:'uploaded',uploadId:chunk.uploadId},target});
    assert.deepEqual(panel.artifact,await compilePanelDraft(draft,[source],{motion:false,audio:false}));
    const noCancel = await call(writer,'designer_compile_cancel',{operationId:randomUUID(),compileId:panel.compileId});
    assert.equal(noCancel.data.state,'already-terminal');
    const longDraft = structuredClone(draft);
    longDraft.widgets = Array.from({length:24},(_,index) => ({
      ...draft.widgets[0],id:`cancel-${index}`,bounds:{x:0,y:0,width:.125+index*.005,height:.125},
    }));
    const pending = await call(writer,'designer_compile_start',{operationId:randomUUID(),
      input:{kind:'panel',draft:longDraft,sources:[source]},target});
    assert.equal(pending.ok,true,JSON.stringify(pending));
    const ids = {compileId:pending.data.compileId};
    assert.equal((await call(writer,'designer_compile_cancel',{operationId:randomUUID(),...ids})).data.state,'cancelled');
    const cancelled = await call(writer,'designer_compile_status',ids);
    assert.equal(cancelled.data.state,'cancelled');
    assert.equal(cancelled.data.result,undefined);
    assert.deepEqual(await call(writer,'designer_workspace_read',{}),before);
    console.log(JSON.stringify({widgetCompiled:true,panelUploadedAndCompiled:true,artifactHashVerified:true,
      ownershipVerified:true,exactReplayVerified:true,cancelledWithoutArtifact:true,workspaceUnchanged:true}));
  } finally {
    await Promise.allSettled(clients.map(client => client.close()));
    try {
      for (const id of credentials) {
        await invoke('mcp_credential_revoke',{id,expectedSettingsRevision:(await settings()).settingsRevision});
      }
      if (initial && (await settings()).enabled) await configure(false,initial.port);
    } finally { page.close(); }
  }
});
