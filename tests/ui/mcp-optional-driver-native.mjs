import assert from 'node:assert/strict';
import {randomUUID} from 'node:crypto';
import {access, mkdir, readFile, writeFile} from 'node:fs/promises';
import {createServer} from 'node:net';
import {basename,dirname,join} from 'node:path';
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

// The installer fixture requires a copied executable in its own resource directory.
// Restart mode reuses that directory and its SQLite namespace after the first run exits.
test('running Cockpit reviews driver utilities and retains approved installer jobs', {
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
    const savedReceipt = join(dirname(root),'installer-receipt.json');
    if (process.env.OSG_MCP_INSTALLER_RESTART_READ === '1') {
      assert.equal(process.env.OSG_MCP_INSTALLER_PREFLIGHT_FIXTURE,'1');
      const {jobId,message} = JSON.parse(await readFile(savedReceipt,'utf8'));
      const retained = await call(reader,'optional_dependency_job',{jobId});
      assert.equal(retained.data?.phase,'failed',JSON.stringify(retained));
      assert.equal(retained.data.jobId,jobId);
      assert.equal(retained.data.message,message);
      assert.ok(retained.data.inspection);
      console.log(JSON.stringify({retainedJobAfterCockpitRestart:true}));
      return;
    }
    const writer = await connect(endpoint,'write');
    const tools = (await reader.listTools()).tools;
    assert.ok(tools.some(tool => tool.name === 'optional_dependencies_list'),
      'Read credentials can discover the optional driver installer review');
    assert.ok(tools.some(tool => tool.name === 'optional_dependency_job'),
      'Read credentials can inspect retained installer jobs');
    assert.ok(!tools.some(tool => tool.name === 'optional_dependency_install'));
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
    const packageEntry = listing.data.dependencies.find(entry => entry.id === 'vjoy');
    const installation = {id:packageEntry.id,expectedManifestHash:packageEntry.expectedManifestHash,
      expectedSystemRevision:listing.data.expectedSystemRevision,expectedActiveOwner:listing.data.expectedActiveOwner,
      operationId:randomUUID()};
    await assert.rejects(() => call(reader,'optional_dependency_install',installation),/does not permit changes/i);
    const staleInstall = await call(writer,'optional_dependency_install',{...installation,
      expectedManifestHash:`sha256:${'0'.repeat(64)}`});
    assert.equal(staleInstall.error.code,'revision_conflict',JSON.stringify(staleInstall));
    const request = await call(writer,'optional_dependency_install',installation);
    await approve(request,false);
    assert.equal((await status(installation)).data.state,'rejected');
    const jobUnknown = await call(reader,'optional_dependency_job',{jobId:randomUUID()});
    assert.equal(jobUnknown.ok,false,JSON.stringify(jobUnknown));
    if (process.env.OSG_MCP_INSTALLER_PREFLIGHT_FIXTURE === '1') {
      const fixture = dirname(process.env.OSG_DCS_BIOS_CONFIG);
      assert.match(basename(fixture),/^mcp-installer-review-[a-f0-9]{8}$/);
      await access(join(fixture,'osg-cockpit.exe'));
      const dependencyFolder = join(fixture,'dependencies');
      await mkdir(dependencyFolder);
      const filename = manual.dependencies.find(item => item.id === 'vjoy').filename;
      assert.equal(filename,basename(filename));
      await writeFile(join(dependencyFolder,filename),'inert package that must fail verification',{flag:'wx'});
      const approved = {...installation,operationId:randomUUID()};
      await approve(await call(writer,'optional_dependency_install',approved),true);
      const submitted = await status(approved);
      assert.equal(submitted.data.state,'completed',JSON.stringify(submitted));
      const jobId = submitted.data.result.data.jobId;
      assert.match(jobId,/^[a-f0-9-]{36}$/);
      const reconnected = await connect(endpoint,'read');
      const job = await until(() => call(reconnected,'optional_dependency_job',{jobId}),
        current => current.data?.phase === 'failed');
      assert.equal(job.data.package.id,'vjoy');
      assert.equal(job.data.exitCode,null);
      assert.match(job.data.message,/installer size is incorrect/i);
      assert.equal(job.data.inspection.installed,packageEntry.installed);
      assert.equal((await call(writer,'optional_dependency_install',approved)).data.jobId,jobId);
      const conflicting = await call(writer,'optional_dependency_install',{...approved,id:'hidhide'});
      assert.equal(conflicting.error.code,'operation_conflict');
      await writeFile(savedReceipt,JSON.stringify({jobId,message:job.data.message}),{flag:'wx'});
      console.log(JSON.stringify({inertPackageRejected:true,installerJobReadback:true,exactInstallerReplay:true}));
    }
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
