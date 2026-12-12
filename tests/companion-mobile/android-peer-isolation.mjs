// Two distinct development installs use one loopback gateway and one active input-only profile.
import assert from 'node:assert/strict';
import {setTimeout as delay} from 'node:timers/promises';
import {withHost} from './with-host.mjs';

export async function qualifyPeers({args,primary,secondary,app,webview,arm,pair,until,passed}){
  // Both isolated ADB reverse listeners target the same endpoint. Roll back
  // a partial install if the reverse mapping on the other AVD fails.
  const forwarded=new Set();
  function reverse(...command){
    const cleanup=()=>{
      for(const device of forwarded){
        device.adb('reverse','--remove',command[2]);
        forwarded.delete(device);
      }
    };
    if(command[1]==='--remove')return cleanup();
    try{
      for(const device of [primary,secondary]){
        device.adb(...command);
        forwarded.add(device);
      }
    }catch(error){cleanup();throw error;}
  }
  await withHost(args,async send=>{
    assert.equal((await send('peers')).ready,true);
    const peers=async(command='state')=>(await send(command)).peers;
    const matches=(p,sample)=>p.armed&&p.connected&&p.paired&&p.sample===sample;
    const onBoth=async(a,b,label)=>until(async()=>{
      const [left,right]=await peers();
      return matches(left,a)&&matches(right,b);
    },label);
    await webview(async right=>{
      let survivorEpoch;
      async function survivor(){
        const current=await right.status();
        assert.equal(current.phase,'armed');
        assert.equal(current.epoch,survivorEpoch);
        assert.equal(await right.session(),'Remote panel active');
      }
      async function isolated(revoked){
        await until(async()=>{
          const [left,rightState]=await peers();
          assert.ok(rightState.sameSession&&matches(rightState,'neutral'),'Unaffected peer changed');
          return !left.connected&&!left.armed&&left.paired===!revoked&&left.sample==='detached';
        },'left lease withdrawn without disturbing the right profile');
        // Observe through multiple lease intervals. Never reconnect the survivor.
        for(let i=0;i<8;i++){
          await delay(250);
          await survivor();
          const [left,rightState]=await peers();
          assert.ok(!left.connected&&!left.armed&&left.sample==='detached');
          assert.ok(rightState.sameSession&&matches(rightState,'neutral'));
        }
      }
      await webview(async left=>{
        for(const [ui,name] of [[left,'OSG Peer A'],[right,'OSG Peer B']]){
          await pair(ui,send,name);
          assert.equal((await send('assign')).assigned,true);
          await arm(ui);
        }
        passed('Separate protected mobile credentials and two instances of one compiled panel');
        assert.ok((await send('apply')).pending);
        for(const ui of [left,right])await until(async()=>/Disarmed/.test(await ui.session()),'Apply retirement');
        await Promise.all([arm(left),arm(right)]);
        await onBoth('neutral','neutral','both applied profile baselines');
        const checkpoint=await peers('checkpoint');
        assert.ok(checkpoint.every(p=>p.sameSession&&matches(p,'neutral')));
        survivorEpoch=(await right.status()).epoch;
        passed('One applied profile with independently routed neutral baselines');
        await left.click('','.compiled-hit');
        await onBoth('active','neutral','left-only button and axis');
        passed('Left touch changes only its own profile branch');
      },primary);
      await primary.background('shell','am','force-stop',app);
      await isolated(false);
      await right.click('','.compiled-hit');
      await until(async()=>{
        const [missing,live]=await peers();
        assert.ok(!missing.connected&&missing.paired&&missing.sample==='detached');
        return live.sameSession&&matches(live,'active');
      },'surviving profile input while the first app is stopped');
      await survivor();
      passed('Abrupt process loss withdraws only the failed peer and keeps the survivor responsive');
      await webview(async left=>{
        assert.ok((await left.status()).paired);
        assert.match(await left.session(),/Disarmed/);
        await arm(left);
        await onBoth('neutral','active','fresh baseline after process death without disturbing the survivor');
        const [fresh,retained]=await peers();
        assert.ok(fresh.freshSession&&retained.sameSession);
        await survivor();
        passed('Cold reconnect requires explicit Start and does not replay the previous touch');
        await left.click('','.compiled-hit');
        await onBoth('active','active','fresh input alongside the survivor');
        const guarded=await peers('check-ownership');
        assert.ok(matches(guarded[0],'active')&&matches(guarded[1],'active')&&guarded[1].sameSession);
        await survivor();
        passed('Active profile prevents independent revocation and preserves both input routes');

        // Deliberately release profile ownership and obtain new leases for the
        // standalone assignment checks. Keep the same host and mobile credentials.
        await peers('stop');
        for(const ui of [left,right])await until(async()=>/Disarmed/.test(await ui.session()),'profile Stop');
        await Promise.all([arm(left),arm(right)]);
        await onBoth('neutral','neutral','both standalone panel baselines');
        assert.ok((await peers('checkpoint')).every(p=>p.sameSession&&matches(p,'neutral')));
        survivorEpoch=(await right.status()).epoch;
        await left.click('','.compiled-hit');
        await onBoth('active','neutral','active left source before revocation');
        await peers('revoke');
        await until(async()=>/Disarmed/.test(await left.session()),'revoked client disarm');
        await isolated(true);
        passed('Revocation removes one credential and its live inputs without retiring its peer');
        await right.click('','.compiled-hit');
        await until(async()=>{
          const [removed,live]=await peers();
          assert.ok(!removed.paired&&!removed.armed&&removed.sample==='detached');
          return live.sameSession&&matches(live,'active');
        },'fresh surviving button and calibrated axis after revocation');
        await survivor();
        passed('Survivor accepts a fresh touch under its original standalone lease');
        await right.click('Disconnect');
        await until(async()=>(await peers()).every(p=>!p.armed&&p.sample==='detached'),'final input release');
        passed('Explicit disconnect leaves neither branch with known inputs');
      },primary);
    },secondary);
  },reverse);
}
