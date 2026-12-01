import assert from 'node:assert/strict';
import {randomUUID} from 'node:crypto';
import {mkdir, writeFile} from 'node:fs/promises';
import {createServer} from 'node:net';
import {dirname,join} from 'node:path';
import test from 'node:test';
import {Client} from '@modelcontextprotocol/sdk/client/index.js';
import {StreamableHTTPClientTransport} from '@modelcontextprotocol/sdk/client/streamableHttp.js';
import {nativePage, until} from '../../scripts/reactive/cdp.mjs';

async function freePort() {
  const server = createServer();
  await new Promise((resolve,reject) => server.once('error',reject).listen(0,'127.0.0.1',resolve));
  const {port} = server.address();
  await new Promise(resolve => server.close(resolve));
  return port;
}

test('running Cockpit reviews a fixed installed driver utility and fences its desktop approval', {
  skip:process.env.OSG_MCP_DRIVER_UTILITY_NATIVE !== '1' || process.platform !== 'win32', timeout:60_000,
}, async () => {
  const root = process.env.OSG_MCP_DRIVER_UTILITY_FIXTURE;
  assert.ok(root && root === process.env.ProgramW6432,'Use the isolated fixture Program Files directory');
  assert.equal(root,join(dirname(process.env.OSG_DCS_BIOS_CONFIG),'driver-utility-program-files'));
  const utility = join(root,'vJoy','x64','vJoyConf.exe');
  const page = await nativePage();
  const invoke = (command,args = {}) => page.evaluate(
    `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)},${JSON.stringify(args)})`,
  );
  const settings = () => invoke('mcp_settings_get');
  const configure = async (enabled,port) => invoke('mcp_settings_update', {settings:{
    enabled,port,expectedSettingsRevision:(await settings()).settingsRevision,
  }});
  const credentials = [], clients = [];
  let initial;
  const connect = async (endpoint,scope) => {
    const record = await invoke('mcp_credential_create', {
      name:`Driver utility ${scope} fixture`,scope,expectedSettingsRevision:(await settings()).settingsRevision,
    });
    credentials.push(record.credential.id);
    const client = new Client({name:`Driver utility ${scope} fixture`,version:'1'});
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
    const {endpoint} = await configure(true,await freePort());
    const reader = await connect(endpoint,'read');
    const writer = await connect(endpoint,'write');
    const tools = (await reader.listTools()).tools;
    assert.ok(tools.some(tool => tool.name === 'optional_dependencies_list'),
      'Read credentials can discover the optional driver installer review');
    const listing = await call(reader,'optional_dependencies_list',{});
    assert.equal(listing.data?.supported,true,JSON.stringify(listing));
    assert.match(listing.data.expectedSystemRevision,/^sha256:[a-f0-9]{64}$/);
    assert.equal(listing.data.expectedActiveOwner,null);
    const manual = await invoke('optional_dependencies');
    assert.deepEqual(listing.data.dependencies.map(({id,name,version,size,sha256}) => ({id,name,version,size,sha256})),
      manual.dependencies.map(({id,name,version,size,sha256}) => ({id,name,version,size,sha256})));
    const inventory = await call(reader,'system_inventory',{refresh:true,limit:1});
    assert.equal(inventory.ok,true,JSON.stringify(inventory));
    for (const entry of listing.data.dependencies) {
      assert.match(entry.expectedManifestHash,/^sha256:[a-f0-9]{64}$/);
      const observed = inventory.data.drivers[entry.id];
      assert.deepEqual([entry.installed,entry.installedVersion,entry.inspectionError],
        [observed.installed,observed.version,observed.error]);
      assert.ok(!('filename' in entry) && !('url' in entry));
    }
    assert.deepEqual((await call(reader,'optional_dependencies_list',{})).data,listing.data);
    const invalid = await call(reader,'optional_dependencies_list',{path:'untrusted.exe'});
    assert.equal(invalid.error.code,'invalid_arguments',JSON.stringify(invalid));
    assert.ok(tools.some(tool => tool.name === 'optional_driver_utility_preview'));
    assert.ok(!tools.some(tool => tool.name === 'optional_driver_utility_open'));
    const preview = async id => call(reader,'optional_driver_utility_preview',{id});
    assert.equal((await preview('hidhide')).data?.eligible,false);
    assert.equal((await preview('vjoy')).data?.eligible,false);
    await mkdir(join(root,'vJoy','x64'),{recursive:true});
    await writeFile(utility,'inert fixture: never launch',{flag:'wx'});
    const installed = await preview('vjoy');
    assert.equal(installed.data?.eligible,true,JSON.stringify(installed));
    assert.match(installed.data.expectedUtilityHash,/^sha256:[a-f0-9]{64}$/);
    const args = evidence => ({id:'vjoy',expectedUtilityHash:evidence.expectedUtilityHash,
      expectedActiveOwner:evidence.expectedActiveOwner,operationId:randomUUID()});
    const pending = args(installed.data);
    await assert.rejects(() => call(reader,'optional_driver_utility_open',pending),/does not permit changes/i);
    const approve = async (proposal,approved) => {
      assert.equal(proposal.data?.state,'awaiting-approval',JSON.stringify(proposal));
      const review = await until(() => invoke('mcp_approval_review'),
        current => current?.proposalId === proposal.data.proposalId);
      await invoke('mcp_approval_respond',{proposalId:review.proposalId,approved,password:null});
    };
    const status = command => until(() => call(writer,'operation_status',{operationId:command.operationId}),
      current => !['awaiting-approval','executing'].includes(current?.data?.state));
    const waiting = await call(writer,'optional_driver_utility_open',pending);
    await writeFile(utility,'inert replacement: never launch');
    await approve(waiting,true);
    assert.equal((await status(pending)).data.state,'stale');
    const replacement = await preview('vjoy');
    assert.notEqual(replacement.data.expectedUtilityHash,installed.data.expectedUtilityHash);
    const denied = args(replacement.data);
    await approve(await call(writer,'optional_driver_utility_open',denied),false);
    assert.equal((await status(denied)).data.state,'rejected');
    console.log(JSON.stringify({installerReviewVerified:true,driverUtilityReviewVerified:true,
      writeScopeVerified:true,replacementFenced:true,denialVerified:true}));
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
