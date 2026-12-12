// Real-browser proof: no IPC mock, fabricated input/feedback frame, delivery token,
// game process or physical device. Native setup authenticates an isolated paired
// browser; only the rendered toggle supplies samples to the profile reducer.
import test from 'node:test';
import {compileAltitudeProof,launchAltitudeBrowser,observeAltitude} from './profile-companion-altitude.mjs';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {spawn} from 'node:child_process';
import {copyFile,mkdir,open,readFile,readdir,rename} from 'node:fs/promises';
import {resolve,join} from 'node:path';
import {randomUUID,createHash} from 'node:crypto';
const require=createRequire(import.meta.url), module=process.env.OSG_PLAYWRIGHT_MODULE??'playwright';
const {chromium}=require(module), {expect}=require(module+'/test');
const sleep=ms=>new Promise(resolve=>setTimeout(resolve,ms));
async function atomicJson(path,value){
 const temporary=path+'.'+randomUUID()+'.tmp',file=await open(temporary,'wx');
 try{await file.writeFile(JSON.stringify(value,null,2));await file.sync();}finally{await file.close();}
 for(let attempt=0;;attempt++){try{await rename(temporary,path);break;}catch(error){if(!['EACCES','EPERM','EBUSY'].includes(error.code)||attempt>=19)throw error;await sleep(5);}}
}
async function until(work,description,timeout=15000){
 const end=Date.now()+timeout;let last;
 while(Date.now()<end){try{const value=await work();if(value)return value;}catch(error){if(error.fatal)throw error;last=error;}await sleep(25);}
 throw new Error(description+(last?': '+last.message:''));
}
test('actual browser WSS runs authored altitude presets through native profile and shared renderer',{timeout:170000},async()=>{
 const original=process.env.OSG_COMPANION_LIVE_EXE;
 assert.ok(original,'Set OSG_COMPANION_LIVE_EXE to the freshly built native test executable');
 const directory=resolve(process.env.OSG_COMPANION_LIVE_DIR??join('.research','profile-companion-live-'+randomUUID()));
 await mkdir(directory,{recursive:true});
 assert.deepEqual(await readdir(directory),[],'Choose a fresh empty evidence directory; prior handoff/actions must never be reused');
 const fixture=await compileAltitudeProof(directory,true);
 const executable=join(directory,'native-tests.exe');await copyFile(resolve(original),executable);
 const log=await open(join(directory,'native-test.log'),'w');
 const child=spawn(executable,['--ignored','--exact','profile_session_host::companion::tests::live::actual_browser_wss_profile_altitude_feedback_proof','--nocapture'],{
   cwd:resolve('.'),windowsHide:true,stdio:['ignore',log.fd,log.fd],env:{...process.env,OSG_COMPANION_LIVE_DIR:directory}
 });
 let nativeExit;const ended=new Promise(resolve=>{child.once('exit',(code,signal)=>{nativeExit={code,signal};resolve(nativeExit);});});
 child.once('error',error=>{nativeExit={error:error.message};});
 let browser,page,sequence=0,finished=false;
 const handoff=async()=>JSON.parse(await readFile(join(directory,'handoff.json'),'utf8'));
 const checkNative=()=>{if(nativeExit)throw Object.assign(Error('Native helper exited '+JSON.stringify(nativeExit)),{fatal:true});};
 const action=async action=>{
   checkNative();
   if(action==='apply')await until(async()=>{
     checkNative();
     const state=await handoff(),instance=state.host?.instances?.find(row=>row.instanceId===state.instanceId);
     return instance?.connected&&instance.armed&&instance.values?.preset_in_toggle===false;
   },'Actual neutral browser baseline before explicit Apply');
   const next=++sequence;await atomicJson(join(directory,'actions.json'),{sequence:next,action});
   const state=await until(async()=>{const reply=await handoff();if(reply.sequence===next)return reply;checkNative();},'Native action '+action);
   assert.equal(state.lastError,null,'Native action '+action+': '+state.lastError);return state;
 };
 const stages=[],pageErrors=[];
 try{
   const initial=await until(async()=>{checkNative();const state=await handoff();return state.phase==='polling'?state:null;},'Native isolated WSS listener',20000);
   assert.equal(initial.simulatorTelemetry,false);assert.deepEqual(initial.authoredPresetFeet,{'false':9000,'true':12000});
   browser=await launchAltitudeBrowser(chromium,initial);
   const context=await browser.newContext({viewport:{width:1440,height:1050}});
   await context.addInitScript(credential=>{
     localStorage.setItem('osg-browser-credential-v2',JSON.stringify(credential));
     // Exercise the supported direct browser transport. The companion DCS
     // proof covers SharedWorker delivery independently.
     Object.defineProperty(window,'SharedWorker',{value:undefined});
     const NativeWebSocket=window.WebSocket;
     const proof=window.__osgProof={sent:[],replies:[],sockets:[],hold:false,disconnect:false};
     window.WebSocket=class extends NativeWebSocket{
       constructor(...args){
         super(...args);proof.sockets.push(this);
         this.addEventListener('open',()=>{if(proof.disconnect)this.close();});
         this.addEventListener('message',event=>{
           if(typeof event.data!=='string')return;let value;try{value=JSON.parse(event.data);}catch{return;}
           if(value.type.startsWith('transfer-'))return;
           if(proof.hold&&value.type==='feedback-event'){event.stopImmediatePropagation();return;}
           if(proof.hold==='until-resync'&&value.type==='feedback-resync'&&value.ok)proof.hold=false;
           proof.replies.push({type:value.type,ok:value.ok,ackStage:value.ackStage,sessionId:value.sessionId,generation:value.generation,feedback:value.feedback});
         });
       }
       send(bytes){
         const frame=JSON.parse(bytes),{type,sequence,changes,values,sessionId,generation}=frame;
         proof.sent.push({type,sequence,changes,values,sessionId,generation});
         return super.send(bytes);
       }
     };
   },{token:initial.token,companionId:initial.companionId,hostId:initial.hostId});
   page=await context.newPage();page.on('pageerror',error=>pageErrors.push(error.message));
   await page.goto(initial.browserUrl);await page.bringToFront();
   const toggle=page.getByRole('button',{name:'Authored altitude: 9000 / 12000 ft',exact:false});
   const {active,view,row,low,high:lit,safe}=await observeAltitude(page,expect,fixture);
   const snapshot=async(name,screenshot=false)=>{
     const state=await action('snapshot');
     stages.push({name,profileSession:state.profileSession,instance:state.host.instances[0],view:await view()});
     if(screenshot)await page.screenshot({path:join(directory,name+'.png'),fullPage:true});
   };
   const neutral=async()=>{
     await active();
     const state=await handoff();
     if(state.host.instances[0].values?.preset_in_toggle===true)await toggle.click();
   };
   const high=async()=>{await active();await toggle.click();await lit('ALT 3657.6 m');};
   await active();await snapshot('before-apply');
   const applied=await action('apply');assert.equal(applied.profileSession.state,'running');assert.ok(applied.profileSession.appliedSnapshot);
   await active();await low();
   await snapshot('authored-altitude-low',true);
   await high();await snapshot('authored-altitude-high',true);
   // The same UI toggle selects the below-release preset; native Gate clears text.
   await toggle.click();await low();await snapshot('below-release');
   await high();
   const inputCount=()=>page.evaluate(()=>window.__osgProof.sent.filter(frame=>frame.type==='input').length);
   const beforeReset=await inputCount();
   // Keep unsolicited events from racing the pixel read after Clear. Resume
   // the live stream as soon as the real resync response reaches the page.
   const beforeReplies=await page.evaluate(()=>{
     window.__osgProof.hold='until-resync';
     return window.__osgProof.replies.length;
   });
   await page.getByRole('button',{name:/Clear visual state/}).click();await safe();
   assert.equal(await inputCount(),beforeReset,'Visual reset must not replay input');
   await page.getByRole('button',{name:/Resync visuals/}).click();await lit('ALT 3657.6 m');
   const resynced=await page.evaluate(start=>window.__osgProof.replies.slice(start)
     .find(reply=>reply.type==='feedback-resync'&&reply.ok),beforeReplies);
   assert.equal(resynced?.feedback?.mode,'snapshot');
   assert.ok(resynced.feedback.values.some(value=>value.value==='ALT 3657.6 m'&&value.status==='fresh'));
   assert.equal(await inputCount(),beforeReset,'Visual resync must not replay input');await snapshot('visual-resync');
   // Hold new updates again until the last real sample ages out.
   await page.evaluate(()=>{window.__osgProof.hold=true;});
   await expect(row('warning')).toContainText('Freshness: Stale',{timeout:2500});
   await safe();await snapshot('stale-feedback',true);
   await page.evaluate(()=>{window.__osgProof.hold=false;window.__osgProof.disconnect=true;for(const socket of window.__osgProof.sockets)socket.close();});
   await expect(row('warning')).toContainText('Disconnected',{timeout:2000});await expect(row('altitude')).toContainText('Disconnected');
   await snapshot('disconnected-feedback',true);
   await page.evaluate(()=>{window.__osgProof.disconnect=false;});await active();
   await safe();await snapshot('reconnected-baseline',true);
   await high();const stoppedBeforeRestart=await action('stop');assert.equal(stoppedBeforeRestart.profileSession.state,'stopped');
   assert.equal(stoppedBeforeRestart.profileSession.owner,null);
   await safe();await snapshot('native-stop',true);
   await sleep(400);await safe();await snapshot('stop-requires-apply');
   await neutral();await action('apply');await low();await high();
   const defaulted=await action('default');assert.equal(defaulted.profileSession.state,'running');assert.equal(defaulted.profileSession.appliedSnapshot.profileId,'00000000-0000-4000-8000-000000000001');
   await safe();await snapshot('switched-default',true);
   await neutral();await action('apply');await low();await high();
   const stopped=await action('stop');assert.equal(stopped.profileSession.state,'stopped');
   await safe();await snapshot('native-stop',true);
   const wire=await page.evaluate(()=>({sent:window.__osgProof.sent,replies:window.__osgProof.replies}));
   assert.ok(wire.sent.some(frame=>frame.type==='input'&&frame.changes?.some(change=>change.value===true)));
   assert.ok(wire.replies.some(frame=>frame.feedback?.values?.some(value=>value.value==='ALT 3657.6 m'&&value.provenance==='local'&&value.sourceKind==='host')));
   assert.equal(pageErrors.length,0,JSON.stringify(pageErrors));
   await action('finish');finished=true;
   assert.deepEqual(await ended,{code:0,signal:null});
   const bytes=await readFile(executable);
   await atomicJson(join(directory,'evidence.json'),{schemaVersion:1,result:'passed',recordedAt:new Date().toISOString(),nativeExecutableSha256:createHash('sha256').update(bytes).digest('hex'),browserVersion:browser.version(),simulatorTelemetry:false,source:'Real rendered browser toggle selects authored 9000/12000 ft presets; native Select → UnitConvert → Hysteresis(3000/2900) → Gate → Format → Hub WSS → compiled browser canvases.',transportFaults:'Only actual WSS feedback events were withheld and the sockets closed for stale/disconnected stages; no input or feedback frames were injected.',stages,wire,pageErrors});
   console.log('Native/browser proof evidence: '+directory);
 }catch(error){
   if(page){await page.screenshot({path:join(directory,'failure.png'),fullPage:true}).catch(()=>{});await atomicJson(join(directory,'failure.json'),{error:error.stack,pageErrors,stages,body:await page.locator('body').innerText().catch(()=>''),native:await handoff().then(({token,...safe})=>safe).catch(()=>null),wire:await page.evaluate(()=>({sent:window.__osgProof?.sent,replies:window.__osgProof?.replies})).catch(()=>null)});}
   throw error;
 }finally{
   if(!finished&&nativeExit===undefined){await action('finish').catch(()=>{});await Promise.race([ended,sleep(2000)]);}
   if(nativeExit===undefined)child.kill();
   await browser?.close();await log.close();
 }
});
