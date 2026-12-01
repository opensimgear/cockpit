import { invoke, isTauri } from '@tauri-apps/api/core';
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow';
import type { DesignerSaveTicket, DesignerPreparedSave, DesignerSaveResult } from './save-workflow.ts';
type Save = (ticket:DesignerSaveTicket,requestId:string)=>Promise<DesignerPreparedSave|DesignerSaveResult>;
type Invoke = <T>(command:string,args:Record<string,unknown>)=>Promise<T>;
type SaveTransport={enabled:()=>boolean;invoke:Invoke;listen:(callback:(event:{payload:{requestId:string}})=>void)=>Promise<()=>void>};
const desktopTransport:SaveTransport={enabled:isTauri,invoke,listen:callback=>getCurrentWebviewWindow().listen('designer-editor-save',callback)};
export async function handleDesignerSave(requestId:string,native:Invoke,save:Save) {
  const ticket=await native<DesignerSaveTicket|null>('designer_editor_take_save',{requestId});
  if(!ticket)return;
  let result:DesignerPreparedSave|DesignerSaveResult|null=null,error:string|undefined;
  try{result=await save(ticket,requestId);}
  catch(reason){error=((reason instanceof Error?reason.message:String(reason))||'The editor rejected Save.').slice(0,512);}
  await native('designer_editor_save_result',{requestId,result,...(error?{error}:{})});
}
export function connectDesignerSave(save:Save,transport:SaveTransport=desktopTransport):()=>void {
  if(!transport.enabled())return ()=>{};
  let disposed=false;
  const listening=transport.listen(({payload})=>{
    if(!disposed)void handleDesignerSave(payload.requestId,transport.invoke,async(ticket,id)=>{
      if(disposed)throw new Error('The designer is no longer mounted.');
      return save(ticket,id);
    }).catch(()=>{});
  });
  void listening.catch(()=>{});
  return ()=>{disposed=true;void listening.then(stop=>stop()).catch(()=>{});};
}
