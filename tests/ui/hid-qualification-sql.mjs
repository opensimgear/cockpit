// Observe actual SQLite commits while physical HID capture advances, after catalog/open writes.
import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {realpathSync,writeFileSync} from 'node:fs';
import {pathToFileURL} from 'node:url';
import {nativePage} from '../../scripts/reactive/cdp.mjs';
import {hidMcpSession} from './hid-mcp-session.mjs';

assert.ok(process.env.OSG_SQLITE_DATABASE, "Set OSG_SQLITE_DATABASE to the running Cockpit database");
const database=pathToFileURL(realpathSync(process.env.OSG_SQLITE_DATABASE));
database.searchParams.set("mode","ro");
const page=await nativePage(),session=await hidMcpSession(page);
const call=async(name,args={})=>{
  const reply=await session[name==='controller_hid_open'||name==='controller_hid_close'?'writer':'reader'].callTool({name,arguments:args});
  const body=reply.structuredContent??JSON.parse(reply.content.find(p=>p.type==='text').text);
  assert.equal(body.ok,true,JSON.stringify(body));return body.data;
};
const python=String.raw`
import sqlite3,sys,json,hashlib
c=sqlite3.connect(sys.argv[1],uri=True);c.execute('PRAGMA query_only=ON')
tables=[r[0] for r in c.execute("select name from sqlite_master where type='table'")]
def fingerprints():
 out={}
 for t in tables:
  rows=sorted([repr(tuple(r)) for r in c.execute('select * from "'+t.replace('"','""')+'"')])
  out[t]=hashlib.sha256('\n'.join(rows).encode()).hexdigest()
 return out
before=c.execute('PRAGMA data_version').fetchone()[0];hashes=fingerprints()
print(json.dumps({'ready':True,'before':before}),flush=True)
sys.stdin.readline()
after=c.execute('PRAGMA data_version').fetchone()[0]
changed=[]
if after!=before:
 final=fingerprints();changed=[t for t in tables if final[t]!=hashes[t]]
print(json.dumps({'dataVersionBefore':before,'dataVersionAfter':after,'changedTables':changed,'tableCount':len(tables)}),flush=True)
`;
let identity,child;
try{
  const interfaceId=process.env.OSG_HID_INTERFACE_ID;
  const detail=await call('controller_hid_inspect',{interfaceId});
  const opened=await call('controller_hid_open',{interfaceId,contractFingerprint:detail.contractFingerprint,operationId:crypto.randomUUID()});
  identity={interfaceId,generation:opened.generation};
  child=spawn(process.env.OSG_PYTHON??'python',['-u','-c',python,database.href],{stdio:['pipe','pipe','inherit']});
  let output='';child.stdout.on('data',data=>{output+=data;});
  await new Promise((resolve,reject)=>{
    const timer=setTimeout(()=>reject(Error('SQLite observer did not become ready within five seconds')),5000);
    child.once('error',error=>{clearTimeout(timer);reject(error);});
    child.once('exit',code=>{clearTimeout(timer);reject(Error(`sqlite observer exited before ready: ${code}`));});
    child.stdout.once('data',()=>{clearTimeout(timer);resolve();});
  });
  const before=(await call('controller_hid_capture_status',identity)).result;
  const started=new Date().toISOString(),deadline=Date.now()+40000;let after;
  do{
    await new Promise(resolve=>setTimeout(resolve,100));
    after=(await call('controller_hid_capture_status',identity)).result;
    assert.ok(Date.now()<deadline,'Physical device did not produce 150 reports within 40 seconds');
  }while(BigInt(after.latest)-BigInt(before.latest)<150n);
  child.stdin.end('\n');
  await new Promise((resolve,reject)=>child.once('exit',code=>code===0?resolve():reject(Error(`sqlite observer ${code}`))));
  const evidence={started,completed:new Date().toISOString(),interfaceId,generation:identity.generation,
    firstSequence:before.latest,lastSequence:after.latest,reports:Number(BigInt(after.latest)-BigInt(before.latest)),
    sqlite:JSON.parse(output.trim().split('\n').at(-1)),
    limitation:'Background application services may also commit. Changed table fingerprints identify table state changes, not individual SQL statements.'};
  writeFileSync(process.env.OSG_HID_SQL_OUTPUT??'.tmp/h187-sql.json',JSON.stringify(evidence,null,2)+'\n');console.log(evidence);
}finally{
  if(child&&!child.killed)child.kill();
  if(identity)await call('controller_hid_close',{...identity,operationId:crypto.randomUUID()});
  await session.close();page.close();
}
