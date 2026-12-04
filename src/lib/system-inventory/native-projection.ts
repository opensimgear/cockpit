import type { NativeSystemInventory } from '../system-inventory-providers';
import type { SystemObservation, SystemTarget } from '../system-inventory';
export type NativeDevicesSnapshot = Pick<NativeSystemInventory,'virtualDevices'|'hiddenDevices'|'controllerAssociations'|'diagnostics'|'visibilityInspected'|'observedAt'>;
export type NativeCapture = {provider:string;observations:SystemObservation[];diagnostics:string[];visibilityInspected:boolean;associations:NativeSystemInventory['controllerAssociations']};
const target=(kind:SystemTarget['kind'],id:string):SystemTarget=>({kind,id});
const localEffect='Forget this local remembered record. User configuration and bindings remain intact and may show an unresolved target. Automatically discovered components can reappear when observed again.';
function observation(id:string,name:string,type:SystemObservation['type'],provider:string,now:number,extra:Partial<SystemObservation>):SystemObservation {
 return {id,name,type,role:'',provider,observedAt:now,stale:false,presence:'unknown',hidden:null,enabled:null,owner:null,capture:'unknown',status:'',diagnostics:[],connections:[],targets:[],evidence:[],references:[],forget:{allowed:false,reason:'Current presence or removal capability is unknown.',effect:localEffect},...extra};
}
function link(id:string,from:string,transport:SystemObservation['connections'][number]['transport'],current:boolean,endpoint?:string){return{id:transport+':'+from+':'+id+':'+(endpoint??''),from,to:id,transport,current,...(endpoint?{endpoint}:{})};}
export function nativeCapture(state:NativeDevicesSnapshot,now:number):NativeCapture {
 const hiddenDevices=state.hiddenDevices,associations=state.controllerAssociations??[];
    return { provider: 'native', diagnostics: state.diagnostics, visibilityInspected: state.visibilityInspected === true || (state.visibilityInspected === undefined && !state.diagnostics.length), associations, observations: [
      ...state.virtualDevices.map(v => {
        const id = `virtual:${v.id}`, owned = v.owner ?? (v.ownerPid ? `PID ${v.ownerPid}` : null);
        return observation(id, v.name, 'virtual', 'native', now, { role: 'vJoy', presence: v.available === true ? 'connected' : v.available === false ? 'unavailable' : 'unknown', owner: owned, status: `${v.status}${v.createdByCockpit === true ? ' · Created by Cockpit' : ' · Creation provenance unknown'}`, diagnostics: v.diagnostics, evidence: [v.id], targets: [target('virtual', v.id)], connections: [link(id, 'host', 'software', v.available === true)], forget: { allowed: v.available === false && !owned, reason: 'Available or owned virtual devices cannot be forgotten.', effect: 'Forget only local virtual-device inventory metadata. The OS device, vJoy layout, driver and bindings are retained.' } });
      }),
      ...hiddenDevices.map(h => {
        const id = `visibility:${h.id}`;
        // Nearest bus evidence distinguishes direct USB from Bluetooth carried
        // through a USB radio. Parent chains are observations, never name guesses.
        const bus = [h.instanceId, ...(h.ancestors ?? [])].find(path => /^(USB|BTH|BTHLE|BTHENUM|BTHLEDEVICE)\\/i.test(path));
        const transport = bus && /^USB\\/i.test(bus) ? 'usb' as const : bus ? 'bluetooth' as const : 'unknown' as const;
        const ownControllers = h.controllerIds ?? (h.controllerId ? [h.controllerId] : []);
        const childControllers = /^USB\\VID_/i.test(h.instanceId) ? hiddenDevices.filter(child => (child.parentInstanceId ?? child.ancestors?.[0])?.toLowerCase() === h.instanceId.toLowerCase()).flatMap(child => child.controllerIds ?? (child.controllerId ? [child.controllerId] : [])) : [];
        return observation(id, h.name, 'controller', 'native', now, { role: 'Physical device', presence: h.present === true ? 'connected' : h.present === false ? 'offline' : 'unknown', hidden: h.hidden,
          status: h.configured ? 'Configured visibility rule' : '', diagnostics: [...h.diagnostics, ...(childControllers.length ? ['Visibility evidence includes the exact physical USB parent; application exceptions may limit its scope.'] : []), ...(h.inverse ? ['HidHide inverse application policy is active.'] : [])],
          evidence: [h.instanceId, ...[...new Set([...ownControllers, ...childControllers])].map(id => `controller:${id}`)], targets: [target('visibility', h.instanceId)],
          connections: [link(id, 'host', transport, h.present === true, h.interfacePaths?.[0] ?? h.instanceId)],
          forget: { allowed: h.present === false && h.configured === false && h.hidden === false, reason: h.configured || h.hidden ? 'Manage visibility rules explicitly. Inventory cleanup cannot remove HidHide configuration.' : 'Refresh device presence and HidHide visibility before cleanup.', effect: localEffect } });
      }),
    ] };
}
