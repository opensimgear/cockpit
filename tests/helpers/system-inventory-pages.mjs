import {createHash} from 'node:crypto';
/** Source-owned fixture pages use the same digest, byte and UTF-8 boundaries. */
export function preparedNative(native,pages,observedAt=1){
 const issue=value=>{const bytes=Buffer.from(JSON.stringify({type:'leaf',entries:Object.entries(value)})),id='sha256:'+createHash('sha256').update(bytes).digest('hex');pages.set(id,bytes);return{$gamePage:{id,bytes:bytes.length,kind:'object'}};};
 return{status:'ready',frame:{topic:'system.inventory',source:'system-inventory',kind:'snapshot',payload:{devices:{ready:true,error:null,observedAt,
  visibilityInspected:native.visibilityInspected??!(native.diagnostics??[]).length,
  virtual:issue({virtualDevices:native.virtualDevices??[],diagnostics:native.diagnostics??[]}),
  topology:issue({hiddenDevices:native.hiddenDevices??[],controllerAssociations:native.controllerAssociations??[]}),
 }}}};
}
export function nativePage(pages,{id,offset}){
 const bytes=pages.get(id);if(!bytes)throw Error('Fixture page expired');
 let end=Math.min(offset+8192,bytes.length);while(end<bytes.length&&(bytes[end]&0xc0)===0x80)end--;
 return{id,offset,total:bytes.length,nextOffset:end===bytes.length?null:end,chunk:bytes.subarray(offset,end).toString('utf8')};
}
