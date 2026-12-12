// Drive the debug WebView of a private Android emulator against a Linux VM host.
// The VM owns the isolated database and WSS listener. No developer profile is used.
import assert from 'node:assert/strict';
import {execFile,execFileSync} from 'node:child_process';
import {createHash} from 'node:crypto';
import {once} from 'node:events';
import {readFileSync, realpathSync} from 'node:fs';
import {basename, sep} from 'node:path';
import {withHost} from './with-host.mjs';
import {setTimeout as delay} from 'node:timers/promises';
import {parseArgs,promisify} from 'node:util';

const options=['serial','adb-port','apk','container','vm-source','vm-scratch','service'];
const {values:args}=parseArgs({options:Object.fromEntries([...options,'peer'].map(name=>[name,{type:'string'}]))});
for(const name of options)assert.ok(args[name], 'Missing --'+name);
assert.match(args['adb-port'],/^\d+$/);
const adbPort=Number(args['adb-port']);
assert.ok(adbPort>1023&&adbPort<=65535&&adbPort!==5037,'A dedicated ADB server is required');
const app='org.opensimgear.companion';
const apk=realpathSync(args.apk);
assert.ok(apk.split(sep).includes('.research')&&basename(apk)==='app-universal-debug.apk');
function target(serial){
  assert.match(serial,/^emulator-[0-9]+$/);
  const adb=(...command)=>execFileSync('adb',['-P',String(adbPort),'-s',serial,...command],
    {encoding:'utf8',timeout:45000}).trim();
  // Cold launches can exceed the host lease. Leave the loopback transport
  // free to service the other AVD while Android starts this process.
  const background=async (...command)=>(await promisify(execFile)('adb',
    ['-P',String(adbPort),'-s',serial,...command],{encoding:'utf8',timeout:45000})).stdout.trim();
  return {adb,background,shell:(...command)=>adb('shell',...command)};
}
const primary=target(args.serial);
const {adb,shell}=primary;
function verifyEmulator({adb,shell}){
  assert.equal(shell('getprop','ro.boot.qemu'),'1');
  const avd=adb('emu','avd','name').split(/\s/)[0];
  assert.match(avd,/^osg-[a-zA-Z0-9_.-]+$/);
  const path=realpathSync(adb('emu','avd','path').split(/\r?\n/)[0]);
  assert.ok(path.split(sep).includes('.research')&&basename(path)===avd+'.avd',
    'Only dedicated test AVDs in .research are supported');
  assert.equal(shell('getprop','sys.boot_completed'),'1');
  assert.equal(shell('pm','list','packages','--user','0',app),'','Use a fresh emulator without this app');
  return path;
}

async function until(read,label,timeout=15000){
  const end=Date.now()+timeout;
  do {
    const value=await read();
    if(value)return value;
    await delay(100);
  } while(Date.now()<end);
  throw Error('Timed out waiting for '+label);
}

