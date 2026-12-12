import {compileWidget} from '../../packages/widget-compiler/src/compiler.ts';
import {canonicalWidget,createCompiledPixelDecoder,widgetDigest} from '../../packages/widget-runtime/src/artifact.ts';
import {createCompiledPanel} from '../../packages/widget-runtime/src/panel.ts';
import {CompiledWidgetPlayer} from '../../packages/widget-runtime/src/player.ts';
import {textRunFrames} from '../../packages/widget-runtime/src/text-runs.ts';

// Authentic authoring documents, compiled through the same product compiler as
// Widgets/Designer MCP. This helper never supplies simulator or browser feedback.
export function dcsTextSources(){
  const base={parameters:[],visualDomains:[],inputs:[],hitRegions:[],motions:[],sounds:[],assets:[]};
  const textDomain={type:'text',maxLength:16,characters:'ALT -0123456789.m'};
  return [{...base,id:'dcs-altitude-text',title:'Reported MSL altitude',size:{width:240,height:40},
    behavior:{version:1,signals:[{id:'altitude',source:'feedback',initial:'',...textDomain}],events:[{id:'feedback',updates:['altitude']}],regions:[]},
    outputs:[{id:'altitude',label:'Formatted altitude',signal:'altitude',...textDomain}],
    scene:[{id:'caption',kind:'text',x:2,y:28,text:{ref:'altitude'},font:'mono',fontSize:20,fill:'#ffffff'}]},
  {...base,id:'dcs-altitude-indicator',title:'Altitude warning',size:{width:40,height:40},
    behavior:{version:1,signals:[{id:'warning',source:'feedback',type:'boolean',initial:false}],events:[{id:'feedback',updates:['warning']}],regions:[]},
    outputs:[{id:'warning',label:'Warning',type:'boolean',signal:'warning'}],
    // Integer-aligned opaque pixels keep the indicator oracle independent of
    // browser premultiplied-alpha rounding at antialiased curve boundaries.
    scene:[{id:'lamp',kind:'rectangle',x:4,y:4,width:32,height:32,fill:{op:'if',condition:{ref:'warning'},then:{literal:'#ff2020'},else:{literal:'#203040'}}}]}];
}

export async function compileDcsTextPanel(id,{title='Real DCS formatted altitude',preset,presetLabel}={}){
  const sources=dcsTextSources(),bundles=await Promise.all(sources.map(source=>compileWidget(source,{motion:false,audio:false})));
  const panel=await createCompiledPanel({id,title,viewports:[{pageId:'page',title:'Altitude',width:320,height:320}]},[
    {id:'altitude',pageId:'page',label:'Reported MSL altitude',bounds:{x:.05,y:.1,width:.75,height:.125},bundle:bundles[0]},
    {id:'warning',pageId:'page',label:'Altitude warning',bounds:{x:.05,y:.3,width:.125,height:.125},bundle:bundles[1]},
    ...(preset?[{id:'preset',pageId:'page',label:presetLabel,bounds:{x:.05,y:.5,width:preset.artifact.width/320,height:preset.artifact.height/320},bundle:preset}]:[]),
  ]);
  const feedback=Object.fromEntries(panel.document.presentation.widgets.map(widget=>{
    const binding=widget.outputBindings[0],entry=panel.document.ui.feedbackWidgets.find(row=>row.id===binding.feedbackId);
    return [widget.id,{portId:`feedback:${entry.channelId}:${entry.id}`,channelId:entry.channelId}];
  }));
  const expectedPixels=async(text,warning)=>Promise.all(bundles.map(async(bundle,index)=>{
    const player=new CompiledWidgetPlayer(bundle),signal=index?'warning':'altitude';
    player.dispatch({type:'event',event:'feedback',nowMs:1,feedback:{[signal]:{status:'fresh',value:index?warning:text}}});
    const decoder=createCompiledPixelDecoder(bundle.artifact,bundle.assets);
    try{return widgetDigest(decoder.decode(player.frameId,textRunFrames(bundle.artifact.textRuns,player.state)));}finally{decoder.dispose();}
  }));
  return {sources,panel,feedback,expectedPixels,upload:{canonicalDocument:canonicalWidget(panel.document),publicationHash:panel.publicationHash,capabilityFingerprint:panel.capabilityFingerprint,assets:panel.assets}};
}
