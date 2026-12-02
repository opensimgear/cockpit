import type { CompiledTextRun } from '../../widget-runtime/src/text-runs.ts';
import { assertSource, expressionRefs } from './source.ts';
import type { VisualNode, WidgetSource } from './types.ts';

type TextNode = Extract<VisualNode, {kind:'text'}>;
export interface TextRunSource { node:TextNode; signal:string; maxLength:number; characters:string }

/** Dynamic strings use precompiled, positioned glyph pixels, never browser fonts. */
export function extractTextRuns(source:WidgetSource):{source:WidgetSource;runs:TextRunSource[];frameCount:number}{
  const runs:TextRunSource[]=[],scene:VisualNode[]=[];
  const texts=new Map(source.behavior.signals.filter(signal=>signal.type==='text').map(signal=>[signal.id,signal]));
  for(const node of source.scene){
    const refs=expressionRefs(node).refs,used=[...refs].filter(ref=>texts.has(ref));
    if(!used.length){assertSource(!runs.length,'Dynamic text must follow all other artwork');scene.push(node);continue;}
    assertSource(node.kind==='text'&&typeof node.text==='object'&&'ref' in node.text&&used.length===1&&node.text.ref===used[0],'Dynamic text requires a direct text signal reference on a top-level text layer');
    const {text,...style}=node;
    assertSource(!expressionRefs(style).refs.size&&!expressionRefs(style).regions.size,'Dynamic text placement and appearance must be static');
    assertSource(node.font==='mono'&&(!node.align||node.align==='left')&&!node.transform,'Dynamic text requires left-aligned mono typography without transforms');
    assertSource(typeof node.x==='number'&&typeof node.fontSize==='number','Dynamic text requires literal placement and font size');
    assertSource(node.stroke===undefined||node.stroke==='none'||node.stroke==='transparent'||node.strokeWidth===undefined||node.strokeWidth===0,'Dynamic text does not support painted strokes; use fill styling');
    const signal=texts.get(used[0])!;
    assertSource(signal.type==='text','Expected text signal');
    runs.push({node,signal:signal.id,maxLength:signal.maxLength,characters:signal.characters});
  }
  assertSource(runs.length<=8,'Too many dynamic text layers');
  const dynamicNodes=new Set(runs.map(run=>run.node.id));
  for(const motion of source.motions??[]){
    assertSource(!motion.tracks.some(track=>dynamicNodes.has(track.node)),'Dynamic text does not support baked motion');
    assertSource(![...Object.keys(motion.from),...Object.keys(motion.to)].some(signal=>texts.has(signal)),'Dynamic text cannot be a motion selector');
  }
  return {source:{...source,scene},runs,frameCount:runs.reduce((count,run)=>count+run.maxLength*[...run.characters].filter(char=>char!==' ').length,0)};
}

export async function compileTextRuns(source:WidgetSource,runs:TextRunSource[],render:(source:WidgetSource,id:string)=>Promise<void>):Promise<CompiledTextRun[]>{
  const compiled:CompiledTextRun[]=[];
  for(const [runIndex,run] of runs.entries()){
    const positions:Record<string,string>[]=[];
    for(let position=0;position<run.maxLength;position++){
      const characters:Record<string,string>={};
      for(const [charIndex,char] of [...run.characters].entries()){
        if(char===' ')continue;
        const id=`text-${runIndex}-${position}-${charIndex}`;
        // The pinned IBM Plex Mono font has an advance of 600/1000 em.
        const node={...run.node,text:char,x:Number(run.node.x)+position*Number(run.node.fontSize)*.6};
        await render({...source,scene:[node]},id);characters[char]=id;
      }
      positions.push(characters);
    }
    compiled.push({signal:run.signal,positions});
  }
  return compiled;
}
