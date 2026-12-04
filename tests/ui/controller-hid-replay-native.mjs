import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {readFileSync} from 'node:fs';
import {fileURLToPath} from 'node:url';
import test from 'node:test';
import {nativePage, until} from '../../scripts/reactive/cdp.mjs';
import {hidMcpSession} from './hid-mcp-session.mjs';
import {call,rejected,verifyReplayTransfer} from './hid-recording-mcp.mjs';

const manifest=fileURLToPath(new URL('../../crates/hid-report/Cargo.toml',import.meta.url));
const corpus=name=>JSON.parse(readFileSync(new URL(`../hid-contract/authored/${name}.json`,import.meta.url),'utf8'));

function archive(fixture, sample, identity=fixture.id) {
  const input={descriptorHex:fixture.descriptorHex,reports:[{
    kind:sample.kind,wireHex:sample.wireHex,framing:sample.reportId==null?'unnumbered':'id-prefix',
  }]};
  const decoded=JSON.parse(execFileSync('cargo',['run','--quiet','--locked','--manifest-path',manifest,'--example','qualify'],{
    input:JSON.stringify(input),encoding:'utf8',
  }));
  const interfaceId=`authored-${identity}`;
  const descriptor={interfaceId,product:fixture.id,provenance:'authored portable descriptor',
    descriptorHex:fixture.descriptorHex,descriptor:decoded.descriptor};
  const reason={kind:'stopped'};
  const records=[{sequence:'1',receivedUs:'100',wireHex:sample.wireHex,reportId:sample.reportId,samples:decoded.reports[0]},
    {kind:'terminal',sequence:'1',receivedUs:'200',reason}];
  const value={format:'osg-hid-recording',descriptor,interfaceId,generation:'authored-1',
    startedUnixMs:'0',startedReceivedUs:'0',startingSequence:'0',status:'stopped',
    reason,lastSequence:'1',recordCount:records.length,records,bytes:0};
  while(value.bytes!==Buffer.byteLength(JSON.stringify(value)))value.bytes=Buffer.byteLength(JSON.stringify(value));
  return value;
}

const centered={id:'unsigned-centered',descriptorHex:'05010904a1010930150026ffff751095018102c0',
  samples:[{kind:'input',reportId:null,wireHex:'0080'}]};

function scenarios() {
  const normal=[
    [centered,'32768'],[corpus('hat-domains'),'65000'],[corpus('packed-joystick'),'Null'],
    [corpus('relative-mouse'),'-127'],[corpus('boot-keyboard'),'40'],[corpus('vendor-wide'),'18446744073709551615'],
  ];
  const archives=normal.map(([fixture,expected])=>[archive(fixture,fixture.samples[0]),expected]);
  // Output/feature vectors below are inert archive bytes, never device requests.
  const extra=[
    ['consumer-controls',0,'1',12,[[233,'1'],[234,'0']]],
    ['consumer-controls',1,'1',12,[[233,'0'],[234,'1']],'3f'],
    ['sensor-scalar',0,'-32768',32,[[1076,'-32768']]],
    ['sensor-scalar',1,'32767',32,[[1076,'32767']]],
    ['vendor-multikind',0,'11256099',65280,[[1,'11256099'],[2,'17']]],
    ['vendor-multikind',1,'100',65280,[[3,'100'],[4,'1']]],
    ['vendor-multikind',2,'4294967295',65280,[[5,'4294967295']]],
  ];
  for(const [name,index,expected,page,usages,opaque] of extra){
    const fixture=corpus(name),sample=fixture.samples[index];
    archives.push([archive(fixture,sample,`${fixture.id}-${sample.name}`),expected,
      {kind:sample.kind,reportId:sample.reportId,wireHex:sample.wireHex,page,usages,opaque}]);
  }
  archives.push([archive(corpus('hat-domains'),{kind:'input',wireHex:'fe01',reportId:254}),'Unknown report kind/ID layout']);
  return archives;
}
function verifyAuthored(record, expected) {
  assert.equal(record.wireHex,expected.wireHex,'Authored wire bytes must remain exact');
  const decoded=record.samples;
  assert.equal(decoded.kind,expected.kind,'Same-ID layouts must retain their report kind');
  assert.equal(decoded.report_id,expected.reportId);
  assert.equal(decoded.raw,expected.wireHex);assert.deepEqual(decoded.diagnostics,[]);
  for(const [id,integer] of expected.usages){
    const value=decoded.values.find(value=>value.usages.some(usage=>usage.page===expected.page&&usage.id===id));
    assert.ok(value,`Missing authored usage ${expected.page}:${id}`);
    assert.equal(value.sample.Integer,integer,'Native scalar must stay an exact decimal string');
  }
  if(expected.opaque)assert.ok(decoded.values.some(value=>value.sample.Bytes===expected.opaque),
    'Nonzero constant padding must remain opaque evidence');
}
async function verifyAuthoredUi(page,expected){
  const raw=await page.evaluate(`(() => {
    const delivery=document.querySelector('[aria-label="Decoded HID monitor"] .reports details');
    return {wireHex:delivery.querySelector('code').textContent.trim(),samples:JSON.parse(delivery.querySelector('pre').textContent)};
  })()`);
  verifyAuthored(raw,expected);
  const cards=await page.evaluate(`(() => [...document.querySelectorAll('[aria-label="Decoded HID monitor"] article')].map(card=>{
    const details=card.querySelector('details');if(!details.open)details.querySelector('summary').click();
    return JSON.parse(details.querySelector('pre').textContent);
  }))()`);
  for(const [id,integer] of expected.usages){
    const card=cards.find(card=>card.value.usages?.some(usage=>usage.page===expected.page&&usage.id===id));
    assert.ok(card,`Debug must expose authored usage ${expected.page}:${id}`);
    assert.equal(card.value.sample.value,integer);assert.equal(card.capability.kind,expected.kind);
    assert.equal(card.capability.globals.report_id,expected.reportId);
  }
}

