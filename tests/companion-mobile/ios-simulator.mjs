// Run only against a generated scratch project and a freshly created iOS simulator.
import assert from 'node:assert/strict';
import {execFileSync, spawn} from 'node:child_process';
import {once} from 'node:events';
import {closeSync, copyFileSync, existsSync, mkdtempSync, openSync, readFileSync,
  realpathSync, renameSync, unlinkSync, writeFileSync} from 'node:fs';
import {basename, join, sep} from 'node:path';
import {setTimeout as delay} from 'node:timers/promises';
import {parseArgs} from 'node:util';
import {withHost} from './with-host.mjs';

const options=['apple','runtime','container','vm-source','vm-scratch','service'];
const {values:args}=parseArgs({options:Object.fromEntries(options.map(name=>[name,{type:'string'}]))});
for(const key of options)assert.ok(args[key],'Missing --'+key);
const cwd=realpathSync(args.apple);
assert.ok(cwd.split(sep).includes('.research') && cwd.endsWith('/src-tauri/gen/apple'),
  'Use a disposable generated companion project under .research');
assert.match(args.runtime,/^com\.apple\.CoreSimulator\.SimRuntime\.iOS-[0-9-]+$/);
const lib=join(cwd,'../../target/aarch64-apple-ios-sim/debug/libosg_companion_lib.a');
assert.ok(existsSync(lib),'Build the simulator library with mobile-qualification first');
const base=readFileSync(join(cwd,'project.yml'),'utf8');
assert.ok(base.startsWith('name: osg-companion\n') && base.includes('  osg-companion_iOS:'));
const hook='    preBuildScripts:\n';
assert.equal(base.split(hook).length,2);
assert.doesNotMatch(base.split(hook)[1],/^\S|^  \w/m,'Unexpected target after the Tauri hook');
const dir=mkdtempSync(join(cwd,'Lifecycle-'));
const project='Qualification-'+basename(dir);
const spec=join(cwd,project+'.yml');
const file=name=>join(dir,name+'.flag');
for(const name of ['Paired.swift','Preview.swift']){
  copyFileSync(new URL('./ios/'+name,import.meta.url),join(dir,name));
}
const target=readFileSync(new URL('./ios/target.yml.in',import.meta.url),'utf8');
writeFileSync(spec,base.split(hook)[0].replace(/^name: osg-companion/,'name: '+project)
  +target.replace('__TEST_DIRECTORY__',basename(dir)));
execFileSync('xcodegen',['generate','--spec',spec],{cwd});
const sim=(...params)=>execFileSync('xcrun',['simctl',...params],{cwd,encoding:'utf8'}).trim();
const device=sim('create',project,'com.apple.CoreSimulator.SimDeviceType.iPhone-16',args.runtime);
assert.match(device,/^[0-9a-f-]{36}$/i);

async function qualify(send,interruptTransport){
  const log=openSync(join(dir,'xcode.log'),'wx',0o600);
  const proc=spawn('xcodebuild',['test','-project',project+'.xcodeproj','-scheme','Lifecycle',
    '-destination','id='+device,'-parallel-testing-enabled','NO','-derivedDataPath',join(dir,'build'),
    '-configuration','debug','CODE_SIGNING_ALLOWED=YES','CODE_SIGN_IDENTITY=-'],
    {cwd,stdio:['ignore',log,log],timeout:240000});
  closeSync(log);
  const ended=once(proc,'exit');
  function signal(name,value=true){
    writeFileSync(file(name)+'.new',JSON.stringify(value),{mode:0o600,flag:'wx'});
    renameSync(file(name)+'.new',file(name));
  }
  async function wait(name){
    while(!existsSync(file(name))){
      assert.equal(proc.exitCode,null,'XCUITest stopped before '+name);
      assert.equal(proc.signalCode,null,'XCUITest timed out');
      await delay(100);
    }
  }
  try{
    await wait('ready');
    signal('offer',await send('offer'));
    await wait('paired');
    assert.equal((await send('status')).clients[0].kind,'mobile');
    assert.equal((await send('assign')).instances[0].armed,false);
    signal('assigned');
    await wait('active');
    assert.deepEqual((await send('status')).instances,[{armed:true,connected:true}]);
    assert.ok((await send('apply')).pending);
    signal('observed');
    async function until(check,label){
      const deadline=Date.now()+7000;
      do{
        if(await check())return;
        await delay(100);
      }while(Date.now()<deadline);
      assert.fail('Timed out waiting for '+label);
    }
    async function touch(phase){
      await wait(phase+'-armed');
      await until(async()=>(await send('baseline')).neutral,phase+' neutral baseline');
      signal(phase+'-baseline');
      await wait(phase+'-touch');
      await until(async()=>(await send('touch')).accepted,phase+' button and calibrated axis');
      signal(phase+'-confirmed');
    }
    async function detached(){
      await until(async()=>(await send('detached')).detached,'host input withdrawal');
      assert.deepEqual((await send('status')).instances,[{armed:false,connected:false}]);
    }
    await touch('transport');
    interruptTransport();
    await detached();
    signal('disconnected');
    await touch('rotation');
    await wait('rotated');
    await detached();
    signal('neutral');
    await touch('background');
    await wait('home');
    await detached();
    signal('withdrawn');
    await wait('restored');
    await detached();
    await send('stop');
    signal('stopped');
    await wait('connected');
    assert.deepEqual((await send('status')).instances,[{armed:true,connected:true}]);
    await send('revoke');
    assert.ok(!(await send('status')).instances.some(instance=>instance.armed));
    signal('revoked');
    assert.equal((await ended)[0],0,'XCUITest failed');
  } finally {
    if(proc.exitCode===null && proc.signalCode===null)proc.kill();
    await ended;
    for(const path of [file('offer'),file('offer')+'.new'])if(existsSync(path))unlinkSync(path);
  }
}
try{
  console.log('Private XCUITest logs in',dir);
  sim('boot',device);
  sim('bootstatus',device,'-b');
  await withHost(args,qualify);
  console.log('Passed iOS simulator preview, pairing, Start, touch, WSS loss, rotation, background, cold reopen, offline disarm and revocation');
}finally{
  try{sim('shutdown',device);}finally{sim('delete',device);}
}
