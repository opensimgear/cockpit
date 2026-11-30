import type {DeepReadonly,ProfileDocument,ProfileLocalAssignment,ProfileResource} from './profiles';
import type {ResourceSummary} from './profile-inventory';

export type ProfileResourceState='local'|'unassigned'|'online'|'offline'|'unavailable'|'broken'|'unknown';

/** An unplugged retained identity is offline; an absent identity is broken. */
export function profileResourceState(resource:DeepReadonly<ProfileResource>,assignment?:DeepReadonly<ProfileLocalAssignment>,observed?:DeepReadonly<ResourceSummary>,inventoryKnown=true):ProfileResourceState {
  if(resource.kind==='debug-controller')return 'local';
  if(!assignment)return 'unassigned';
  if(!observed)return inventoryKnown?'broken':'unknown';
  const matches=resource.kind==='device'?['host-controller','osg-module'].includes(observed.resourceType):resource.kind==='game'?observed.resourceType==='game-integration':observed.resourceType==='companion';
  return matches?observed.availability:'broken';
}

/** Local feedback only; native Save repeats this check against its own registry. */
export function profileBrokenResourceError(document:DeepReadonly<ProfileDocument>,assignments:readonly DeepReadonly<ProfileLocalAssignment>[],inventory:readonly DeepReadonly<ResourceSummary>[],loaded=true):string {
  if(!loaded)return '';
  const broken=document.resources.filter(resource=>{
    const assignment=assignments.find(item=>item.resourceId===resource.id);
    return profileResourceState(resource,assignment,inventory.find(item=>item.id===assignment?.sourceId))==='broken';
  });
  return broken.length?`Remove broken component${broken.length===1?'':'s'} before saving: ${broken.map(resource=>resource.name).join(', ')}.`:'';
}
