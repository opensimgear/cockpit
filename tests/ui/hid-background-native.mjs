import assert from 'node:assert/strict';
import {execFile} from 'node:child_process';
import {resolve} from 'node:path';
import test from 'node:test';
import {setTimeout as delay} from 'node:timers/promises';
import {promisify} from 'node:util';
import {nativePage, until} from '../../scripts/reactive/cdp.mjs';

const execute = promisify(execFile);
const vkb = {vendorId:0x231d,products:[0x011f,0x0200],usagePage:1,usage:4};

test('two physical VKB HID streams continue while native Cockpit is minimized', {
  skip: process.platform!=='win32' || process.env.OSG_HID_BACKGROUND_NATIVE!=='1', timeout:60000,
}, async t => {
  assert.ok(process.env.OSG_SQLITE_DATABASE,'Use an isolated native database.');
  const page = await nativePage();
  const invoke = (command,args = {}) => page.evaluate(
    `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)},${JSON.stringify(args)})`,
  );
  const raw = (operation,args = {}) => invoke('gateway_request',{
    request:{command:`controller_hid_${operation}`,clientId:'hid-background-native',...args},
  });
  const request = async (operation,args) => {
    const reply = await raw(operation,args);
    assert.equal(reply.ok,true,`${operation}: ${reply.error}`);
    return reply.state.controllers;
  };
  const identities = [];
  let windowAction, minimized = false;
  try {
    await until(()=>page.evaluate('typeof window.__TAURI_INTERNALS__?.invoke === "function"'));
    const storage = await invoke('persistence_status');
    assert.equal(resolve(storage.path).toLowerCase(),resolve(process.env.OSG_SQLITE_DATABASE).toLowerCase());
    const executable = resolve(process.env.OSG_HID_COCKPIT_EXE ?? 'src-tauri/target/debug/osg-cockpit.exe');
    let handle;
    windowAction = async action => {
      const {stdout} = await execute('powershell.exe',['-NoProfile','-NonInteractive','-ExecutionPolicy','Bypass',
        '-File',resolve('tests/ui/ui-window-native.ps1'),'-CockpitPid',String(storage.processId),
        '-Executable',executable,'-Action',action,...(handle ? ['-WindowHandle',handle] : [])],
      {windowsHide:true,timeout:12000});
      const result = JSON.parse(stdout);
      handle = result.handle;
      return result;
    };
    assert.equal((await windowAction('restore')).minimized,false);
    const inventory = await request('list');
    for (const productId of vkb.products) {
      const matching = inventory.interfaces.filter(row=>row.attributes?.vendorId===vkb.vendorId &&
        row.attributes.productId===productId && row.usagePage===vkb.usagePage && row.usage===vkb.usage);
      assert.equal(matching.length,1,`Expected one attached VKB collection for ${productId.toString(16)}`);
      const [device] = matching;
      const detail = await request('inspect',{interfaceId:device.interfaceId});
      const input = detail.capabilities.reports.find(row=>row.kind==='input');
      const opened = await request('open',{interfaceId:device.interfaceId,contractFingerprint:detail.contractFingerprint});
      identities.push({capture:{interfaceId:device.interfaceId,generation:opened.generation},
        product:device.product,bytes:input.byteLength});
    }
    const read = async (capture,after) => (await request('reports',{...capture,after})).result;
    await Promise.all(identities.map(({capture})=>until(()=>read(capture,'0'),page=>page.reports.length>0)));

    assert.equal((await windowAction('minimize')).minimized,true);
    minimized = true;
    const cursors = await Promise.all(identities.map(async ({capture})=>(await read(capture,'0')).latest));
    await delay(1200);
    await Promise.all(identities.map(async ({capture,product,bytes},index)=>{
      const {reports,gap,terminal} = await until(()=>read(capture,cursors[index]),page=>page.reports.length>=2);
      assert.equal(gap,false);
      assert.equal(terminal,null);
      for (const [offset,report] of reports.entries()) {
        assert.equal(BigInt(report.sequence),BigInt(cursors[index])+BigInt(offset+1));
        assert.equal(report.wireHex.length,bytes*2);
      }
      assert.ok(BigInt(reports.at(-1).receivedUs)>BigInt(reports[0].receivedUs));
      t.diagnostic(JSON.stringify({product,bytes,backgroundReports:reports.length,
        first:reports[0].sequence,last:reports.at(-1).sequence}));
    }));
    assert.equal((await windowAction('inspect')).minimized,true);
    assert.equal((await windowAction('restore')).minimized,false);
    minimized = false;

    for (const {capture} of identities) {
      await request('close',capture);
      assert.equal((await raw('reports',capture)).ok,false);
    }
    identities.length = 0;
  } finally {
    try {
      for (const {capture} of identities) await raw('close',capture);
      if (minimized) await windowAction('restore');
    } finally { page.close(); }
  }
});
