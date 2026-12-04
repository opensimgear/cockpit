import type { CompanionHostState } from '../companions';
import type { SystemObservation, SystemSnapshot, SystemTarget } from '../system-inventory';
const string=(value:unknown,fallback='')=>typeof value==='string'?value:fallback;
const record=(value:unknown):Record<string,unknown>=>!!value&&typeof value==='object'&&!Array.isArray(value)?value as Record<string,unknown>:{};
const rows=(value:unknown):Record<string,unknown>[]=>Array.isArray(value)?value.map(record):[];
const target=(kind:SystemTarget['kind'],id:string):SystemTarget=>({kind,id});
function link(id:string,from:string,transport:SystemObservation['connections'][number]['transport'],current:boolean,endpoint?:string){return{id:transport+':'+from+':'+id+':'+(endpoint??''),from,to:id,transport,current,...(endpoint?{endpoint}:{})};}
function observation(id:string,name:string,type:SystemObservation['type'],provider:string,now:number,extra:Partial<SystemObservation>):SystemObservation {
 return{id,name,type,role:'',provider,observedAt:now,stale:false,presence:'unknown',hidden:null,enabled:null,owner:null,capture:'unknown',status:'',diagnostics:[],connections:[],targets:[],evidence:[],references:[],forget:{allowed:false,reason:'Current presence or removal capability is unknown.',effect:'Forget this local remembered record. User configuration and bindings remain intact and may show an unresolved target. Automatically discovered components can reappear when observed again.'},...extra};
}
export function companionInventoryCapture(state:CompanionHostState,snapshot:SystemSnapshot,now:number){
 const host=state.host;if(!host)throw Error('Companion inventory unavailable.');
    const observations: SystemObservation[] = [];
    for (const c of rows(host.clients)) {
      const key = string(c.companionId); if (!key) continue; const id = `companion:${key}`;
      const online = c.connected === true || c.sessionConnected === true;
      const panelNames = [...new Set(rows(host.instances).filter(instance => instance.companionId === key).map(instance => string(instance.name)).filter(Boolean))];
      const usbSetup = (state.usb?.devices ?? (state.usb ? [state.usb] : [])).find(usb => usb.device?.companionId === key);
      const mode = usbSetup?.device?.connectionMode ?? state.firmware?.[key]?.connectionMode;
      const configuredTransport = mode === 'serial' ? 'usb' : mode === 'wifi' || c.kind === 'browser' || c.kind === 'desktop' ? 'network' : undefined;
      const rememberedConnections = (snapshot.components.find(previous => previous.id === id)?.connections ?? []).map(connection => ({ ...connection, current: false }));
      const observedConnections = rememberedConnections.filter(connection => connection.observed !== false && connection.transport !== 'unknown');
      const offlineConnections = configuredTransport
        ? [...observedConnections, ...(observedConnections.some(connection => connection.transport === configuredTransport) ? [] : [{ ...link(id, 'host', configuredTransport, false), observed: false }])]
        : rememberedConnections;
      const transports = [...new Set([...(Array.isArray(c.transports) ? c.transports.filter((t): t is string => t === 'network' || t === 'usb') : []), ...rows(host.instances).filter(instance => instance.companionId === key && instance.connected === true && ['network', 'usb'].includes(string(instance.transport))).map(instance => string(instance.transport)), ...(c.peer || c.address ? ['network'] : [])])];
      observations.push(observation(id, string(c.name, key), 'companion', 'companions', now, { role: string(c.kind, 'Installation'), presence: online ? 'connected' : 'offline',
        status: ['Paired installation', ...panelNames.map(name => `Panel: ${name}`), ...(typeof c.panelError==='string'&&c.panelError?['Panel error: '+c.panelError]:[])].join(' · '), targets: [target('companion', key)], evidence: [`companion:${key}`],
        connections: online ? (transports.length ? transports : ['unknown']).map(transport => link(id, 'host', transport as 'usb' | 'network' | 'unknown', true, transport === 'network' ? string(c.peer, string(c.address)) || undefined : undefined)) : offlineConnections,
        forget: { allowed: !online, reason: 'Disconnect the companion before revoking it.', effect: 'Revoke this companion installation and its assignments. Re-pairing will be required. Saved panel definitions and user bindings remain intact.' } }));
    }
    for (const pending of rows(host.pending)) {
      const key = string(pending.key); if (!key) continue; const id = `companion-pending:${key}`;
      observations.push(observation(id, string(pending.name, 'Pairing request'), 'companion', 'companions', now, {
        role: 'Pairing request · Unverified installation', presence: 'unknown', status: pending.approved === true ? 'Approved · Waiting for connection' : 'Waiting for pairing approval',
        evidence: [`pairing-request:${key}`], connections: pending.transport === 'usb' || pending.transport === 'network' ? [link(id, 'host', pending.transport, false)] : [],
        forget: { allowed: false, reason: 'Review or cancel this pairing request in Companions.', effect: '' },
      }));
    }
    for (const instance of rows(host.instances)) {
      const key = string(instance.instanceId); if (!key) continue; const id = `companion-instance:${key}`, client = string(instance.companionId);
      const connected = instance.connected === true, armed = instance.armed === true;
      observations.push(observation(id, string(instance.name, key), 'companion', 'companions', now, { role: 'Assigned controller instance', presence: connected ? 'connected' : 'offline', owner: connected && instance.sessionId ? string(instance.sessionId) : null,
        capture: connected && armed ? 'ready' : connected ? 'waiting' : 'unavailable',
        connections: client ? [link(id, `companion:${client}`, 'software', connected)] : [], targets: [target('companion', client || key)], evidence: [`instance:${key}`],
        status: armed && connected ? 'Input session active' : 'Not armed', forget: { allowed: false, reason: 'Manage assignments in Companions; revoke an installation explicitly.', effect: '' } }));
    }
    for (const usb of state.usb?.devices ?? (state.usb ? [state.usb] : [])) {
      const key = usb.device?.companionId, existing = observations.find(c => c.id === `companion:${key}`);
      if (!usb.port) continue;
      const id = existing?.id ?? `companion-usb:${usb.port}`;
      const edge = link(id, 'host', 'usb', usb.connected, usb.port);
      if (existing) {
        if (usb.connected) existing.connections = existing.connections.filter(c => c.transport !== 'unknown');
        existing.connections = existing.connections.filter(c => c.transport !== 'usb'); existing.connections.push(edge);
        if (usb.connected) { existing.presence = 'connected'; existing.forget.allowed = false; existing.forget.reason = 'Disconnect this USB companion before revoking its installation.'; }
      }
      else observations.push(observation(id, usb.device?.name ?? 'USB companion', 'companion', 'companions', now, { role: usb.device?.boardProfile ?? 'ESP32', presence: usb.connected ? 'connected' : 'offline', connections: [edge], targets: key ? [target('companion', key)] : [], evidence: [usb.port], status: usb.stage ?? '' }));
    }
    return { provider: 'companions', observations, diagnostics: state.listener?.lastError ? [state.listener.lastError] : [] };
}
