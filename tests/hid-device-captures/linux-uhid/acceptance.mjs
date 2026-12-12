import assert from 'node:assert/strict';
import {hostname} from 'node:os';
import {existsSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {webKitPage} from '../../../scripts/reactive/webkit.mjs';
import {call,rejected,verifyRecordingTransfer} from '../../ui/hid-recording-mcp.mjs';

export async function nativePage() {
  assert.equal(process.platform,'linux');
  assert.equal(hostname(),'lima-osghid');
  assert.ok(existsSync('../.dedicated-test-guest'));
  assert.match(process.env.OSG_HID_TEST_NODE,/^\/dev\/hidraw\d+$/);
  assert.equal(process.env.OSG_HID_INTERFACE_ID,undefined);
  const page=await webKitPage(process.env.OSG_MCP_WEBKIT_URL);
  return {
    evaluate(fn,...args) {
      return page.evaluate(`(${fn.toString()})(...${JSON.stringify(args)})`);
    },
    invoke(command,args={}) {
      return this.evaluate((command,args)=>window.__TAURI_INTERNALS__.invoke(command,args),command,args);
    },
    close() { page.close(); }
  };
}

export function selectJoystick(inventory) {
  const candidates=inventory.interfaces.filter(row=>
    row.name==='OSG H9 isolated joystick' && row.unique==='osg-h9-joystick-only' &&
    row.transport==='hid-bus-0006' && row.vendorId===0x1209 && row.productId===0x0909 &&
    row.path===process.env.OSG_HID_TEST_NODE &&
    row.descriptorSha256==='2caebdc4c33e94eaba07aedb7b95e79115f9d78d75dca166dae391bd70036c1a');
  assert.equal(candidates.length,1,'Missing isolated Pico joystick or ambiguous test identity');
  const [match]=candidates;
  assert.equal(match.restricted,false,JSON.stringify(match.restrictionReasons));
  assert.equal(match.readAccess,true);
  assert.ok(match.interfaceId);
  console.log('Verified virtual joystick identity and Pico descriptor');
  return match.interfaceId;
}

const known=new Map([['0101','1'],['0100','0'],['02ffff00000000','65535'],
  ['02000000000000','0'],['030000','0'],['040000','0'],['0500','0']]);

export function verifyJoystickRows(rows,stage,requireCycle=true) {
  assert.ok(rows.length>0);
  for(const row of rows) {
    assert.ok(known.has(row.wireHex),'Unexpected joystick packet');
    assert.equal(row.reportId,parseInt(row.wireHex.slice(0,2),16));
    assert.equal(row.samples.kind,'input');
    assert.equal(row.samples.raw,row.wireHex);
    assert.deepEqual(row.samples.diagnostics,[]);
    assert.equal(row.samples.values[0].sample.Integer,known.get(row.wireHex));
  }
  if(requireCycle)assert.deepEqual(new Set(rows.map(row=>row.wireHex)),new Set(known.keys()));
  console.log(stage,rows.length,'rows, sequences',rows[0].sequence,'to',rows.at(-1).sequence);
}

export async function verifyUiExport(page,click,until,expected) {
  verifyJoystickRows(expected.records.filter(row=>row.wireHex),'Recording and exact MCP replay');
  // Capture the exact WebView-generated file at the download boundary.
  // No system save dialog, filesystem owner or browser download is involved.
  await page.evaluate(()=>{
    const saved=HTMLAnchorElement.prototype.click;
    const create=URL.createObjectURL;
    const downloads=new Map();
    delete window.__h9Export;
    URL.createObjectURL=function(value){
      const url=create.call(URL,value);
      if(value instanceof Blob&&value.type==='application/json')downloads.set(url,value);
      return url;
    };
    HTMLAnchorElement.prototype.click=function() {
      if(this.download!=='hid-recording.json')return saved.call(this);
      HTMLAnchorElement.prototype.click=saved;
      URL.createObjectURL=create;
      window.__h9Export=downloads.get(this.href).text();
    };
  });
  await until(()=>click('Check status'),'UI recording status unavailable');
  await until(()=>click('Export'),'Stopped recording unavailable for UI export');
  const text=await until(()=>page.evaluate(()=>window.__h9Export),'Recording file did not reach browser download');
  assert.deepEqual(JSON.parse(text).recording,expected);
  console.log('Matched WebView export against native chunked MCP export',Buffer.byteLength(text),'bytes');
}

export async function requestInput(page,writer,identity) {
  const observed=await call(writer,'controller_hid_get',{...identity,requestId:crypto.randomUUID(),
    operationId:crypto.randomUUID(),kind:'input',reportId:2,maxBytes:7,deadlineMs:1500});
  assert.match(observed.result.wireHex,/^02(0000|ffff)00000000$/);
  await page.evaluate(()=>{
    const field=document.querySelector('[aria-label="HID GET report ID"]');
    field.value='1';
    field.dispatchEvent(new Event('input',{bubbles:true}));
  });
}

export async function waitForCycle(reader,identity,until) {
  await until(async()=>(await call(reader,'controller_hid_record_status',identity)).result.recordCount>=20,
    'No complete joystick cycle during recording');
}

export async function recordFromUi({page,click,until,reader,writer,identity}) {
  await until(()=>click('Start recording'),'Start recording in UI');
  await waitForCycle(reader,identity,until);
  await until(()=>click('Stop recording'),'Stop recording in UI');
  await until(async()=>(await call(reader,'controller_hid_record_status',identity)).result.status==='stopped',
    'UI recording not sealed');
  const uiArchive=await verifyRecordingTransfer(writer,reader,identity);
  await verifyUiExport(page,click,until,uiArchive);
  await until(()=>click('Discard'),'Discard only this temporary UI recording');
  await until(()=>page.evaluate(()=>!!document.querySelector('[aria-label="Start recording"]:not(:disabled)')),
    'Recording remained after Discard');
}

export async function unplugDuringRecording({click,select,until,reader,interfaceId}) {
  await until(()=>click('Refresh'),'Refresh before virtual unplug');
  await until(()=>select(interfaceId),'Select joystick before virtual unplug');
  await until(()=>click('Open'),'Open joystick before virtual unplug');
  const generation=await until(async()=>(await call(reader,'controller_hid_list')).interfaces
    .find(row=>row.interfaceId===interfaceId)?.captureGeneration,'Missing capture before virtual unplug');
  const identity={interfaceId,generation};
  await until(()=>click('Start recording'),'Start recording before virtual unplug');
  await waitForCycle(reader,identity,until);
  writeFileSync(join(process.env.HOME,'disconnect.flag'),'',{flag:'wx',mode:0o600});
  const stopped=await until(async()=>{
    const status=(await call(reader,'controller_hid_record_status',identity)).result;
    return status.status==='stopped'&&status;
  },'Kernel removal did not end the recording');
  assert.ok(['removed','stale-generation'].includes(stopped.reason?.kind),JSON.stringify(stopped.reason));
  await until(async()=>!(await call(reader,'controller_hid_list')).interfaces
    .some(row=>row.interfaceId===interfaceId),'Removed joystick remained in inventory');
  await rejected(reader,'controller_hid_state',identity);
  console.log('Virtual unplug retired generation and sealed recording',stopped.reason.kind);
}