async function webview(run,{background}=primary){
  await background('shell','am','start','-W','-n',app+'/.MainActivity');
  const pid=await background('shell','pidof',app);
  assert.match(pid,/^\d+$/);
  const port=await background('forward','tcp:0','localabstract:webview_devtools_remote_'+pid);
  let ws;
  try{
    const tab=await until(async()=>{
      try{
        const list=await (await fetch('http://127.0.0.1:'+port+'/json/list',{signal:AbortSignal.timeout(1000)})).json();
        return list.find(item=>item.type==='page'&&new URL(item.url).hostname==='tauri.localhost');
      }catch{return false;}
    },'app WebView');
    ws=new WebSocket(tab.webSocketDebuggerUrl);
    await once(ws,'open',{signal:AbortSignal.timeout(5000)});
    let sequence=0;
    async function call(method,params){
      const id=++sequence;
      ws.send(JSON.stringify({id,method,params}));
      const signal=AbortSignal.timeout(7000);
      while(true){
        const [message]=await once(ws,'message',{signal});
        const data=JSON.parse(message.data);
        if(data.id!==id)continue;
        if(data.error)throw Error('WebView command failed: '+method);
        return data.result;
      }
    }
    async function evaluate(expression){
      const response=await call('Runtime.evaluate',{expression,returnByValue:true,awaitPromise:true});
      if(response.exceptionDetails)throw Error('WebView evaluation failed');
      return response.result.value;
    }
    const phase=()=>evaluate("document.querySelector('.connection-card .pill')?.textContent");
    const session=()=>evaluate("document.querySelector('.session-label strong')?.textContent");
    const waitPhase=name=>until(async()=>await phase()===name,'UI phase '+name);
    async function click(label,selector='button:not(:disabled)',cancel=false){
      const point=await until(()=>evaluate(`(async()=>{
        const label=${JSON.stringify(label)};
        const button=[...document.querySelectorAll(${JSON.stringify(selector)})].find(
          item=>!label||item.textContent.trim().replace(/[↗■]$/,'')===label);
        if(!button)return false;
        button.scrollIntoView({block:'center',inline:'center',behavior:'instant'});
        await new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)));
        const rect=button.getBoundingClientRect();
        const x=rect.left+rect.width/2,y=rect.top+rect.height/2;
        if(!button.contains(document.elementFromPoint(x,y)))return false;
        if(label){
          window.activationSeen=false;
          button.addEventListener('click',()=>window.activationSeen=true,{once:true});
        }
        return {x:x-visualViewport.offsetLeft,y:y-visualViewport.offsetTop};
      })()`),'button '+label);
      const touchPoints=cancel?[{...point,id:1},{...point,id:2,x:point.x+1}]:[point];
      await call('Input.dispatchTouchEvent',{type:'touchStart',touchPoints});
      await call('Input.dispatchTouchEvent',{type:cancel?'touchCancel':'touchEnd',touchPoints:[]});
      // Separate taps so WebView never treats successive actions as a zoom gesture.
      await delay(350);
      if(label&&!await evaluate('window.activationSeen')){
        console.error('Viewport',point,await evaluate(`({
          width:innerWidth,height:innerHeight,x:visualViewport.offsetLeft,y:visualViewport.offsetTop,
          scale:visualViewport.scale,visualWidth:visualViewport.width,visualHeight:visualViewport.height,
          scrollWidth:document.documentElement.scrollWidth
        })`));
        throw Error('Button tap was not delivered to '+label);
      }
    }
    // Keep diagnostics credential-free. Pairing offers and sealed records never enter the receipt.
    const status=()=>evaluate(`window.__TAURI_INTERNALS__.invoke('companion_client_request',
      {request:{type:'status'}}).then(s=>({phase:s.phase,epoch:s.epoch,paired:!!s.pairedHost,
      protected:s.protectedStoreAvailable,authenticated:s.authenticationAvailable,
      storageError:!!s.storageError,assignments:s.assignments?.length,ack:s.ack?.ackStage,
      reason:['busy','expired','obsolete','stale','already','unavailable','auth','budget',
        'timeout','timed out','closed','reset','superseded','invalid','denied','missing','rejected',
        'unexpected eof','eof','handshake','would block','refused','aborted','TLS','socket']
        .find(key=>s.lastError?.toLowerCase().includes(key.toLowerCase()))}))`);
    await until(async()=>{const name=await phase();return name&&name!=='BROWSER PREVIEW'&&name!=='INITIALIZING';},
      'native protected storage');
    try{await run({evaluate,call,click,status,phase,session,waitPhase});}
    catch(error){
      console.error('Last native status',await status().catch(()=>null));
      console.error('Last WebView state',await evaluate("({visible:document.visibilityState,focus:document.hasFocus(),compiled:!!document.querySelector('.compiled-panel')})").catch(()=>null));
      throw error;
    }
  }finally{
    ws?.close();
    await background('forward','--remove','tcp:'+port);
  }
}

