import type {CompanionHostState} from '../companions';
import type {ObservationState,SharedObservations} from '../streams/shared';
import {validateRenderProfile} from '../../../packages/companion-designer/src/render-profiles';
export type CompanionRoster=Required<Pick<CompanionHostState,'host'|'firmware'|'usb'>>;
export type CompanionPresenceState={status:ObservationState['status'];value?:CompanionRoster;error?:string;pairingReviewable?:boolean;pairingRevision?:string};
const object=(value:unknown):value is Record<string,unknown>=>!!value&&typeof value==='object'&&!Array.isArray(value);
const text=(value:unknown)=>typeof value==='string';
const optional=(value:unknown,predicate:(value:unknown)=>boolean)=>value===undefined||value===null||predicate(value);
const strings=(value:unknown)=>Array.isArray(value)&&value.every(text);
const fields=(value:Record<string,unknown>,allowed:string[])=>Object.keys(value).every(key=>allowed.includes(key));
const canonical=(value:unknown):string=>JSON.stringify(Array.isArray(value)?value.map(item=>JSON.parse(canonical(item))):object(value)?Object.fromEntries(Object.keys(value).sort().map(key=>[key,JSON.parse(canonical(value[key]))])):value);
function valid(condition:unknown):asserts condition{if(!condition)throw Error('Companion presence observation is malformed. Waiting for a current baseline.');}
function freeze(value:unknown,depth=0):void{
 valid(depth<=64);
 if(value&&typeof value==='object'){for(const [key,child] of Object.entries(value)){valid(!['token','secret','snapshotToken','password','ssid','networks','manualPayload','qrMatrix','browserUrl','pairingRequest','pairing','responder','credentials','pairingId','requestId'].includes(key));freeze(child,depth+1);}Object.freeze(value);}
}
const clientFields=['companionId','name','kind','connected','transports','renderProfile','renderProfileError','panelError','connectionStatus','operation','displayReports','screen','sessionConnected'];
const instanceFields=['instanceId','sourceId','companionId','name','publicationHash','connected','armed','transport','sessionId','generation','profileOwned','operation'];
const usbFields=['connected','ready','port','stage','deviceStatus','lastHostError','recovery','device'];
const deviceFields=['name','firmwareVersion','boardProfile','renderProfile','status','statusMessage','setupSaved','connectionMode','companionId','readyForArm','touchAvailable','operation','wifiPasswordSaved'];
function usb(value:unknown):boolean{
 if(!object(value)||!fields(value,usbFields)||typeof value.connected!=='boolean')return false;
 if(!['port','stage','deviceStatus','lastHostError'].every(key=>optional(value[key],text))||!optional(value.ready,v=>typeof v==='boolean')||!optional(value.recovery,v=>object(v)&&fields(v,['phase','attempt','message'])))return false;
 if(value.device!==undefined&&value.device!==null){
  if(!object(value.device)||!fields(value.device,deviceFields))return false;
  const device=value.device;
  if(!['name','firmwareVersion','boardProfile','status','statusMessage','connectionMode','companionId'].every(key=>optional(device[key],text)))return false;
 }
 return true;
}
export function captureCompanionPresence(state:ObservationState):CompanionPresenceState{
 if(state.status!=='ready')return{status:state.status,...(state.error?{error:state.error}:{})};
 valid(state.frame?.topic==='companion.presence'&&state.frame.source==='companion-host'&&['snapshot','change'].includes(state.frame.kind));
 const value=state.frame.payload;
 valid(object(value)&&fields(value,['ready','error','host','firmware','usb','pairingReviewable','pairingRevision','renderProfiles'])&&Object.keys(value).length===8
  &&typeof value.ready==='boolean'&&(value.error===null||text(value.error))&&typeof value.pairingReviewable==='boolean'
  &&typeof value.pairingRevision==='string'&&/^(0|[1-9][0-9]*)$/.test(value.pairingRevision)&&value.pairingRevision.length<=20
  &&new TextEncoder().encode(JSON.stringify(value)).length<=60*1024);
 valid(Array.isArray(value.renderProfiles)&&value.renderProfiles.length<=96);
 const profiles=value.renderProfiles.map(profile=>{const result=validateRenderProfile(profile);valid(result.ok);return result.value;});
 valid(new Set(profiles.map(canonical)).size===profiles.length);
 const profileIndex=(index:unknown)=>Number.isSafeInteger(index)&&Number(index)>=0&&Number(index)<profiles.length;
 valid(object(value.host)&&fields(value.host,['clients','pending','instances'])&&Object.keys(value.host).length===3
  &&Array.isArray(value.host.clients)&&Array.isArray(value.host.pending)&&Array.isArray(value.host.instances)&&object(value.firmware)
  &&object(value.usb)&&fields(value.usb,['connected','devices'])&&typeof value.usb.connected==='boolean'&&Array.isArray(value.usb.devices)&&value.usb.devices.every(usb));
 const clients=new Set<string>(),instances=new Set<string>();
 for(const row of value.host.clients){
  valid(object(row)&&fields(row,clientFields)&&typeof row.companionId==='string'&&!!row.companionId&&!clients.has(row.companionId)
   &&text(row.name)&&text(row.kind)&&typeof row.connected==='boolean'&&optional(row.sessionConnected,v=>typeof v==='boolean')
   &&optional(row.transports,strings)&&['renderProfileError','panelError','connectionStatus'].every(key=>optional(row[key],text))
   &&optional(row.renderProfile,profileIndex)&&optional(row.operation,object)&&optional(row.displayReports,Array.isArray)&&optional(row.screen,object));clients.add(row.companionId);
 }
 for(const row of value.host.instances){
  valid(object(row)&&fields(row,instanceFields)&&typeof row.instanceId==='string'&&!!row.instanceId&&!instances.has(row.instanceId)
   &&text(row.companionId)&&text(row.name)&&text(row.publicationHash)&&typeof row.connected==='boolean'&&typeof row.armed==='boolean'
   &&['sourceId','transport','sessionId','generation'].every(key=>optional(row[key],text))&&optional(row.profileOwned,v=>typeof v==='boolean')&&optional(row.operation,object));instances.add(row.instanceId);
 }
 for(const row of value.host.pending)valid(object(row)&&fields(row,['key','name','approved'])&&typeof row.key==='string'&&/^sha256:[a-f0-9]{64}$/.test(row.key)&&text(row.name)&&typeof row.approved==='boolean');
 for(const row of Object.values(value.firmware))valid(object(row)&&fields(row,['version','profile','connectionMode','renderProfile','width','height'])&&text(row.version)
  &&['profile','connectionMode'].every(key=>optional(row[key],text))&&optional(row.renderProfile,profileIndex)&&['width','height'].every(key=>optional(row[key],v=>Number.isSafeInteger(v)&&Number(v)>0)));
 for(const row of value.usb.devices)if(object(row.device))valid(optional(row.device.renderProfile,profileIndex));
 if(!value.ready){valid(!profiles.length&&!value.host.clients.length&&!value.host.pending.length&&!value.host.instances.length&&!Object.keys(value.firmware).length&&!value.usb.connected&&!value.usb.devices.length&&!value.pairingReviewable);return{status:value.error?'error':'connecting',...(value.error?{error:value.error as string}:{})};}
 valid(value.error===null);
 const expanded=structuredClone({host:value.host,firmware:value.firmware,usb:value.usb}) as {host:{clients:Record<string,unknown>[]};firmware:Record<string,Record<string,unknown>>;usb:{devices:{device?:Record<string,unknown>}[]}};
 for(const row of [...expanded.host.clients,...Object.values(expanded.firmware),...expanded.usb.devices.map(row=>row.device).filter(object)]){
  if(row.renderProfile!==undefined&&row.renderProfile!==null)row.renderProfile=profiles[Number(row.renderProfile)];
 }
 const roster=expanded as CompanionRoster;freeze(roster);
 return{status:'ready',value:roster,pairingReviewable:value.pairingReviewable,pairingRevision:value.pairingRevision};
}
/** All consumers share one decoded exact-topic baseline without gaining command authority. */
export class CompanionPresenceModel{
 private state:CompanionPresenceState={status:'connecting'};
 private listeners=new Set<(state:CompanionPresenceState)=>void>();
 private stop?:()=>void;
 constructor(private observations:Pick<SharedObservations,'subscribe'>){}
 subscribe(listener:(state:CompanionPresenceState)=>void):()=>void{
  this.listeners.add(listener);
  if(!this.stop||this.state.status==='error'){
   this.stop?.();
   this.stop=this.observations.subscribe('companion.presence',state=>{
    try{
     const next=captureCompanionPresence(state);
     if(next.status==='ready'&&this.state.status==='ready'&&JSON.stringify(next.value)===JSON.stringify(this.state.value))next.value=this.state.value;
     this.state=Object.freeze(next);
    }catch(error){this.state=Object.freeze({status:'error',error:error instanceof Error?error.message:String(error)});}
    for(const listener of this.listeners)this.notify(listener);
   });
  }else this.notify(listener);
  return()=>{this.listeners.delete(listener);if(!this.listeners.size){this.stop?.();this.stop=undefined;this.state={status:'connecting'};}};
 }
 private notify(listener:(state:CompanionPresenceState)=>void){try{listener(this.state);}catch{/* Independent renderers cannot block one another. */}}
}
