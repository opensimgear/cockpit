// VM side. Only the local bridge can open the selected native device.
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {mkdir, writeFile} from 'node:fs/promises';
import {join, resolve} from 'node:path';
import {createInterface} from 'node:readline';
import {setTimeout as delay} from 'node:timers/promises';
import {pathToFileURL} from 'node:url';
import {compareMacEvidence} from './verify-macos-core.mjs';

export async function qualify({inventory,detail,probe,reportIds}, exchange) {
  const {interfaceId, identity, elements, descriptorHex, contractFingerprint} = detail;
  assert.equal(identity.registryEntryId,probe.device.registryEntryId);
  assert.equal(interfaceId,inventory.interfaceId);
  assert.equal(descriptorHex,probe.descriptorHex);
  assert.equal(detail.restricted,false);
  assert.equal(inventory.restricted,false);
  assert.ok(reportIds.pedals!==reportIds.shifter);
  const controls = [
    {preset:'shifter',page:9,usage:1,stimulus:1,expected:1},
    {preset:'pedals',page:1,usage:48,stimulus:4095,expected:65535}
  ];
  for (const control of controls) {
    control.id=reportIds[control.preset];
    control.element=elements.filter(e=>e.reportId===control.id&&e.usagePage===control.page&&e.usage===control.usage);
    assert.equal(control.element.length,1,'expected one exact control per report ID');
    assert.equal(control.element[0].logicalMin,'0');
    assert.equal(control.element[0].logicalMax,String(control.expected));
  }
  async function command(name,fields={}) {
    const reply=await exchange({command:'controller_hid_'+name,...fields});
    assert.equal(reply.ok,true,reply.error);
    assert.equal(reply.data.interfaceId,interfaceId);
    assert.equal(reply.data.contractFingerprint,contractFingerprint);
    if (fields.generation) assert.equal(reply.data.generation,fields.generation);
    return reply.data;
  }
  const generations=[];
  for (let round=0;round<2;round++) {
    const opened=await command('open');
    const {generation}=opened;
    const reports=[];
    let retainedBytes=0;
    let after='0';
    const checks=[];
    const get=[];
    let closed=false;
    const call=(name,fields)=>command(name,{generation,...fields}).then(r=>r.result);
    function decoded(report,control,value) {
      return report.reportId===control.id && report.samples?.report_id===control.id &&
        report.samples.values?.some(sample=>sample.sample?.Integer===String(value)&&
          sample.usages.some(u=>u.page===control.page&&u.id===control.usage));
    }
    async function observe(control,value,requireElement,minimumMs=0) {
      const finish=performance.now()+minimumMs;
      const deadline=finish+1500;
      let raw,element;
      while(performance.now()<deadline) {
        const page=await call('reports',{after});
        assert.equal(page.gap,false,'HID history gap');
        assert.equal(page.terminal,null,'HID receiver terminated');
        for (const report of page.reports) {
          assert.equal(BigInt(report.sequence),BigInt(after)+1n,'non-contiguous callback sequence');
          retainedBytes+=Buffer.byteLength(JSON.stringify(report));
          assert.ok(reports.length<4096&&retainedBytes<=8*1024*1024,'evidence budget exceeded');
          reports.push(report);
          after=report.sequence;
          if(report.provenance.source==='iohid-input-report'&&decoded(report,control,value))
            raw??=after;
          if(report.provenance.source==='iohid-element'&&report.reportId===control.id&&
              report.samples.elements.some(e=>e.cookie===control.element[0].cookie&&e.integer===String(value)))
            element??=after;
        }
        if(raw&&(!requireElement||element)&&performance.now()>=finish) {
          checks.push({preset:control.preset,value,raw,element});
          return;
        }
        if(!page.hasMore) await delay(12);
      }
      throw Error(`Missing ${control.preset}=${value} (raw ${raw}, element ${element})`);
    }
    try {
      assert.ok(generation);
      if (round) {
        const old=generations[0].app.generation;
        assert.notEqual(generation,old);
        const stale=await exchange({command:'controller_hid_reports',generation:old,after:'0'});
        assert.equal(stale.ok,false);
        assert.match(stale.error,/Stale HID generation/);
      }
      for(const control of controls) {
        // The default Pico repeats all report IDs at idle. A reader that
        // cannot drain callbacks used to terminate in under one second.
        await observe(control,0,false,round&&control===controls[0]?2000:0);
        if (round) continue;
        const set=async value=>assert.equal((await exchange({preset:control.preset,value})).ok,true);
        try {
          await set(control.stimulus);
          await observe(control,control.expected,true);
          const result=await call('get',{kind:'input',requestId:'get-'+control.preset,
            reportId:control.id,maxBytes:64,deadlineMs:1000});
          assert.ok(!result.error,JSON.stringify(result.error));
          assert.equal(result.provenance.source,'iohid-get-report');
          assert.ok(decoded(result,control,control.expected),'GET did not match held input');
          get.push(result);
        } finally {
          await set(0);
        }
        await observe(control,0,true);
      }
    } finally {
      closed=(await call('close')).closed;
    }
    const app={origin:'native-controller-service',appBuildType:'development',fixtureEvidence:false,
      deviceOpenedByRunner:true,interfaceId,inventory,identity,descriptorAvailable:true,descriptorHex,
      descriptorSha256:createHash('sha256').update(Buffer.from(descriptorHex,'hex')).digest('hex'),
      elements,generation,reports,retainedBytes,closed,operatorObservations:[]};
    const evidence=compareMacEvidence(app,probe);
    const elapsedUs=Number(reports.at(-1).receivedUs)-Number(reports[0].receivedUs);
    if(round) assert.ok(elapsedUs>=1_900_000,'idle sample window too short');
    const reportIds=[...new Set(reports.map(r=>r.reportId))];
    generations.push({app,checks,get,evidence:{...evidence,elapsedUs,reportIds}});
  }
  return {probe,generations};
}

if (process.argv[1]&&import.meta.url===pathToFileURL(resolve(process.argv[1])).href) {
  const output=process.argv[2];
  assert.ok(output,'Provide a new receipt directory');
  await mkdir(output);
  const lines=createInterface({input:process.stdin,crlfDelay:Infinity});
  const input=lines[Symbol.asyncIterator]();
  const read=async()=>JSON.parse((await input.next()).value);
  const send=message=>process.stdout.write(JSON.stringify(message)+'\n');
  try {
    const result=await qualify(await read(),async command=>{send(command);return read();});
    await writeFile(join(output,'receipt.json'),JSON.stringify(result),{flag:'wx',mode:0o600});
    send({done:result.generations.map(({checks,get,evidence})=>({checks,inputGets:get.length,...evidence}))});
  } finally {lines.close();process.stdin.unref();}
}
