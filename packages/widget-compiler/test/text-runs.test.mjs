import test from 'node:test';
import assert from 'node:assert/strict';
import {compileWidget,preflightWidget,validateWidgetSource} from '../src/index.ts';
import {createCompiledPixelDecoder,validateCompiledArtifact} from '../../widget-runtime/src/artifact.ts';
import {textRunFrames,validateTextRuns} from '../../widget-runtime/src/text-runs.ts';
import {CompiledWidgetPlayer} from '../../widget-runtime/src/player.ts';
import {prepareCompiledSurface} from '../../companion-ui/src/compiled-surface.ts';
import {createCompiledPanel,panelControlValue} from '../../widget-runtime/src/panel.ts';

export function textSource(){return {
  id:'altitude',title:'Altitude',size:{width:240,height:40},parameters:[],visualDomains:[],inputs:[],outputs:[{id:'altitude',label:'Altitude',type:'text',signal:'altitude',maxLength:16,characters:'ALT -0123456789.m'}],hitRegions:[],
  behavior:{version:1,signals:[{id:'altitude',source:'feedback',type:'text',initial:'ALT 0.0 m',maxLength:16,characters:'ALT -0123456789.m'}],events:[{id:'feedback',updates:['altitude']}],regions:[]},
  scene:[{id:'caption',kind:'text',x:2,y:28,text:{ref:'altitude'},font:'mono',fontSize:20,fill:'#ffffff'}],
};}

test('formatted telemetry text compiles finite positioned pixels and renders unsampled values',async()=>{
  const source=textSource();assert.equal(validateWidgetSource(source).ok,true);
  const preflight=preflightWidget(source);assert.equal(preflight.baseFrames,1);assert.deepEqual(preflight.domains,[]);
  const bundle=await compileWidget(source),player=new CompiledWidgetPlayer(bundle),decoder=createCompiledPixelDecoder(bundle.artifact,bundle.assets);
  assert.equal(bundle.artifact.frames.filter(frame=>frame.selector).length,1);
  assert.equal(bundle.artifact.textRuns[0].positions.length,16);
  const imageData=globalThis.ImageData;globalThis.ImageData=class{constructor(data){this.data=data;}};
  try{
    let painted;const surface=await prepareCompiledSurface(bundle,{createCanvas:()=>({getContext:()=>({putImageData(image){painted=Uint8ClampedArray.from(image.data);}})})});
    assert.deepEqual(painted,decoder.decode(player.frameId,textRunFrames(bundle.artifact.textRuns,player.state)),'initial candidate includes its dynamic text');surface.dispose();
  }finally{globalThis.ImageData=imageData;}
  const pixels=[];
  for(const [index,text] of ['ALT -123.4 m','ALT 456.7 m',''].entries()){
    const update=player.dispatch({type:'event',event:'feedback',nowMs:index+1,feedback:{altitude:{status:'fresh',value:text,sourceAgeMs:0,provenance:'game-confirmed',sourceKind:'simulator'}}});
    assert.equal(update.error,undefined);assert.equal(update.state.values.altitude,text);
    const overlays=textRunFrames(bundle.artifact.textRuns,update.state);
    pixels.push(Uint8ClampedArray.from(decoder.decode(update.frameId,overlays)));
    const expected=structuredClone(source);expected.behavior.signals=[];expected.behavior.events=[];expected.outputs=[];expected.scene[0].text=text;
    const staticBundle=await compileWidget(expected),staticDecoder=createCompiledPixelDecoder(staticBundle.artifact,staticBundle.assets),reference=staticDecoder.decode(staticBundle.artifact.frames[0].id);
    assert.deepEqual(pixels.at(-1),reference,'composed pixels match the pinned whole-string rasterizer for '+text);staticDecoder.dispose();
  }
  assert.notDeepEqual(pixels[0],pixels[1]);assert(pixels[2].every(value=>value===0));
  decoder.dispose();assert.throws(()=>decoder.decode('frame-0000'),/disposed/);
  assert.equal(JSON.stringify(bundle.artifact).includes('fontSize'),false);
});

test('finished text pixels alpha-compose over authored artwork without changing finite captions',async()=>{
  const source=textSource();source.scene[0].opacity=.5;source.scene.unshift({id:'backdrop',kind:'rectangle',x:0,y:0,width:240,height:40,fill:'#0000ff'});
  const bundle=await compileWidget(source),decoder=createCompiledPixelDecoder(bundle.artifact,bundle.assets),base=bundle.artifact.frames[0].id;
  const opaque=Uint8ClampedArray.from(decoder.decode(base,textRunFrames(bundle.artifact.textRuns,{values:{altitude:'ALT -123.4 m'}})));
  assert(opaque.some((value,index)=>index%4===0&&value>0));assert(opaque.every((value,index)=>index%4!==3||value===255));decoder.dispose();
  const finite=textSource();finite.behavior.signals[0]={id:'altitude',source:'feedback',type:'enum',values:['low','high'],initial:'low'};finite.outputs=[{id:'altitude',label:'Altitude',type:'enum',values:['low','high'],signal:'altitude'}];
  finite.scene[0].text={op:'if',condition:{op:'eq',left:{ref:'altitude'},right:{literal:'low'}},then:{literal:'ALT LOW'},else:{literal:'ALT HIGH'}};
  const captions=await compileWidget(finite);assert.equal(captions.artifact.textRuns,undefined);assert.equal(captions.artifact.frames.length,2);
});