const checks=[];
function passed(name){
  checks.push(name);
  console.error('PASS',name);
}
async function arm(ui){
  if(!await ui.evaluate("!!document.querySelector('.connection-actions select')?.value")){
    await ui.click('Refresh assignments');
    await ui.waitPhase('PAIRED');
  }
  await until(()=>ui.evaluate("!!document.querySelector('.connection-actions select')?.value"),'available assignment');
  await ui.click('Connect');
  await ui.waitPhase('READY');
  assert.match(await ui.session(),/Disarmed/);
  await until(()=>ui.evaluate(`(()=>{
    const canvas=document.querySelector('.compiled-panel canvas');
    return canvas&&canvas.getContext('2d').getImageData(0,0,canvas.width,canvas.height).data.some(value=>value);
  })()`),'rendered compiled pixels');
  assert.equal(await ui.evaluate("document.querySelectorAll('.compiled-hit').length"),0);
  const ready=await ui.status();
  await ui.click('Start panel');
  await ui.waitPhase('ARMED');
  await until(async()=>await ui.session()==='Remote panel active','active panel');
  await delay(800);
  assert.equal((await ui.status()).phase,'armed');
  return ready.epoch;
}
async function connect(ui,send,profile=true){
  const epoch=await arm(ui);
  assert.ok((await send('status')).instances[0].armed);
  if(profile)await until(async()=>(await send('baseline')).neutral,'neutral profile baseline');
  return epoch;
}
async function inactive(send){
  await until(async()=>!(await send('status')).instances.some(instance=>instance.armed),'host disarm');
  await until(async()=>(await send('detached')).detached,'profile neutralization');
}

async function pair(ui,send,name){
  const initial=await ui.status();
  assert.ok(initial.protected&&initial.authenticated&&!initial.paired&&!initial.storageError);
  assert.equal(await ui.session(),'Disarmed');
  passed(name+' fresh installation with protected storage and disabled inputs');
  const offer=await send('offer');
  assert.equal(offer.code.length,8);
  await ui.evaluate(`(()=>{
    const fields=document.querySelectorAll('.pairing-form input');
    const values=${JSON.stringify([name,offer.endpoint,offer.code])};
    fields.forEach((field,index)=>{
      field.value=values[index];
      field.dispatchEvent(new Event('input',{bubbles:true}));
    });
  })()`);
  await ui.click('Pair with Cockpit');
  await ui.waitPhase('PAIRED');
}

