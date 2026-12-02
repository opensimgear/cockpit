// Opt in against the running dev Cockpit and a real AH/MH-6J mission. Nothing
// here injects telemetry, profile samples, browser feedback or rendered pixels.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {randomUUID} from 'node:crypto';
import {readFile} from 'node:fs/promises';
import {setTimeout as delay} from 'node:timers/promises';
import {nativePage,until} from '../../scripts/reactive/cdp.mjs';
import {verifiedServerKey} from './native/browser-trust.mjs';
import {compileDcsTextPanel} from './dcs-text-panel-fixture.mjs';

const enabled=process.env.OSG_PROFILE_COMPANION_DCS_TEXT_NATIVE==='1';
test('real AH/MH-6J number formatter reaches paired compiled text and indicator pixels',{skip:!enabled,timeout:180000},async t=>{
  const {chromium}=createRequire(import.meta.url)(process.env.OSG_PLAYWRIGHT_MODULE??'C:/Users/ivang/.cache/codex-runtimes/codex-primary-runtime/dependencies/node/node_modules/playwright');
  const cockpit=await nativePage(process.env.OSG_NATIVE_CDP_URL??'http://127.0.0.1:9231');
  const request=async(command,params={})=>cockpit.evaluate(`import('/src/lib/gateway.ts').then(g=>g.gatewayRequest(${JSON.stringify({command,...params})}))`);
  const companion=async(command,params={})=>(await request(command,{companion:params})).companions;
  const instanceId='dcs-text-'+randomUUID();
  let browser,profile,peer,assigned=false,recoverySession,primaryError;
  const cleanupErrors=[];
  try{
    const status=await companion('companion_status'),before=(await request('profile_status')).profiles.profileSession;
    assert.equal(status.listener?.enabled,true,'Enable the loopback companion listener first');
    assert.equal(before.state,'stopped','Stop any profile before running this isolated acceptance');assert.equal(before.owner,null);
    const live=(await request('game_telemetry_inspect',{gameId:'dcs',offset:0,limit:128,search:'ALT_MSL_FT'})).gameTelemetry.games.find(row=>row.id==='dcs');
    const raw=live?.channels.find(channel=>channel.id==='common:CommonData:ALT_MSL_FT:0');
    if(live?.status!=='live'||raw?.status!=='known'){
      t.skip('Start a real AH/MH-6J DCS mission with known CommonData altitude; no profile or pairing was changed.');return;
    }
    assert.match(JSON.stringify(live.context),/(?:AH|MH)-6J/i,'This acceptance requires the actual AH/MH-6J aircraft');
    const inventory=await cockpit.evaluate(`(async()=>{
      const {gatewayRequest}=await import('/src/lib/gateway.ts');const {ProfileInventoryClient}=await import('/src/lib/profile-inventory.ts');
      const client=new ProfileInventoryClient(async request=>(await gatewayRequest(request)).profileResources),resources=(await client.listAll()).resources;
      const source=resources.find(row=>row.resourceType==='game-integration'&&row.attributes?.gameId==='dcs'&&row.attributes?.aircraftModule==='CommonData');
      return {resources,source,ports:source?(await client.inspectAll(source.id)).ports:[]};
    })()`);
    const altitude=inventory.ports.find(port=>port.descriptor.id==='channel:common:CommonData:ALT_MSL_FT:0');assert.ok(altitude);
    const fixture=await compileDcsTextPanel('dcs-text-'+randomUUID());
    const bytes=Buffer.from(JSON.stringify(fixture.upload)),{uploadId}=await companion('companion_publish_begin',{size:bytes.length});
    for(let offset=0;offset<bytes.length;offset+=8192)await companion('companion_publish_chunk',{uploadId,offset,bytes:[...bytes.subarray(offset,offset+8192)]});
    await companion('companion_publish_commit',{uploadId,saveAsLatest:false});
    const offer=await companion('companion_pair_offer',{kind:'browser'}),url=new URL(offer.pairing.browserUrl);
    assert.equal(url.protocol,'https:');assert.ok(['127.0.0.1','localhost'].includes(url.hostname));
    const spki=await verifiedServerKey(url.href,(await companion('companion_browser_certificate')).certificatePem);
    browser=await chromium.launch({channel:process.env.OSG_BROWSER_CHANNEL??'msedge',headless:true,args:['--ignore-certificate-errors-spki-list='+spki]});
    const page=await browser.newPage();
    await page.addInitScript(()=>{
      window.__dcsTextFeedback=[];const Native=window.SharedWorker;
      window.SharedWorker=class extends Native{constructor(...args){super(...args);this.port.addEventListener('message',({data})=>{
        const frame=data?.reply?.feedback;if(frame){window.__dcsTextFeedback.push({frame,receivedAt:performance.now()});if(window.__dcsTextFeedback.length>128)window.__dcsTextFeedback.shift();}
      });}};
    });
    const peers=new Set(status.host.clients.map(row=>row.companionId));await page.goto(url.href,{waitUntil:'domcontentloaded'});
    peer=await until(async()=>(await companion('companion_status')).host.clients.find(row=>!peers.has(row.companionId)),Boolean,20000);
    await companion('companion_assign',{companionId:peer.companionId,instanceId,publicationHash:fixture.upload.publicationHash});assigned=true;
    await page.getByText('Connected · panel active',{exact:true}).waitFor({timeout:20000});
    const panel=await cockpit.evaluate(`(async()=>{
      const {gatewayRequest}=await import('/src/lib/gateway.ts');const {ProfileInventoryClient}=await import('/src/lib/profile-inventory.ts');
      const client=new ProfileInventoryClient(async request=>(await gatewayRequest(request)).profileResources);
      const resource=(await client.listAll()).resources.find(row=>row.attributes?.companionId===${JSON.stringify(peer.companionId)});
      return {resource,ports:resource?(await client.inspectAll(resource.id)).ports:[]};
    })()`);
    const textPort=panel.ports.find(port=>port.descriptor.id===fixture.feedback.altitude.portId),lamp=panel.ports.find(port=>port.descriptor.id===fixture.feedback.warning.portId);
    assert.ok(textPort,'Formatted text feedback port must be published');assert.ok(lamp,'Indicator feedback port must be published');
    const rig=JSON.parse(await readFile(new URL('../fixtures/profiles/complete-rig.json',import.meta.url)));
    const nodes=rig.processingNodes.filter(node=>['altitude-quantity','feet-to-metres','altitude-threshold','altitude-format'].includes(node.id));
    // Keep the indicator visibly lit at the parked helicopter's altitude.
    // Mission exit must then change both canvases.
    Object.assign(nodes.find(node=>node.id==='altitude-threshold').operation,{
      comparison:'less-equal',press:19000,release:19001,
    });
    nodes.find(node=>node.id==='altitude-format').outputs[0].contract.schema.maxBytes=16;
    profile=(await request('profile_create',{name:'Actual AH/MH-6J text '+randomUUID()})).profiles.document;
    const draft=await cockpit.evaluate(`(${async function build(data){
      const [{profileSetGameContext},{graphSelectProviderPort,graphConnect},{processingDerivedNode}]=await Promise.all([import('/src/lib/profile-game-context.ts'),import('/src/lib/profile-graph.ts'),import('/src/lib/profile-transform-drafts.ts')]);
      let value=profileSetGameContext({document:data.document,assignments:[]},'dcs',data.inventory.resources);
      const assignment=value.assignments.find(item=>item.sourceId===data.inventory.source.id),resource=value.document.resources.find(row=>row.id===assignment?.resourceId);
      if(!resource)throw Error('CommonData game assignment was not created');
      value=graphSelectProviderPort(value,resource.id,data.inventory.source.id,data.altitude,'actual-altitude-ft');value.document.processingNodes.push(...data.nodes.map(node=>node.operation.kind==='format'?processingDerivedNode(node):node));
      const connect=(from,fromPort,to,toPort)=>{value=graphConnect(value,{nodeId:from,portId:fromPort},{nodeId:to,portId:toPort});};
      connect(resource.id,'actual-altitude-ft','altitude-quantity','raw');connect('altitude-quantity','feet','feet-to-metres','feet');
      connect('feet-to-metres','metres','altitude-threshold','altitude');connect('feet-to-metres','metres','altitude-format','metres');
      value.document.resources.push({id:'browser-feedback',name:'Actual compiled altitude',kind:'companion',required:true,ports:[{...data.text.descriptor,id:'text'},{...data.lamp.descriptor,id:'lamp'}]});
      value.document.companionAssignments.push({resourceId:'browser-feedback',publicationHash:data.publicationHash});
      value.assignments.push({resourceId:'browser-feedback',sourceId:data.panelId,ports:[data.text,data.lamp].map((port,index)=>({profilePortId:index?'lamp':'text',observedPortId:port.descriptor.id,expectedContractHash:port.contractHash}))});
      connect('altitude-threshold','warning','browser-feedback','lamp');connect('altitude-format','text','browser-feedback','text');return value;
    }.toString()})(${JSON.stringify({document:profile,inventory,altitude,nodes,text:textPort,lamp,panelId:panel.resource.id,publicationHash:fixture.upload.publicationHash})})`);
    profile=(await request('profile_editor_save',{document:draft.document,assignments:draft.assignments,expectedRevision:profile.revision})).profiles.document;
    const applied=await cockpit.evaluate(`(async()=>{const {gatewayRequest}=await import('/src/lib/gateway.ts');try{return {session:(await gatewayRequest(${JSON.stringify({command:'profile_apply',id:profile.id,expectedRevision:profile.revision,gameId:'dcs',expectedActiveOwner:null})})).profiles.profileSession};}catch(error){return {error:error.message,session:error.state?.profiles?.profileSession??(await gatewayRequest({command:'profile_status'})).profiles.profileSession};}})()`);
    if(applied.session?.state==='recovery-needed')recoverySession=applied.session;
    assert.equal(applied.error,undefined,applied.error);assert.equal(applied.session.state,'running');assert.equal(applied.session.owner?.profileId,profile.id);
    const owner=applied.session.owner;
    const sample=async()=>{
      const report=(await request('profile_runtime_inspect',{owner,nodeId:'altitude-format'})).profileInspection;
      const formatted=report.ports.find(port=>port.endpoint.portId==='text')?.sample;
      const metres=report.ports.find(port=>port.endpoint.portId==='metres')?.sample;
      const browser=await page.evaluate(async channels=>{
        const rows=window.__dcsTextFeedback.flatMap(item=>item.frame.values.map(value=>({value,receivedAt:item.receivedAt}))),latest=channels.map(channel=>rows.filter(row=>row.value.channelId===channel).at(-1));
        const hashes=await Promise.all(['dcs-altitude-text','dcs-altitude-indicator'].map(async id=>{
          const canvas=document.querySelector(`[data-artifact-id="${id}"] canvas`);if(!canvas)return null;
          const rgba=canvas.getContext('2d').getImageData(0,0,canvas.width,canvas.height).data;
          return [...new Uint8Array(await crypto.subtle.digest('SHA-256',rgba))].map(byte=>byte.toString(16).padStart(2,'0')).join('');
        }));return {latest,hashes,now:performance.now(),body:document.body.innerText};
      },[fixture.feedback.altitude.channelId,fixture.feedback.warning.channelId]);return {formatted,metres,browser};
    };
    await until(sample,row=>row.formatted?.status==='known'&&row.browser.latest.every(value=>value?.value.status==='fresh'),15000);
    let observations=0;const start=Date.now();
    while(Date.now()-start<5000){
      const row=await sample(),[text,warning]=row.browser.latest;
      assert.equal(row.formatted.status,'known');assert.equal(row.formatted.value?.kind,'scalar');
      assert.match(text.value.value,/^ALT \d+\.\d m$/);assert.equal(text.value.value,row.formatted.value.value);
      assert.equal(row.metres?.status,'known');assert.equal(row.metres.value?.kind,'scalar');
      assert.equal(warning.value.value,true,'Parked helicopter must light the indicator before source loss');
      assert.equal(text.value.value,'ALT '+row.metres.value.value.toFixed(1)+' m','Browser text must retain the actual converted altitude and formatter precision');
      for(const [index,value] of row.browser.latest.entries()){
        assert.equal(value.value.status,'fresh');const maxAge=[textPort,lamp][index].descriptor.contract.freshnessMs;
        assert.ok(value.value.sourceAgeMs+row.browser.now-value.receivedAt<maxAge,'Actual browser feedback must remain fresh');
      }
      assert.deepEqual(row.browser.hashes,await fixture.expectedPixels(text.value.value,warning.value.value),'Actual browser canvases must match the real formatted string and indicator');
      assert.match(row.browser.body,/Connected · panel active/);observations++;await delay(200);
    }
    assert.ok(observations>=10);t.diagnostic('Verified actual formatted altitude and indicator pixels for '+observations+' fresh observations.');
    if(process.env.OSG_DCS_TEXT_WAIT_FOR_LOSS==='1'){
      process.stdout.write('Exit the real DCS mission now; waiting up to 60 seconds for actual provider loss, without synthetic samples.\n');
      const neutral=await fixture.expectedPixels('',false);
      await until(sample,row=>row.formatted?.status!=='known'&&row.browser.latest.every(value=>value&&value.value.status!=='fresh')
        &&neutral.every((hash,index)=>row.browser.hashes[index]===hash),60000);
    }
  }catch(error){primaryError=error;}
  finally{
    const cleanup=async work=>{try{await work();}catch(error){cleanupErrors.push(error);}};
    if(profile){
      await cleanup(async()=>{const state=(await request('profile_status')).profiles.profileSession;if(state.owner?.profileId===profile.id)await request('profile_stop');else if(recoverySession&&state.state==='recovery-needed'&&state.owner===null){assert.deepEqual(state,recoverySession);await request('profile_recover');}});
      await cleanup(async()=>{await until(async()=>(await request('profile_status')).profiles.profileSession,state=>state.state==='stopped'&&state.owner===null,10000);const current=(await request('profile_get',{id:profile.id})).profiles.document;await request('profile_delete',{id:profile.id,expectedRevision:current.revision});});
    }
    if(peer&&assigned)await cleanup(()=>companion('companion_unassign',{instanceId}));
    if(peer)await cleanup(()=>companion('companion_revoke',{companionId:peer.companionId}));
    await cleanup(async()=>browser?.close());cockpit.close();
  }
  if(cleanupErrors.length)throw new AggregateError(primaryError?[primaryError,...cleanupErrors]:cleanupErrors,'DCS text acceptance cleanup failed');if(primaryError)throw primaryError;
});