function largeArchive() {
  const value=archive(centered,centered.samples[0]);
  value.interfaceId='bounded-authored';value.descriptor.interfaceId=value.interfaceId;
  value.descriptor.opaque='é'.repeat(550000);
  value.records[0].samples.opaque='é'.repeat(550000);
  while(value.bytes!==Buffer.byteLength(JSON.stringify(value)))value.bytes=Buffer.byteLength(JSON.stringify(value));
  return value;
}

async function click(page, label) {
  await until(()=>page.evaluate(`(() => {
    const button=[...document.querySelectorAll('button')].find(b=>(b.textContent.trim()===${JSON.stringify(label)}||b.getAttribute('aria-label')===${JSON.stringify(label)})&&!b.disabled&&b.getClientRects().length);
    if(button)button.click();
    return !!button;
  })()`));
}

test('running Debug renders authored native HID domains through offline file replay',{
  skip:process.env.OSG_HID_NATIVE!=='1',timeout:180000,
},async()=>{
  const page=await nativePage();let mcp;
  try {
    mcp=await hidMcpSession(page);
    await assert.rejects(()=>mcp.reader.callTool({name:'controller_hid_replay_upload_start',arguments:{totalBytes:1,operationId:crypto.randomUUID()}}));
    // Legal descriptor and row sizes above the MCP message budget must still be
    // discoverable and exactly recoverable through the advertised bounded slices.
    await verifyReplayTransfer(mcp.writer,mcp.reader,largeArchive());
    await click(page,'Debug');
    await click(page,'HID interfaces');
    for(const [value,expected,authored] of scenarios()) {
      const records=await verifyReplayTransfer(mcp.writer,mcp.reader,value,257,expected);
      assert.equal(records[0].wireHex,value.records[0].wireHex);
      if(authored)verifyAuthored(records[0],authored);
      const text=JSON.stringify(value);
      await until(()=>page.evaluate(`(() => {
        const input=document.querySelector('input[type=file][accept*="json"]');
        if(!input||input.disabled)return false;
        const transfer=new DataTransfer();
        transfer.items.add(new File([${JSON.stringify(text)}], 'authored.hid.json',{type:'application/json'}));
        input.files=transfer.files;
        input.dispatchEvent(new Event('change',{bubbles:true}));
        return true;
      })()`));
      // Wait for this archive's identity before stepping, even when two archives use the same descriptor.
      await until(()=>page.evaluate(`document.body.innerText.includes(${JSON.stringify(value.interfaceId)})`));
      await click(page,'Step');
      await until(()=>page.evaluate(`(() => {
        const delivery=document.querySelector('[aria-label="Decoded HID monitor"] .reports details');
        if(!delivery)return false;
        if(!delivery.open)delivery.querySelector('summary').click();
        return delivery.open;
      })()`));
      await until(()=>page.evaluate(`document.querySelector('[aria-label="Decoded HID monitor"]').innerText.toLowerCase().includes(${JSON.stringify(expected.toLowerCase())})`));
      if(value.records[0].samples.values.length){
        const cards=await page.evaluate(`[...document.querySelectorAll('[aria-label="Decoded HID monitor"] article')].map(card=>card.innerText).join(' ')`);
        assert.ok(cards.toLowerCase().includes(expected.toLowerCase()), `${value.interfaceId}: ${cards}`);
      }
      assert.ok(await page.evaluate(`document.querySelector('[aria-label="Decoded HID monitor"]').innerText.toLowerCase().includes(${JSON.stringify(value.records[0].wireHex)})`),
        `wire bytes for ${value.interfaceId}`);
      if(authored)await verifyAuthoredUi(page,authored);
      // An imported observation is visible in Debug but grants no live capture identity.
      const inventory=await call(mcp.reader,'controller_hid_list');
      assert.ok(!inventory.interfaces.some(row=>row.interfaceId===value.interfaceId));
      await rejected(mcp.reader,'controller_hid_state',{interfaceId:value.interfaceId,generation:value.generation});
      await click(page,'Close replay');
    }
  }finally {if(mcp)await mcp.close();page.close();}
});
