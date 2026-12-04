import assert from 'node:assert/strict';
import {createServer} from 'node:http';
import {spawn} from 'node:child_process';
import {randomUUID} from 'node:crypto';
import {createInterface} from 'node:readline';
import {readFile,writeFile,rename} from 'node:fs/promises';
import {until} from '../../../scripts/reactive/cdp.mjs';

// Reuse the repository's real CA-verified, authenticated WSS implementation.
// This RPC harness does not fabricate inputs, receipts, sessions or native state.
// Its manual pairing receipt is a protocol surrogate, not a browser runtime.
const pythonSource=String.raw`
import importlib.util,json,os,sys,urllib.request
from pathlib import Path
spec=importlib.util.spec_from_file_location('companion_acceptance',Path.cwd()/'scripts/companion-mapping-acceptance.py')
c=importlib.util.module_from_spec(spec);spec.loader.exec_module(c)
class Service:
 def request(self,command,**fields):
  if command=='companion_pair_offer': fields.setdefault('companion',{})['kind']='desktop'
  request=urllib.request.Request(sys.argv[1],json.dumps(dict(command=command,**fields)).encode(),{'Content-Type':'application/json','Authorization':'Bearer '+os.environ['OSG_REPLACEMENT_BRIDGE_TOKEN']})
  with urllib.request.urlopen(request,timeout=20) as response:return json.load(response)
peers={}
try:
 for line in sys.stdin:
  try:
   value=json.loads(line);kind=value['kind'];name=value.get('name');peer=peers.get(name)
   if kind=='pair':peers[name]=c.Peer(Service(),name);result=True
   elif kind=='open':
    with peer.lock:
     if peer.opened:
      closed=peer.socket.request(peer.message('close'))
      assert closed.get('ok') or closed.get('error')=='Session is obsolete; explicitly reconnect.',closed
      peer.opened=None;peer.baseline_session=None
    peer.open(name,value['publication'])
    with peer.lock:peer.failure=None
    if not peer.thread.is_alive():peer.thread=c.threading.Thread(target=peer.renew,daemon=True);peer.thread.start()
    result=peer.ready_session()
   elif kind=='input':peer.input(value['changes']);result=peer.ready_session()
   elif kind=='identity':result=peer.ready_session()
   elif kind=='stale':
    with peer.lock:result=peer.socket.request(dict(version=1,type='input',**{key:value['session'][key] for key in ['clientId','sessionId','generation','publicationHash']},sequence='999999',changes=[dict(controlId='flight-input-0',value=True)]))
   elif kind=='close':peer.close();del peers[name];result=True
   else:raise RuntimeError('Unknown peer operation')
   print(json.dumps(dict(ok=True,value=result)),flush=True)
  except Exception as error:print(json.dumps(dict(ok=False,error=str(error))),flush=True)
finally:
 for peer in peers.values():peer.close()
`;

export async function wssPeers(request,python) {
 const allowed=new Set(['companion_pair_offer','companion_approve']);
 const token=randomUUID();
 const server=createServer(async(req,res)=>{
  try{
   assert.equal(req.method,'POST');assert.equal(req.url,'/native');assert.equal(req.headers.authorization,`Bearer ${token}`);
   let size=0;const chunks=[];for await(const chunk of req){size+=chunk.length;assert.ok(size<=65536);chunks.push(chunk);}
   const value=JSON.parse(Buffer.concat(chunks).toString());assert.ok(allowed.has(value.command));
   res.writeHead(200,{'content-type':'application/json'});res.end(JSON.stringify({ok:true,state:await request(value)}));
  }catch(error){res.writeHead(400);res.end(JSON.stringify({error:String(error)}));}
 });
 await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
 const child=spawn(python,['-u','-c',pythonSource,`http://127.0.0.1:${server.address().port}/native`],{windowsHide:true,stdio:['pipe','pipe','pipe'],env:{...process.env,OSG_REPLACEMENT_BRIDGE_TOKEN:token}});
 let stderr='',failure;child.stderr.on('data',bytes=>{stderr=(stderr+bytes).slice(-8192);});child.on('error',error=>failure=error);
 const lines=createInterface({input:child.stdout}),replies=lines[Symbol.asyncIterator]();let queue=Promise.resolve();
 const call=value=>{
  const pending=queue.then(async()=>{
   assert.ok(!failure,String(failure));assert.equal(child.exitCode,null,stderr);
   child.stdin.write(JSON.stringify(value)+'\n');
   let timer;try{
    const reply=await Promise.race([replies.next(),new Promise((_,reject)=>{timer=setTimeout(()=>reject(Error('WSS peer RPC timed out: '+stderr)),25000);})]);
    assert.ok(!reply.done,stderr);const result=JSON.parse(reply.value);assert.equal(result.ok,true,result.error);return result.value;
   }finally{clearTimeout(timer);}
  });queue=pending.catch(()=>{});return pending;
 };
 return{call,async close(){child.stdin.end();await new Promise(resolve=>{if(child.exitCode!==null)return resolve();const timer=setTimeout(()=>{child.kill();resolve();},5000);child.once('close',()=>{clearTimeout(timer);resolve();});});lines.close();await new Promise(resolve=>server.close(resolve));}};
}

