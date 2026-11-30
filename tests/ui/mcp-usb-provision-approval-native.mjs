import assert from 'node:assert/strict';
import {randomUUID} from 'node:crypto';
import {resolve} from 'node:path';
import test from 'node:test';
import {Client} from '@modelcontextprotocol/sdk/client/index.js';
import {StreamableHTTPClientTransport} from '@modelcontextprotocol/sdk/client/streamableHttp.js';
import {nativePage, until} from '../../scripts/reactive/cdp.mjs';

test('running Cockpit keeps USB provisioning credentials local', {
  skip: process.env.OSG_MCP_USB_PROVISION_APPROVAL !== '1', timeout: 60000,
}, async () => {
  assert.ok(process.env.OSG_SQLITE_DATABASE, 'Use an isolated native database.');
  const page = await nativePage();
  const invoke = (command,args={}) => page.evaluate(
    `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)},${JSON.stringify(args)})`,
  );
  const client = new Client({name:'USB provision approval acceptance',version:'1.0.0'});
  const call = async (name, args) => {
    const reply = await client.callTool({name,arguments:args});
    return reply.structuredContent ?? JSON.parse(reply.content.find(item=>item.type==='text').text);
  };
  try {
    await until(()=>page.evaluate("typeof window.__TAURI_INTERNALS__?.invoke === 'function'"));
    const database = await invoke('persistence_status');
    assert.equal(resolve(database.path).toLowerCase(),resolve(process.env.OSG_SQLITE_DATABASE).toLowerCase());
    const {settingsRevision} = await invoke('mcp_settings_get');
    const credential = await invoke('mcp_credential_create', {
      name:'USB provision approval acceptance',scope:'write',expectedSettingsRevision:settingsRevision,
    });
    const revisions = await invoke('mcp_settings_get');
    const settings = await invoke('mcp_settings_update',{settings:{
      enabled:true,port:revisions.port,expectedSettingsRevision:revisions.settingsRevision,
    }});
    await until(async ()=>(await invoke('mcp_settings_get')).running);
    await client.connect(new StreamableHTTPClientTransport(new URL(settings.endpoint), {
      requestInit:{headers:{Authorization:`Bearer ${credential.token}`}},
    }));

    const provision = (await client.listTools()).tools.find(tool=>tool.name==='companion_usb_provision');
    assert.ok(provision);
    assert.equal(Object.hasOwn(provision.inputSchema.properties,'password'),false);
    const args = {companionId:'missing-paired-screen',name:'Dash',mode:'wifi',ssid:'Workshop',operationId:randomUUID()};
    const absent = await call('companion_usb_provision',args);
    assert.equal(absent.ok,false,JSON.stringify(absent));
    assert.equal((await call('operation_status',{operationId:args.operationId})).error.code,'operation_unknown');
    const forged = await call('companion_usb_provision',{...args,password:'synthetic-local-secret'});
    assert.equal(forged.error.code,'invalid_arguments');
    assert.equal(JSON.stringify(forged).includes('synthetic-local-secret'),false);
    assert.equal((await call('companion_usb_provision',{...args,confirmed:true})).error.code,'invalid_arguments');
    const secretReply = await page.evaluate(`window.__TAURI_INTERNALS__.invoke('mcp_usb_provision_respond', {
      proposalId:${JSON.stringify(randomUUID())},approved:true,password:'synthetic-local-secret'
    }).then(() => null, error => String(error))`);
    assert.match(secretReply,/no longer pending/);
    assert.equal(secretReply.includes('synthetic-local-secret'),false);

    // Exercise the real renderer with a synthetic native event. The proposal
    // has no ledger entry, so the fixture cannot perform a device write.
    const event = 'mcp-usb-provision-review';
    await until(()=>page.evaluate(`Object.getOwnPropertyNames(window.__internal_unstable_listeners_object_id__?.[${JSON.stringify(event)}] ?? {}).length > 0`));
    const review = {proposalId:randomUUID(),summary:'Workshop screen on USB',requester:'Fixture',needsPassword:true,expiresAtMs:Date.now()+30000};
    const show = payload => page.evaluate(`window.__internal_unstable_listeners_function_id__(
      {event:${JSON.stringify(event)},payload:${JSON.stringify(payload)}},
      Object.getOwnPropertyNames(window.__internal_unstable_listeners_object_id__[${JSON.stringify(event)}]).map(Number))`);
    await show(review);
    await until(()=>page.evaluate("document.querySelector('.provision-approval[open] input[type=password]') !== null"));
    assert.match(await page.evaluate("document.querySelector('.provision-approval').innerText"), /Workshop screen on USB/);
    await page.evaluate(`(() => {
      const input = document.querySelector('.provision-approval input');
      input.value = 'synthetic-local-secret';
      input.dispatchEvent(new Event('input',{bubbles:true}));
      document.querySelector('.provision-approval .secondary-button').click();
    })()`);
    await until(()=>page.evaluate("document.querySelector('.provision-approval') === null"));
    await show({...review,proposalId:randomUUID(),needsPassword:false});
    await until(()=>page.evaluate("document.querySelector('.provision-approval[open]') !== null"));
    assert.equal(await page.evaluate("document.querySelector('.provision-approval input') === null"),true);
    await page.evaluate("document.querySelector('.provision-approval').dispatchEvent(new Event('cancel',{cancelable:true}))");
    await until(()=>page.evaluate("document.querySelector('.provision-approval') === null"));
  } finally {
    await client.close().catch(()=>{});
    page.close();
  }
});