test('dynamic text layout fails explicitly for unsupported artwork and budgets',()=>{
  for(const mutate of [s=>s.scene[0].font='sans',s=>s.scene[0].align='right',s=>s.scene[0].x={ref:'altitude'},s=>s.scene.push({id:'later',kind:'rectangle',x:0,y:0,width:4,height:4}),s=>s.scene=[{id:'group',kind:'group',children:s.scene}]]){
    const source=textSource();mutate(source);assert.throws(()=>preflightWidget(source),/Dynamic text/);
  }
  assert.throws(()=>preflightWidget(textSource(),{capabilities:{version:1,id:'tiny',rasterFormats:['rgb565le-a8'],maxWidth:2048,maxHeight:2048,maxFrames:4,maxAssetBytes:2097152,maxTotalBytes:8388608,maxResidentBytes:67108864,motion:true,audio:true,audioFormats:['wav-pcm16']}}),/frame count/);
  const motion=textSource();motion.motions=[{id:'move',from:{},to:{},tracks:[{node:'caption'}]}];
  assert.throws(()=>preflightWidget(motion),/Dynamic text does not support baked motion/);
});

test('dynamic text rejects overlapping painted strokes while preserving harmless stroke settings',()=>{
  for(const style of [{stroke:'#ffffff',strokeWidth:12},{stroke:{literal:'#ffffff'},strokeWidth:12},{stroke:'#ffffff',strokeWidth:{literal:12}}]){
    const source=textSource();source.scene[0]={...source.scene[0],...style,fontSize:24,opacity:.5};
    source.behavior.signals[0].characters=source.outputs[0].characters='AV';source.behavior.signals[0].initial='AV';
    assert.equal(validateWidgetSource(source).ok,false);assert.throws(()=>preflightWidget(source),/painted strokes/);
  }
  for(const style of [{stroke:'#ffffff',strokeWidth:0},{stroke:'#ffffff'},{stroke:'none',strokeWidth:12},{stroke:'transparent',strokeWidth:{literal:12}},{strokeWidth:12}]){
    const source=textSource();Object.assign(source.scene[0],style);assert.equal(validateWidgetSource(source).ok,true);assert.doesNotThrow(()=>preflightWidget(source));
  }
});

test('compiled text coverage and runtime values are bounded and checked',async()=>{
  const bundle=await compileWidget(textSource()),artifact=bundle.artifact;
  for(const mutate of [a=>a.textRuns[0].positions.pop(),a=>delete a.textRuns[0].positions[0].A,a=>a.textRuns[0].positions[0].A='absent',a=>a.textRuns[0].signal='missing',a=>a.textRuns[0].positions[0].A=a.frames[0].id]){
    const changed=structuredClone(artifact);mutate(changed);assert.equal(validateCompiledArtifact(changed).ok,false);
  }
  assert.throws(()=>validateTextRuns({},[],[]),/Invalid/);
  assert.deepEqual(textRunFrames(undefined,{values:{}}),[]);
  assert.throws(()=>textRunFrames(artifact.textRuns,{values:{altitude:123}}),/Invalid/);
  assert.throws(()=>textRunFrames(artifact.textRuns,{values:{altitude:'x'.repeat(17)}}),/Invalid/);
  assert.throws(()=>textRunFrames(artifact.textRuns,{values:{altitude:'?'}}),/Uncompiled/);
  const groupedKey=structuredClone(artifact),position=groupedKey.textRuns[0].positions[0];position.AL=position.A;delete position.A;delete position.L;
  assert.equal(validateCompiledArtifact(groupedKey).ok,false,'A multi-character object key cannot replace individual character slots');
});

test('text feedback stays supported while outgoing text controls fail admission with a useful error',async()=>{
  const message=/Text signals cannot publish controller inputs; use a feedback port/;
  const source=textSource(),bundle=await compileWidget(source);
  const outgoing=structuredClone(source);outgoing.inputs=outgoing.outputs;outgoing.outputs=[];
  outgoing.behavior.signals[0].source='local';outgoing.behavior.events=[];
  outgoing.behavior.outputs=[{id:'altitude',type:'text',maxLength:16,characters:source.outputs[0].characters,neutral:'ALT 0.0 m'}];
  const checked=validateWidgetSource(outgoing);assert.equal(checked.ok,false);assert.match(checked.error,message);
  await assert.rejects(compileWidget(outgoing),message);
  const malformed=structuredClone(bundle);malformed.artifact.inputs=malformed.artifact.outputs;malformed.artifact.outputs=[];
  const artifact=validateCompiledArtifact(malformed.artifact);assert.equal(artifact.ok,false);assert.match(artifact.error,message);
  const options={id:'text-panel',title:'Text',viewports:[{pageId:'page',title:'Page',width:320,height:320}]};
  const placement={id:'text',pageId:'page',label:'Text',bounds:{x:0,y:0,width:.75,height:.125},bundle};
  const panel=await createCompiledPanel(options,[placement]);assert.equal(panel.document.ui.feedbackWidgets[0].kind,'text');
  await assert.rejects(createCompiledPanel(options,[{...placement,bundle:malformed}]),message);
  const corrupt=structuredClone(panel),widget=corrupt.document.presentation.widgets[0];widget.inputBindings=[{portId:'altitude',controlId:'bad-control'}];
  corrupt.document.presentation.artifacts[0].artifact.inputs=[source.outputs[0]];
  assert.throws(()=>panelControlValue(corrupt,'text','altitude','ALT 123.4 m'),message);
  const internal=structuredClone(source);internal.outputs=[];internal.behavior.signals[0].source='local';internal.behavior.events=[];
  assert.equal(validateWidgetSource(internal).ok,true,'Local bounded text remains valid without a controller input');
});