export async function nativeWorkers(){
 const code="$ErrorActionPreference='Stop'; $rows=@(Get-CimInstance Win32_Process -Filter \"Name = 'osg-cockpit.exe' OR Name = 'cockpit.exe'\" | Where-Object {$_.CommandLine -like '*--osg-desktop-input-worker*'} | ForEach-Object {[pscustomobject]@{pid=$_.ProcessId;name=$_.Name}}); ConvertTo-Json -InputObject $rows -Compress";
 const child=spawn('powershell.exe',['-NoProfile','-NonInteractive','-Command',code],{windowsHide:true,timeout:15000,stdio:['ignore','pipe','pipe']});
 let output='',errors='';child.stdout.on('data',bytes=>output+=bytes);child.stderr.on('data',bytes=>errors+=bytes);
 const exit=await new Promise((resolve,reject)=>{child.once('error',reject);child.once('close',resolve);});assert.equal(exit,0,errors);
 const rows=JSON.parse(output);assert.ok(Array.isArray(rows));return rows;
}

export async function receiverTarget(executable,file){
 const child=spawn(executable,['--pointer-receiver-only',file],{windowsHide:true,stdio:['ignore','pipe','pipe']});
 let failure='',processError;child.stderr.on('data',bytes=>failure+=bytes);child.on('error',error=>processError=error);
 const snapshot=async()=>{if(processError)throw processError;assert.equal(child.exitCode,null,failure);try{return JSON.parse(await readFile(file,'utf8'));}catch{return null;}};
 try{
  const ready=await new Promise((resolve,reject)=>{
   let output='';const timer=setTimeout(()=>reject(Error('Private receiver readiness timed out: '+failure)),10000);
   child.once('error',error=>{clearTimeout(timer);reject(error);});
   child.stdout.on('data',bytes=>{output+=bytes;if(output.includes('\n')){try{const ready=JSON.parse(output.split('\n')[0]);assert.equal(ready.identity.pid,child.pid);assert.match(ready.window,/^[1-9][0-9]*$/);clearTimeout(timer);resolve(ready);}catch(error){clearTimeout(timer);reject(error);}}});
  });
  return{child,file,identity:ready.identity,window:ready.window,snapshot,
   async focus(){
    const before=await until(snapshot,value=>value?.identity?.pid===ready.identity.pid,10000),prior=before.focusRequests??0;
    const temporary=file.replace(/\.json$/,'.focus-request.tmp');
    const requestFocus=async command=>{await writeFile(temporary,command);await rename(temporary,file.replace(/\.json$/,'.focus'));};
    await requestFocus('focus');
    const ownFocus=await until(snapshot,value=>value?.focusRequests>prior&&value.foregroundWindow===ready.window&&value.focusAfter===ready.window,10000);
    assert.deepEqual(ownFocus.identity,ready.identity);assert.equal(ownFocus.mouseButtonState?.available,true);
    assert.equal(ownFocus.mouseButtonState.leftButtonDown,false,'Do not reposition a held physical drag');
    assert.equal(ownFocus.pointerTarget?.foregroundCapture,'0','Do not reposition while a foreground capture exists');
    await requestFocus('focus-and-position-pointer');
    return until(snapshot,value=>value?.focusRequests>ownFocus.focusRequests&&value.foregroundWindow===ready.window&&value.focusAfter===ready.window
     &&value.pointerPositionError===null&&value.pointerTarget?.exactReceiver===true&&value.pointerTarget.pid===ready.identity.pid
     &&value.pointerTarget.foregroundCapture==='0'&&value.mouseButtonState?.available===true&&value.mouseButtonState.leftButtonDown===false
     &&value.identity?.created===ready.identity.created&&value.identity?.executable===ready.identity.executable,10000);
   },
   async close(){if(child.exitCode!==null)return;const exited=new Promise(resolve=>child.once('close',resolve));await writeFile(file.replace(/\.json$/,'.stop'),'stop');await Promise.race([exited,new Promise((_,reject)=>setTimeout(()=>reject(Error('Private receiver did not exit; preserve exact identity')),3000))]);child.stdout.destroy();child.stderr.destroy();},
   retain(){child.stdout.destroy();child.stderr.destroy();child.unref();}};
 }catch(error){child.kill();throw error;}
}
