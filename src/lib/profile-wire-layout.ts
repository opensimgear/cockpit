import { graphDraft, type ProfileGraphDraft } from './profile-graph';
import { profileDocumentError, type DeepReadonly, type ProfileWireStyle } from './profiles';

import {
  equal, handleCorners, orthogonalJoin, profileWireCorners, profileWireHandleOnRoute, validPoints, type WirePoint,
} from './profile-canvas/wire-geometry.ts';

export {
  profileAnchorWireRoute, profileWireCorners, profileWireHandleOnRoute, type WirePoint,
} from './profile-canvas/wire-geometry.ts';

/** Add a waypoint at the closest straight span without moving existing bends. */
export function profileInsertWireHandle(value:DeepReadonly<ProfileGraphDraft>,bindingId:string,points:readonly WirePoint[],position:WirePoint):ProfileGraphDraft {
  if(!validPoints(points))throw new Error('Choose an existing connection to reshape.');
  const current=value.document.editor.wireRoutes?.find(route=>route.bindingId===bindingId),handles=(current?.handles??[]).filter(handle=>profileWireHandleOnRoute(handle,points));
  if(handles.length>=32)throw new Error('A connection supports up to 32 reroute points.');
  let best:{index:number;point:WirePoint;distance:number}|null=null;
  for(let index=0;index<points.length-1;index++){const a=points[index],b=points[index+1],point=a.x===b.x?{x:a.x,y:Math.max(Math.min(a.y,b.y),Math.min(Math.max(a.y,b.y),position.y))}:{x:Math.max(Math.min(a.x,b.x),Math.min(Math.max(a.x,b.x),position.x)),y:a.y},distance=Math.hypot(point.x-position.x,point.y-position.y);if(!best||distance<best.distance)best={index,point,distance};}
  if(!best||equal(best.point,points[0])||equal(best.point,points.at(-1)!))throw new Error('Add reroute points between the connection endpoints.');
  if(handles.some(handle=>equal(handle,best!.point)))return graphDraft(value);
  const next=points.map(point=>({...point}));next.splice(best.index+1,0,best.point);
  return profileSetWireRoute(value,bindingId,next,[...handles,best.point]);
}
/** Move a waypoint while retaining neighboring bends, other handles, and port tangents. */
export function profileMoveWireHandle(value:DeepReadonly<ProfileGraphDraft>,bindingId:string,handleIndex:number,position:WirePoint):ProfileGraphDraft {
  const route=value.document.editor.wireRoutes?.find(route=>route.bindingId===bindingId),handles=route?.handles?.map(point=>({...point})),handle=handles?.[handleIndex];
  if(!route||!handles||!handle||!Number.isInteger(handleIndex))throw new Error('Choose an existing reroute point.');
  if(!Number.isFinite(position.x)||!Number.isFinite(position.y)||Math.abs(position.x)>1_000_000||Math.abs(position.y)>1_000_000)throw new Error('Keep reroute points within the canvas bounds.');
  const points=route.points.map(point=>({...point}));let index=points.findIndex(point=>equal(point,handle));
  if(index<0){index=points.findIndex((a,i)=>!!points[i+1]&&profileWireHandleOnRoute(handle,[a,points[i+1]]))+1;points.splice(index,0,handle);}
  if(index<=0||index>=points.length-1)throw new Error('Keep reroute points between the connection endpoints.');
  const a=points[index-1],b=points[index+1],incoming=a.y===handle.y?'x':'y',outgoing=b.y===handle.y?'x':'y';
  const replacement=[...orthogonalJoin(a,position,incoming),...orthogonalJoin(position,b,outgoing).slice(1)];
  points.splice(index-1,3,...replacement);handles[handleIndex]={...position};
  return profileSetWireRoute(value,bindingId,points,handles);
}
export function profileRemoveWireHandle(value:DeepReadonly<ProfileGraphDraft>,bindingId:string,handleIndex:number):ProfileGraphDraft {
  const route=value.document.editor.wireRoutes?.find(route=>route.bindingId===bindingId);if(!route?.handles?.[handleIndex])throw new Error('Choose an existing reroute point.');
  return profileSetWireRoute(value,bindingId,route.points,route.handles.filter((_,index)=>index!==handleIndex));
}
/** Move one segment on its perpendicular axis. Physical port endpoints stay fixed. */
export function profileMoveWireSegment(points:readonly WirePoint[],index:number,position:WirePoint):WirePoint[] {
  if(!validPoints(points)||!Number.isInteger(index)||index<0||index>=points.length-1)throw new Error('Choose an existing horizontal or vertical connection segment.');
  const reduced=profileWireCorners(points);
  if(reduced.length!==points.length){const a=points[index],b=points[index+1],span=reduced.findIndex((point,i)=>!!reduced[i+1]&&profileWireHandleOnRoute(a,[point,reduced[i+1]])&&profileWireHandleOnRoute(b,[point,reduced[i+1]]));if(span<0)throw new Error('Choose an existing horizontal or vertical connection segment.');return profileMoveWireSegment(reduced,span,position);}
  const next=points.map(point=>({...point})),a=next[index],b=next[index+1],horizontal=a.y===b.y;
  const coordinate=horizontal?position.y:position.x;
  if(!Number.isFinite(coordinate)||Math.abs(coordinate)>1_000_000)throw new Error('Keep connection segments within the canvas bounds.');
  if(coordinate===(horizontal?a.y:a.x))return next;
  // A direct connection has no free bends yet. Add departure and arrival leads
  // so dragging its only horizontal segment creates a useful movable dogleg.
  if(next.length===2){
    if(!horizontal)throw new Error('Connection endpoints require horizontal departure and arrival.');
    const reach=Math.min(20,Math.max(1,Math.abs(b.x-a.x)/3));
    const corners=profileWireCorners([a,{x:a.x+reach,y:a.y},{x:a.x+reach,y:coordinate},{x:b.x-reach,y:coordinate},{x:b.x-reach,y:b.y},b]);
    if(!validPoints(corners))throw new Error('This segment move exceeds the bounded orthogonal path.');
    return corners;
  }
  if(index===0){
    if(!horizontal)throw new Error('Connection endpoints require horizontal departure.');
    const lead={x:a.x+Math.min(20,Math.max(1,Math.abs(b.x-a.x)/2)),y:a.y};
    next.splice(1,1,lead,{x:lead.x,y:coordinate},{x:b.x,y:coordinate});
  }else if(index===next.length-2){
    if(!horizontal)throw new Error('Connection endpoints require horizontal arrival.');
    const lead={x:b.x-Math.min(20,Math.max(1,Math.abs(b.x-a.x)/2)),y:b.y};
    next.splice(index,1,{x:a.x,y:coordinate},{x:lead.x,y:coordinate},lead);
  }else if(horizontal){a.y=coordinate;b.y=coordinate;}else{a.x=coordinate;b.x=coordinate;}
  const corners=profileWireCorners(next);
  if(!validPoints(corners))throw new Error('This segment move exceeds the bounded orthogonal path.');
  return corners;
}
/** Segment edits retain unrelated waypoints and translate those on the moved span. */
export function profileReshapeWireSegment(value:DeepReadonly<ProfileGraphDraft>,bindingId:string,points:readonly WirePoint[],index:number,position:WirePoint):ProfileGraphDraft {
  const moved=profileMoveWireSegment(points,index,position),reduced=profileWireCorners(points),a=points[index],b=points[index+1],span=reduced.findIndex((point,i)=>!!reduced[i+1]&&profileWireHandleOnRoute(a,[point,reduced[i+1]])&&profileWireHandleOnRoute(b,[point,reduced[i+1]]));
  const start=reduced[span],end=reduced[span+1],handles:WirePoint[]=[];
  for(const handle of value.document.editor.wireRoutes?.find(route=>route.bindingId===bindingId)?.handles??[]){const next=profileWireHandleOnRoute(handle,[start,end])?(start.y===end.y?{x:handle.x,y:position.y}:{x:position.x,y:handle.y}):{...handle};if(profileWireHandleOnRoute(next,moved)&&!handles.some(old=>equal(old,next)))handles.push(next);}
  return profileSetWireRoute(value,bindingId,moved,handles);
}
export function profileSetWireStyle(value:DeepReadonly<ProfileGraphDraft>,style:ProfileWireStyle):ProfileGraphDraft {
  if(style!=='smooth'&&style!=='orthogonal')throw new Error('Choose smooth or orthogonal arrows.');
  const next=graphDraft(value);next.document.editor.arrowStyle=style;return next;
}
export function profileSetWireRoute(value:DeepReadonly<ProfileGraphDraft>,bindingId:string,points?:readonly WirePoint[]|null,handles:readonly WirePoint[]=[]):ProfileGraphDraft {
  const next=graphDraft(value);
  if(!next.document.bindings.some(binding=>binding.id===bindingId))throw new Error('Choose an existing connection to reshape.');
  if(!points){
    if(next.document.editor.wireRoutes){next.document.editor.wireRoutes=next.document.editor.wireRoutes.filter(route=>route.bindingId!==bindingId);if(!next.document.editor.wireRoutes.length)delete next.document.editor.wireRoutes;}
    return next;
  }
  const corners=handleCorners(points,handles);
  if(!validPoints(corners))throw new Error('Use a bounded orthogonal connection path.');
  next.document.editor.wireRoutes=[...(next.document.editor.wireRoutes??[]).filter(route=>route.bindingId!==bindingId),{bindingId,points:corners,...(handles.length?{handles:handles.map(point=>({...point}))}:{})}];
  const error=profileDocumentError(next.document);if(error)throw new Error(error);return next;
}
