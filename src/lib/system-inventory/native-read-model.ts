import {GamePages,capturePageReference,record} from '../game-read-models/pages';
import type {GamePageGetter} from '../game-read-models/pages';
import type {ObservationState} from '../streams/shared';
import type {NativeDevicesSnapshot} from './native-projection';
const invalid=()=>new Error('Native Devices observation is malformed. Waiting for a current baseline.');
const strings=(value:unknown):value is string[]=>Array.isArray(value)&&value.every(item=>typeof item==='string');
const optionalStrings=(value:unknown)=>value===undefined||strings(value);
const nullableBoolean=(value:unknown)=>value===null||typeof value==='boolean';
const optionalText=(value:unknown)=>value===undefined||value===null||typeof value==='string';
function check(condition:unknown):asserts condition{if(!condition)throw invalid();}
export function captureDevicesManifest(state:ObservationState){
 check(state.status==='ready'&&state.frame?.topic==='system.inventory'&&state.frame.source==='system-inventory'&&state.frame.kind!=='loss');
 const value=record(state.frame.payload)?state.frame.payload.devices:undefined;
 check(record(value)&&Object.keys(value).length===6&&typeof value.ready==='boolean'&&(value.error===null||typeof value.error==='string')&&typeof value.visibilityInspected==='boolean');
 if(!value.ready){check(value.observedAt===null&&value.virtual===null&&value.topology===null&&!value.visibilityInspected);return{ready:false as const,error:value.error as string|null};}
 check(value.error===null&&Number.isSafeInteger(value.observedAt)&&Number(value.observedAt)>0);
 for(const root of [value.virtual,value.topology]){const reference=capturePageReference(root);check(reference.kind==='object'&&reference.bytes<=8*1024*1024);}
 return{ready:true as const,observedAt:value.observedAt as number,visibilityInspected:value.visibilityInspected,virtual:value.virtual,topology:value.topology};
}
export function captureDevicesRoots(virtual:unknown,topology:unknown,observedAt:number,visibilityInspected:boolean):NativeDevicesSnapshot{
 check(record(virtual)&&Object.keys(virtual).length===2&&Array.isArray(virtual.virtualDevices)&&virtual.virtualDevices.length<=16&&strings(virtual.diagnostics));
 check(record(topology)&&Object.keys(topology).length===2&&Array.isArray(topology.hiddenDevices)&&Array.isArray(topology.controllerAssociations)&&topology.hiddenDevices.length+topology.controllerAssociations.length<=4096);
 const ids=new Set<string>();
 for(const row of virtual.virtualDevices){
  check(record(row)&&typeof row.id==='string'&&!!row.id&&!ids.has(row.id)&&typeof row.name==='string'&&typeof row.status==='string'
   &&nullableBoolean(row.available)&&(row.createdByCockpit===undefined||nullableBoolean(row.createdByCockpit))&&optionalText(row.owner)
   &&(row.ownerPid===undefined||row.ownerPid===null||Number.isSafeInteger(row.ownerPid)&&Number(row.ownerPid)>=0)&&strings(row.diagnostics));ids.add(row.id);
 }
 ids.clear();
 for(const row of topology.hiddenDevices){
  check(record(row)&&typeof row.id==='string'&&!!row.id&&!ids.has(row.id)&&typeof row.name==='string'&&typeof row.instanceId==='string'
   &&nullableBoolean(row.present)&&nullableBoolean(row.hidden)&&strings(row.diagnostics)
   &&(row.configured===undefined||nullableBoolean(row.configured))&&(row.inverse===undefined||nullableBoolean(row.inverse))
   &&(row.scope===undefined||typeof row.scope==='string')&&optionalText(row.controllerId)&&optionalText(row.parentInstanceId)&&optionalText(row.containerId)
   &&optionalStrings(row.controllerIds)&&optionalStrings(row.interfacePaths)&&optionalStrings(row.ancestors));ids.add(row.id);
 }
 for(const row of topology.controllerAssociations)check(record(row)&&typeof row.controllerId==='string'&&!!row.controllerId&&strings(row.evidence)
  &&(row.gatewayId===undefined||typeof row.gatewayId==='string')&&(row.moduleId===undefined||row.moduleId===null||typeof row.moduleId==='string')
  &&(row.usbKey===undefined||typeof row.usbKey==='string')&&!!(row.usbKey||row.gatewayId));
 return structuredClone({observedAt,visibilityInspected,virtualDevices:virtual.virtualDevices,diagnostics:virtual.diagnostics,
  hiddenDevices:topology.hiddenDevices,controllerAssociations:topology.controllerAssociations}) as NativeDevicesSnapshot;
}
/** Per-provider immutable page cache; resolution never collects or changes native state. */
export class DevicesInventoryModel{
 readonly initial:Promise<void>;
 private finishInitial!:()=>void;
 value:NativeDevicesSnapshot|null=null;
 error='Waiting for the current native Devices inventory.';
 version=0;
 private sequence=0;
 private roots=new Map<string,{key:string;controller:AbortController;promise:Promise<unknown>}>();
 private closed=false;
 private pages:GamePages;
 constructor(getPage:GamePageGetter,private changed:()=>void=()=>{}){this.pages=new GamePages(getPage);this.initial=new Promise(resolve=>{this.finishInitial=resolve;});}
 private cancelRoots(){for(const root of this.roots.values())root.controller.abort();this.roots.clear();}
 private root(name:string,value:unknown){
  const key=JSON.stringify(capturePageReference(value)),previous=this.roots.get(name);
  if(previous?.key===key)return previous.promise;
  previous?.controller.abort();const controller=new AbortController(),promise=this.pages.resolve(value,controller.signal);
  this.roots.set(name,{key,controller,promise});return promise;
 }
 private unavailable(error:string,settled=true){this.cancelRoots();this.value=null;this.error=error;this.version++;if(settled)this.finishInitial();this.changed();}
 async observe(state:ObservationState):Promise<void>{
  if(this.closed)return;
  const sequence=++this.sequence;
  if(state.status!=='ready'){this.unavailable(state.error??'Waiting for the current native Devices inventory.',state.status!=='connecting');return;}
  try{
   const manifest=captureDevicesManifest(state);
   if(!manifest.ready){this.unavailable(manifest.error??'Waiting for the current native Devices inventory.',manifest.error!==null);return;}
   const [virtual,topology]=await Promise.all([this.root('virtual',manifest.virtual),this.root('topology',manifest.topology)]);
   if(this.closed||sequence!==this.sequence)return;
   this.value=captureDevicesRoots(virtual,topology,manifest.observedAt,manifest.visibilityInspected);this.error='';this.version++;this.finishInitial();this.changed();
  }catch(error){if(!this.closed&&sequence===this.sequence)this.unavailable(error instanceof Error?error.message:String(error));}
 }
 close(){this.closed=true;this.sequence++;this.cancelRoots();this.value=null;this.finishInitial();}
}