async function qualify(send,interruptTransport){
  await webview(async ui=>{
    await pair(ui,send,'OSG Android VM');
    assert.equal((await send('status')).clients[0].kind,'mobile');
    await send('assign');
    passed('Native short-code WSS pairing and assignment');
    const firstEpoch=await connect(ui,send,false);
    passed('Compiled flight panel and explicit activation');
    assert.ok((await send('apply')).pending);
    await until(async()=>/Disarmed/.test(await ui.session()),'prior session retired by Apply');
    const epoch=await connect(ui,send);
    assert.notEqual(epoch,firstEpoch);
    passed('Applying a profile requires a fresh neutral session and explicit Start');
    await ui.evaluate(`(()=>{
      window.canceledTouches=0;
      document.querySelector('.compiled-hit').addEventListener('pointercancel',()=>window.canceledTouches++);
    })()`);
    await ui.click('','.compiled-hit',true);
    assert.equal(await ui.evaluate('window.canceledTouches'),2);
    assert.equal(await ui.evaluate("document.querySelectorAll('.event-log code').length"),0);
    assert.ok((await send('baseline')).neutral);
    passed('Two simultaneous cancelled touches leave native profile inputs neutral');
    await ui.click('','.compiled-hit');
    await until(async()=>(await send('touch')).accepted,'typed button and axis values in the active profile');
    passed('WebView touch reaches the active host profile as a button and calibrated axis');
    shell('input','keyevent','KEYCODE_HOME');
    await inactive(send);
    shell('am','start','-W','-n',app+'/.MainActivity');
    await until(async()=>/Disarmed/.test(await ui.session()),'resume disarmed');
    assert.ok((await ui.status()).paired);
    passed('Backgrounding stops the host lease and resumes disarmed');
    assert.notEqual(await connect(ui,send),epoch);
    passed('New session and explicit rearm');
    const rotation=shell('wm','user-rotation');
    assert.match(rotation,/^(free|lock [0-3])$/);
    const landscape=await ui.evaluate("innerWidth>innerHeight");
    try{
      shell('wm','user-rotation','lock',landscape?'0':'1');
      await until(async()=>await ui.evaluate("innerWidth>innerHeight")!==landscape,'screen rotation');
      await inactive(send);
      assert.match(await ui.session(),/Disarmed/);
    }finally{
      shell('wm','user-rotation',...rotation.split(' '));
    }
    await until(async()=>await ui.evaluate("innerWidth>innerHeight")===landscape,'restored orientation');
    await ui.waitPhase('DISCONNECTED');
    passed('Rotation stops the lease and clears all mapped inputs');
    const beforeLoss=await connect(ui,send);
    interruptTransport();
    await inactive(send);
    await until(async()=>/Disarmed/.test(await ui.session()),'transport loss disarm');
    await ui.click('Disconnect');
    await ui.waitPhase('DISCONNECTED');
    assert.notEqual(await connect(ui,send),beforeLoss);
    passed('WSS interruption drops mapped inputs and requires a new session');
    try{
      shell('input','keyevent','KEYCODE_SLEEP');
      await inactive(send);
    }finally{
      shell('input','keyevent','KEYCODE_WAKEUP');
      shell('wm','dismiss-keyguard');
    }
    await until(()=>ui.evaluate("document.hasFocus()&&document.visibilityState==='visible'"),'foreground after wake');
    assert.match(await ui.session(),/Disarmed/);
    passed('Display sleep clears profile inputs and wake stays disarmed');
    await connect(ui,send);
  });
  shell('am','force-stop',app);
  await inactive(send);
  assert.match(adb('install','-r',apk),/Success/);
  await webview(async ui=>{
    const restored=await ui.status();
    assert.ok(restored.paired&&restored.protected&&!restored.storageError);
    assert.match(await ui.session(),/Disarmed/);
    passed('Process death and same-build reinstall restore pairing disarmed');
    await ui.click('Open offline');
    await until(async()=>/Offline view.*Disarmed/.test(await ui.session()),'disarmed offline panel');
    await until(()=>ui.evaluate("!!document.querySelector('.compiled-panel')"),'restored compiled panel');
    passed('Durable offline panel remains disarmed');
    await send('stop');
    await connect(ui,send,false);
    await send('revoke');
    await until(async()=>/Disarmed/.test(await ui.session()),'revocation disarm');
    assert.ok(!(await send('status')).instances.some(instance=>instance.armed));
    passed('Host revocation disarms active client');
  });
}

const secondary=args.peer?target(args.peer):null;
const devices=secondary?[primary,secondary]:[primary];
assert.equal(new Set(devices.map(verifyEmulator)).size,devices.length,'Each peer requires a distinct private AVD');
const installed=[];
try{
  for(const device of devices){
    assert.match(device.adb('install',apk),/Success/);
    installed.push(device);
  }
  if(secondary){
    const {qualifyPeers}=await import('./android-peer-isolation.mjs');
    await qualifyPeers({args,primary,secondary,app,webview,arm,pair,until,passed});
  }else await withHost(args,qualify,adb);
  console.log(JSON.stringify({androidApi:shell('getprop','ro.build.version.sdk'),
    abi:shell('getprop','ro.product.cpu.abi'),apkSha256:createHash('sha256').update(readFileSync(apk)).digest('hex'),
    installations:devices.length,checks,releaseQualified:false}));
}finally{
  // Only this fixture's fresh installs are removed.
  const failures=[];
  for(const device of installed){
    try{assert.match(device.adb('uninstall',app),/Success/);}
    catch(error){failures.push(error);}
  }
  if(failures.length)throw new AggregateError(failures,'Removing temporary installations failed');
}
