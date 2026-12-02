// Opt-in live acceptance: running DCS telemetry -> native profile -> real
// paired browser companion feedback. Requires the running dev Cockpit and its
// enabled loopback listener; it does not fabricate telemetry or feedback.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {randomUUID,createHash,X509Certificate} from 'node:crypto';
import {connect} from 'node:tls';
import {readFile} from 'node:fs/promises';
import {nativePage,until} from '../../scripts/reactive/cdp.mjs';

const enabled=process.env.OSG_PROFILE_COMPANION_DCS_STEADY_NATIVE==='1';
const require=createRequire(import.meta.url);
const playwrightModule=process.env.OSG_PLAYWRIGHT_MODULE??'C:/Users/ivang/.cache/codex-runtimes/codex-primary-runtime/dependencies/node/node_modules/playwright';
const delay=ms=>new Promise(resolve=>setTimeout(resolve,ms));

test('real DCS altitude remains known and browser indicator feedback stays fresh',{skip:!enabled,timeout:90000},async t=>{
  const {chromium}=require(playwrightModule);
  const cockpit=await nativePage(process.env.OSG_NATIVE_CDP_URL??'http://127.0.0.1:9231');
  const nonce=randomUUID(),instanceId=`dcs-steady-${nonce}`;
  const profileName=`DCS steady browser feedback ${nonce}`;
  const request=async(command,params={})=>{
    return cockpit.evaluate(`import('/src/lib/gateway.ts').then(g=>g.gatewayRequest(${JSON.stringify({command,...params})}))`);
  };
  const companion=async(command,params={})=>(await request(command,{companion:params})).companions;
  let browser,profile,peer,assigned=false,recoverySession,primaryError;
  const cleanupErrors=[];
  let status,beforeProfile,live;
  try{
    status=await companion('companion_status');
    assert.equal(status.listener?.enabled,true,'Enable the dev companion loopback listener first');
    beforeProfile=(await request('profile_status')).profiles.profileSession;
    assert.equal(beforeProfile.state,'stopped','Recover or stop any existing profile state before this isolated live acceptance');
    assert.equal(beforeProfile.owner,null,'Stop the current profile before this isolated live acceptance');
    live=(await request('game_telemetry_inspect',{gameId:'dcs',offset:0,limit:128,search:'ALT_MSL_FT'})).gameTelemetry.games.find(row=>row.id==='dcs');
  }catch(error){
    cockpit.close();throw error;
  }
  const liveAltitude=live?.channels.find(channel=>channel.id==='common:CommonData:ALT_MSL_FT:0');
  if(live?.status!=='live'||liveAltitude?.status!=='known'||!Number.isInteger(liveAltitude.value)){
    cockpit.close();
    t.skip('Start a DCS mission with live CommonData MSL altitude telemetry, then rerun this acceptance. No profile or companion changes were made.');
    return;
  }
  try{

    const inventory=await cockpit.evaluate(`(async()=>{
      const {gatewayRequest}=await import('/src/lib/gateway.ts');
      const {ProfileInventoryClient}=await import('/src/lib/profile-inventory.ts');
      const client=new ProfileInventoryClient(async request=>(await gatewayRequest(request)).profileResources);
      const page=await client.listAll();
      const source=page.resources.find(row=>row.resourceType==='game-integration'&&row.attributes?.gameId==='dcs'&&row.attributes?.aircraftModule==='CommonData');
      if(!source)return {resources:page.resources,source:null,ports:[]};
      const details=await client.inspectAll(source.id);
      return {resources:page.resources,source,ports:details.ports};
    })()`);
    const {resources,source}=inventory;
    assert.ok(source,'DCS game integration is unavailable');
    const altitude=inventory.ports.find(port=>port.descriptor.id==='channel:common:CommonData:ALT_MSL_FT:0');
    assert.ok(altitude,'The exact CommonData MSL altitude port is unavailable');

    const offer=await companion('companion_pair_offer',{kind:'browser'});
    const pairUrl=new URL(offer.pairing.browserUrl);
    assert.ok(pairUrl.protocol==='https:'&&['127.0.0.1','localhost'].includes(pairUrl.hostname),'Pairing must use the loopback HTTPS listener');
    const spki=await new Promise((resolve,reject)=>{
      const socket=connect({host:pairUrl.hostname,port:Number(pairUrl.port),rejectUnauthorized:false},()=>{
        try{resolve(createHash('sha256').update(new X509Certificate(socket.getPeerCertificate().raw).publicKey.export({type:'spki',format:'der'})).digest('base64'));}
        catch(error){reject(error);}finally{socket.destroy();}
      });
      socket.on('error',reject);
    });
    browser=await chromium.launch({channel:process.env.OSG_BROWSER_CHANNEL??'msedge',headless:true,
      args:['--ignore-certificate-errors-spki-list='+spki]});
    const page=await browser.newPage();
    await page.addInitScript(()=>{
      window.__steadyFeedback=[];
      const Native=window.SharedWorker;
      window.SharedWorker=class extends Native{
        constructor(...args){
          super(...args);
          this.port.addEventListener('message',({data})=>{
            const frame=data?.reply?.feedback;
            if(frame){window.__steadyFeedback.push({frame,receivedAt:performance.now()});if(window.__steadyFeedback.length>256)window.__steadyFeedback.shift();}
          });
        }
      };
    });
    const priorPeers=new Set(status.host.clients.map(row=>row.companionId));
    await page.goto(pairUrl.href,{waitUntil:'domcontentloaded'});
    peer=await until(async()=>(await companion('companion_status')).host.clients.find(row=>!priorPeers.has(row.companionId)),Boolean,20000);

    const publication=JSON.parse(await readFile(new URL('../../scripts/fixtures/compiled-flight-publication.json',import.meta.url)));
    const bytes=Buffer.from(JSON.stringify(publication));
    const {uploadId}=await companion('companion_publish_begin',{size:bytes.length});
    for(let offset=0;offset<bytes.length;offset+=8192)
      await companion('companion_publish_chunk',{uploadId,offset,bytes:[...bytes.subarray(offset,offset+8192)]});
    await companion('companion_publish_commit',{uploadId,saveAsLatest:false});
    await companion('companion_assign',{companionId:peer.companionId,instanceId,publicationHash:publication.publicationHash});
    assigned=true;
    await page.getByText('Connected · panel active',{exact:true}).waitFor({timeout:20000});

    const panelInventory=await cockpit.evaluate(`(async()=>{
      const {gatewayRequest}=await import('/src/lib/gateway.ts');
      const {ProfileInventoryClient}=await import('/src/lib/profile-inventory.ts');
      const client=new ProfileInventoryClient(async request=>(await gatewayRequest(request)).profileResources);
      return (await client.listAll()).resources;
    })()`);
    const panelResource=panelInventory.find(row=>row.attributes?.companionId===peer.companionId);
    assert.ok(panelResource,'The paired browser did not appear in profile inventory');
    const panelPortInventory=await cockpit.evaluate(`(async()=>{
      const {gatewayRequest}=await import('/src/lib/gateway.ts');
      const {ProfileInventoryClient}=await import('/src/lib/profile-inventory.ts');
      const client=new ProfileInventoryClient(async request=>(await gatewayRequest(request)).profileResources);
      return (await client.inspectAll(${JSON.stringify(panelResource.id)})).ports;
    })()`);
    const lamp=panelPortInventory.find(port=>port.descriptor.id==='feedback:flight-channel-0:flight-output-0');
    assert.ok(lamp,'The published indicator feedback port is unavailable');

    const fixture=JSON.parse(await readFile(new URL('../../tests/fixtures/profiles/complete-rig.json',import.meta.url)));
    const graphNodes=fixture.processingNodes.filter(node=>['altitude-quantity','feet-to-metres','altitude-threshold'].includes(node.id));
    const threshold=graphNodes.find(node=>node.id==='altitude-threshold');
    // Keep the indicator false at every value in the supported converted range.
    // This leaves the real altitude and freshness checks independent of the
    // current aircraft altitude while still exercising hysteresis.
    threshold.operation.press=20000;threshold.operation.release=19999;
    profile=(await request('profile_create',{name:profileName})).profiles.document;
    const draft=await cockpit.evaluate(`(${async function build(data){
      const [{profileSetGameContext},{graphSelectProviderPort,graphConnect}]=await Promise.all([
        import('/src/lib/profile-game-context.ts'),import('/src/lib/profile-graph.ts')]);
      let value=profileSetGameContext({document:data.document,assignments:[]},'dcs',data.inventory);
      const gameAssignment=value.assignments.find(item=>item.sourceId===data.source.id);
      if(!gameAssignment)throw new Error('DCS CommonData integration assignment was not created');
      const gameResource=value.document.resources.find(item=>item.id===gameAssignment.resourceId);
      value=graphSelectProviderPort(value,gameResource.id,data.source.id,data.altitude,'actual-altitude-ft');
      value.document.processingNodes.push(...data.nodes);
      value=graphConnect(value,{nodeId:gameResource.id,portId:'actual-altitude-ft'},{nodeId:'altitude-quantity',portId:'raw'});
      value=graphConnect(value,{nodeId:'altitude-quantity',portId:'feet'},{nodeId:'feet-to-metres',portId:'feet'});
      value=graphConnect(value,{nodeId:'feet-to-metres',portId:'metres'},{nodeId:'altitude-threshold',portId:'altitude'});
      const companionId='browser-indicator';
      value.document.resources.push({id:companionId,name:'Browser indicator',kind:'companion',required:true,ports:[{...data.lamp.descriptor,id:'lamp'}]});
      value.document.companionAssignments.push({resourceId:companionId,publicationHash:data.publicationHash});
      value.assignments.push({resourceId:companionId,sourceId:data.panelResourceId,ports:[{profilePortId:'lamp',observedPortId:data.lamp.descriptor.id,expectedContractHash:data.lamp.contractHash}]});
      value=graphConnect(value,{nodeId:'altitude-threshold',portId:'warning'},{nodeId:companionId,portId:'lamp'});
      return value;
    }.toString()})(${JSON.stringify({document:profile,inventory:resources,source,altitude,nodes:graphNodes,lamp,panelResourceId:panelResource.id,publicationHash:publication.publicationHash})})`);
    profile=(await request('profile_editor_save',{document:draft.document,assignments:draft.assignments,expectedRevision:profile.revision})).profiles.document;
    // Keep the session from this activation when the gateway rejects takeover.
    // A thrown CDP evaluation would otherwise discard the recovery receipt.
    const application=await cockpit.evaluate(`(async()=>{
      const {gatewayRequest}=await import('/src/lib/gateway.ts');
      try{
        const state=await gatewayRequest(${JSON.stringify({command:'profile_apply',id:profile.id,expectedRevision:profile.revision,gameId:'dcs',expectedActiveOwner:null})});
        return {session:state.profiles.profileSession};
      }catch(error){
        const status=error.state?.profiles?.profileSession??(await gatewayRequest({command:'profile_status'})).profiles.profileSession;
        return {error:error.message,session:status};
      }
    })()`);
    const session=application.session;
    if(application.error){
      if(session?.state==='recovery-needed'&&session.owner===null&&session.fault===application.error)recoverySession=session;
      throw new Error(application.error);
    }
    if(session.state==='recovery-needed'){
      recoverySession=session;
      throw new Error(`DCS activation did not reach a steady session: ${session.fault??'native profile recovery is required'}`);
    }
    assert.equal(session.state,'running');assert.equal(session.owner?.profileId,profile.id);
    await page.getByText('Connected · panel active',{exact:true}).waitFor({timeout:15000});

    const owner=session.owner;
    const maxAge=lamp.descriptor.contract.freshnessMs;
    assert.ok(Number.isFinite(maxAge)&&maxAge>0,'Indicator feedback must advertise a finite freshness limit');
    const sampleAt=async()=>{
      const state=await request('profile_runtime_inspect',{owner,nodeId:'altitude-quantity'});
      const raw=state.profileInspection.ports.find(port=>port.endpoint.portId==='raw')?.sample;
      const output=await page.evaluate(maxAge=>{
        const samples=window.__steadyFeedback.flatMap(item=>item.frame.values.map(value=>({value,receivedAt:item.receivedAt})))
          .filter(row=>row.value.channelId==='flight-channel-0');
        const latest=samples.at(-1);
        return {latest,now:performance.now(),maxAge,body:document.body.innerText};
      },maxAge);
      return {raw,output};
    };
    const first=await until(sampleAt,value=>value.raw?.status==='known'&&value.output.latest?.value.status==='fresh',15000);
    const altitudeValue=first.raw.value?.kind==='scalar'?first.raw.value.value:undefined;
    assert.ok(Number.isInteger(altitudeValue)&&altitudeValue>=0&&altitudeValue<=65535,'DCS altitude must be an actual known integer sample');
    assert.equal(first.output.latest.value.value,false,'A known altitude below the conservative hysteresis ceiling must leave the indicator false');
    const stableAltitude=altitudeValue;
    const started=Date.now();let observations=0;
    while(Date.now()-started<5000){
      const {raw,output}=await sampleAt();
      assert.equal(raw?.status,'known','The real DCS altitude source must remain known throughout the steady interval');
      assert.equal(raw.value?.kind,'scalar');
      assert.ok(Number.isInteger(raw.value.value)&&raw.value.value>=0&&raw.value.value<=65535,'The reported altitude must remain a real in-range integer');
      assert.equal(raw.value.value,stableAltitude,'The actual DCS altitude source must remain stable during the observation window');
      const latest=output.latest;
      assert.ok(latest,'The browser must continue receiving actual indicator feedback');
      assert.equal(latest.value.status,'fresh','Browser indicator feedback must remain fresh');
      assert.equal(latest.value.value,false,'Hysteresis output should remain false above the supported altitude range');
      const effectiveAge=latest.value.sourceAgeMs+(output.now-latest.receivedAt);
      assert.ok(Number.isFinite(effectiveAge)&&effectiveAge<maxAge,`Browser effective feedback age ${effectiveAge}ms must stay below ${maxAge}ms`);
      observations++;await delay(200);
    }
    assert.ok(observations>=20,'Collect at least 20 real steady-state observations');
    assert.match(first.output.body,/Connected · panel active/);
    assert.equal(await page.locator('main canvas').count(),1,'The actual browser panel must render its compiled canvas');
  }catch(error){
    primaryError=error;
  }finally{
    const cleanup=async work=>{try{await work();}catch(error){cleanupErrors.push(error);}};
    if(profile){
      await cleanup(async()=>{
        const session=(await request('profile_status')).profiles.profileSession;
        if(session.owner?.profileId===profile.id)await request('profile_stop');
        else if(recoverySession&&session.state==='recovery-needed'&&session.owner===null){
          assert.deepEqual(session,recoverySession,'Recovery state changed after the test profile activation');
          await request('profile_recover');
        }
      });
      await cleanup(async()=>{
        await until(async()=>(await request('profile_status')).profiles.profileSession,
          session=>session.state==='stopped'&&session.owner===null,10000);
        const current=(await request('profile_get',{id:profile.id})).profiles.document;
        await request('profile_delete',{id:profile.id,expectedRevision:current.revision});
      });
    }
    if(peer&&assigned)await cleanup(()=>companion('companion_unassign',{instanceId}));
    if(peer)await cleanup(()=>companion('companion_revoke',{companionId:peer.companionId}));
    try{await browser?.close();}catch(error){cleanupErrors.push(error);}
    cockpit.close();
  }
  if(cleanupErrors.length)throw new AggregateError(primaryError?[primaryError,...cleanupErrors]:cleanupErrors,'DCS steady companion acceptance cleanup failed');
  if(primaryError)throw primaryError;
});
