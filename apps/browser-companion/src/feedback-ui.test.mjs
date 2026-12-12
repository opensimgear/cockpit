import assert from 'node:assert/strict';
import test from 'node:test';
import * as artifactApi from '@opensimgear/widget-runtime/artifact';
import * as playerApi from '@opensimgear/widget-runtime/player';
import * as panelApi from '@opensimgear/widget-runtime/panel';
import { createToggleSource } from '../../../packages/widget-compiler/src/seeds.ts';
import { compileWidget } from '../../../packages/widget-compiler/src/compiler.ts';
import { createBrowserFeedback } from './feedback.ts';
const bundle=await compileWidget(createToggleSource(),{motion:false,audio:false});
const publication=await panelApi.createCompiledPanel({id:'panel',title:'Toggle panel',viewports:[{pageId:'page',title:'Page',width:480,height:320}]},[{id:'toggle-instance',pageId:'page',label:'Toggle',bounds:{x:0,y:0,width:.5,height:.45},bundle}]);

test('requested Toggle pixels move immediately while confirmation stays independently unknown',()=>{
 const player=new playerApi.CompiledWidgetPlayer(bundle),before=artifactApi.decodeCompiledFrame(bundle.artifact,bundle.assets,player.frameId);
 assert.equal(player.nextDeadline,undefined);
 const requested=player.dispatch({type:'event',event:'activate',nowMs:0});
 assert.equal(requested.state.values.requested,true);assert.equal(requested.state.values.quality,'unknown');assert.deepEqual(requested.effects.filter(e=>e.type==='emit'),[{type:'emit',port:'toggle',value:true}]);
 const after=artifactApi.decodeCompiledFrame(bundle.artifact,bundle.assets,player.frameId);assert.notDeepEqual(after,before);
 const disagree=player.dispatch({type:'event',event:'feedback',nowMs:10,feedback:{confirmed:{status:'fresh',value:false,provenance:'game-confirmed',sourceKind:'simulator'}}});
 assert.equal(disagree.state.values.requested,true);assert.equal(disagree.state.values.confirmed,false);assert.equal(disagree.state.values.quality,'fresh');assert.deepEqual(disagree.effects,[]);
 assert.equal(player.nextDeadline,1010);
 player.sample(1009);assert.equal(player.state.values.quality,'fresh');
 player.sample(1010);assert.equal(player.state.values.requested,true);assert.equal(player.state.values.quality,'stale');assert.equal(player.nextDeadline,undefined);
 player.dispatch({type:'event',event:'activate',nowMs:1012});assert.equal(player.state.values.requested,false);
});
test('browser feedback preserves each provenance stage and never emits an input effect',()=>{
 const identity={clientId:'browser',sessionId:'session',generation:'1',controllerInstanceId:'instance',publicationHash:publication.publicationHash};
 const channel=publication.document.ui.feedbackWidgets[0];
 for(const [index,provenance,sourceKind] of ['requested','local','host-accepted','host-submitted','game-confirmed'].map((stage,index)=>[index,stage,stage==='game-confirmed'?'simulator':'host'])){
  const feedback=createBrowserFeedback(),value={channelId:channel.channelId,outputId:channel.id,status:'fresh',value:true,provenance,sourceKind,sourceAgeMs:0,unit:'boolean'};
  const frame={version:1,type:'feedback',...identity,sequence:String(index+1),bindingGeneration:'1',mode:'snapshot',bindings:[{channelId:channel.channelId,outputId:channel.id}],values:[value]};
  feedback.accept(identity,frame,publication.document.ui,0);
  const sample=feedback.snapshot()[channel.channelId];assert.equal(sample.provenance,provenance);
  const event=panelApi.panelFeedbackEvents(publication,'toggle-instance',{[channel.channelId]:{status:sample.status,value:sample.value,sourceAgeMs:sample.sourceAgeMs,provenance:sample.provenance,sourceKind:sample.sourceKind}})[0];
  const player=new playerApi.CompiledWidgetPlayer(bundle),result=player.dispatch({type:'event',event:event.event,feedback:event.feedback,nowMs:0,suppressCues:true});
  assert.deepEqual(result.effects,[]);assert.equal(player.state.values.quality,provenance==='game-confirmed'?'fresh':'unknown');assert.equal(player.state.values.requested,false);
  feedback.disconnect();assert.equal(feedback.snapshot()[channel.channelId].status,'disconnected');
 }
});
