import type {DeepReadonly,ProfileDocument,ProfileEndpoint,ProfileLocalAssignment} from './profiles';
import {desktopDisplayPorts} from './profile-desktop-blocks';

export type LinkedControl={nodeId:string;portId:string;nodeLabel:string;portLabel:string};
export type ControlConnections={to:LinkedControl[];from:LinkedControl[]};
export type ControlConnectionIndex=Map<string,Map<string,ControlConnections>>;
export type ControlConnectionContext={lookup:(nodeId:string,portId:string)=>ControlConnections|undefined};
export const CONTROL_CONNECTION_CONTEXT=Symbol('profile-control-connections');
const key=(endpoint:DeepReadonly<ProfileEndpoint>)=>JSON.stringify([endpoint.nodeId,endpoint.portId]);

export function mergeControlConnections(items:readonly (ControlConnections|undefined)[]):ControlConnections {
  const unique=(direction:'to'|'from')=>[...new Map(items.flatMap(item=>item?.[direction]??[]).map(endpoint=>[key(endpoint),endpoint])).values()];
  return {to:unique('to'),from:unique('from')};
}

/** Configured graph links only. Following transforms never acquires or inspects
 * a device, and offline components retain the same routing indication. */
export function controlConnectionIndex(document:DeepReadonly<ProfileDocument>,assignments:readonly DeepReadonly<ProfileLocalAssignment>[]):ControlConnectionIndex {
  const processors=new Map(document.processingNodes.map(node=>[node.id,node]));
  const nodes=[...document.resources,...document.processingNodes,...document.virtualOutputs,...(document.desktopOutputs??[])];
  const labels=new Map<string,LinkedControl>();
  for(const node of nodes){
    const ports='actions' in node?desktopDisplayPorts(node):'ports' in node?node.ports:[...node.inputs,...node.outputs];
    for(const port of ports)labels.set(key({nodeId:node.id,portId:port.id}),{nodeId:node.id,portId:port.id,nodeLabel:node.name,portLabel:port.name});
  }
  const outgoing=new Map<string,DeepReadonly<ProfileEndpoint>[]>(),incoming=new Map<string,DeepReadonly<ProfileEndpoint>[]>();
  for(const binding of document.bindings){
    const from=key(binding.from),to=key(binding.to);
    outgoing.set(from,[...(outgoing.get(from)??[]),binding.to]);
    incoming.set(to,[...(incoming.get(to)??[]),binding.from]);
  }
  function follow(endpoint:DeepReadonly<ProfileEndpoint>,forward:boolean):LinkedControl[]{
    const edges=forward?outgoing:incoming,first=edges.get(key(endpoint))??[],pending=[...first],visited=new Set<string>(),found=new Map<string,LinkedControl>();
    const add=(endpoint:DeepReadonly<ProfileEndpoint>)=>found.set(key(endpoint),labels.get(key(endpoint))??{...endpoint,nodeLabel:endpoint.nodeId,portLabel:endpoint.portId});
    while(pending.length){
      const next=pending.shift()!,id=key(next);if(visited.has(id))continue;visited.add(id);
      const processor=processors.get(next.nodeId);
      const following=processor?(forward?processor.outputs:processor.inputs).flatMap(port=>edges.get(key({nodeId:processor.id,portId:port.id}))??[]):[];
      if(following.length)pending.push(...following);else add(next);
    }
    // Invalid draft cycles still have a configured immediate link to describe.
    if(!found.size)first.forEach(add);
    return [...found.values()];
  }
  const result:ControlConnectionIndex=new Map();
  for(const node of nodes){
    const ports=new Map<string,ControlConnections>();
    for(const label of labels.values())if(label.nodeId===node.id){
      const to=follow(label,true),from=follow(label,false);
      if(to.length||from.length)ports.set(label.portId,{to,from});
    }
    result.set(node.id,ports);
  }
  // Live physical controls use observed HID IDs; routes retain logical IDs.
  for(const assignment of assignments){
    const ports=result.get(assignment.resourceId);if(!ports)continue;
    for(const pin of assignment.ports){
      const links=ports.get(pin.profilePortId);if(!links||pin.profilePortId===pin.observedPortId)continue;
      ports.set(pin.observedPortId,mergeControlConnections([ports.get(pin.observedPortId),links]));
    }
  }
  return result;
}
