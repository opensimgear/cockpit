import type { EditorMetadata } from './open-editor.ts';
export type DesignerSaveTarget = {kind:'browser';motion:boolean;audio:boolean;width?:number;height?:number};
export type DesignerSaveTicket = {
  kind:'prepare'|'save';editorId:string;expectedEditorRevision:number;
  expectedWorkspaceRevision:number;expectedLibraryRevision:number;
  expectedBuild?:{artifactHash:string;target:DesignerSaveTarget;expectedHostToken?:string};
};
export type SaveCapture = EditorMetadata & {visible:boolean;artifactHash?:string;target:DesignerSaveTarget};
export type PanelSelectionResult = {state:'committed'|'failed'|'uncertain';message?:string};
export type DesignerPreparedSave = {editorId:string;editorRevision:number;kind:'widget'|'panel';artifactHash:string;target:DesignerSaveTarget;expectedHostToken?:string};
export type DesignerSaveResult = {editorId:string;editorRevision:number;kind:'widget'|'panel';artifactHash:string;revision:number;libraryRevision:number;selection?:PanelSelectionResult};
const targetIdentity=(target:DesignerSaveTarget)=>JSON.stringify([target.kind,target.motion,target.audio,target.width??null,target.height??null]);
export async function runDesignerSave(ticket:DesignerSaveTicket,actions:{
  capture:()=>SaveCapture|undefined;compile:()=>Promise<void>;hostToken:()=>Promise<string>;
  commit:(check:()=>void)=>Promise<{revision:number;libraryRevision:number}>;
  synchronize:(expectedHostToken:string)=>Promise<PanelSelectionResult>;finish:(selection?:PanelSelectionResult)=>Pick<EditorMetadata,'editorId'|'editorRevision'>|void;
}):Promise<DesignerPreparedSave|DesignerSaveResult> {
  const checkEditor=()=>{
    const current=actions.capture();
    if(!current?.visible||current.editorId!==ticket.editorId)throw new Error('The requested editor is no longer visible.');
    if(current.editorRevision!==ticket.expectedEditorRevision)throw new Error('The editor revision changed. Inspect it again.');
    if(current.busy)throw new Error('The editor is busy. Wait before saving.');
    return current;
  };
  let current=checkEditor();
  if(ticket.kind==='prepare'&&!current.artifactHash){await actions.compile();current=checkEditor();}
  if(!current.artifactHash)throw new Error('Compile the current design before saving.');
  const build={artifactHash:current.artifactHash,target:structuredClone(current.target)};
  const checkBuild=()=>{
    const next=checkEditor();
    if(next.artifactHash!==build.artifactHash||targetIdentity(next.target)!==targetIdentity(build.target))throw new Error('The compiled design or target changed. Prepare Save again.');
  };
  if(ticket.kind==='save'){
    if(!ticket.expectedBuild)throw new Error('Save requires a prepared build.');
    if(ticket.expectedBuild.artifactHash!==build.artifactHash||targetIdentity(ticket.expectedBuild.target)!==targetIdentity(build.target))throw new Error('The prepared build changed. Prepare Save again.');
  }
  let expectedHostToken:string|undefined;
  if(current.kind==='panel'){
    expectedHostToken=await actions.hostToken();checkBuild();
    if(!expectedHostToken)throw new Error('Refresh companion assignments before saving.');
    if(ticket.kind==='save'&&expectedHostToken!==ticket.expectedBuild?.expectedHostToken)throw new Error('Companion assignments changed. Prepare Save again.');
  }
  const metadata={editorId:current.editorId,editorRevision:current.editorRevision,kind:current.kind,artifactHash:build.artifactHash};
  if(ticket.kind==='prepare')return {...metadata,target:build.target,...(expectedHostToken?{expectedHostToken}:{})};
  const committed=await actions.commit(checkBuild);
  let selection:PanelSelectionResult|undefined;
  if(expectedHostToken){
    try{selection=await actions.synchronize(expectedHostToken);}
    catch(reason){selection={state:'uncertain',message:(reason instanceof Error?reason.message:String(reason)).slice(0,512)};}
  }
  const finished=actions.finish(selection);
  const editorRevision=finished&&finished.editorId===metadata.editorId?finished.editorRevision:metadata.editorRevision;
  return {...metadata,editorRevision,...committed,...(selection?{selection}:{})};
}
