import assert from 'node:assert/strict';
import {randomUUID} from 'node:crypto';
import {compileWidget} from '../../packages/widget-compiler/src/compiler.ts';
import {dcsTextSources} from './dcs-text-panel-fixture.mjs';

export async function verifyBoundedTextMcp({call,writer,reader,submit,target}){
  const source=dcsTextSources()[0],result=await submit({operationId:randomUUID(),input:{kind:'widget',source,parameters:{},width:240,height:40},target});
  assert.deepEqual(result.artifact,await compileWidget(source,{width:240,height:40,motion:false,audio:false}),'MCP compiler must preserve exact bounded text pixels and source identity');
  assert.equal(result.artifact.artifact.textRuns[0].positions.length,16);
  const ready=await call(writer,'designer_try_begin',{operationId:randomUUID(),artifactId:result.artifactId,expectedHash:result.artifactHash});
  assert.equal(ready.ok,true,JSON.stringify(ready));const tryId=ready.data.tryId;
  const args=(sequence,value)=>({operationId:randomUUID(),tryId,expectedSequence:sequence,advanceMs:0,events:[{kind:'feedback',channelId:'altitude',sample:{status:'fresh',value}}]});
  const first=args(0,'ALT -123.4 m');
  await assert.rejects(()=>call(reader,'designer_try_step',first),/does not permit changes/i);
  const accepted=await call(writer,'designer_try_step',first);assert.equal(accepted.ok,true,JSON.stringify(accepted));assert.equal(accepted.data.sequence,1);
  assert.deepEqual((await call(writer,'designer_try_step',first)).data,accepted.data,'Exact MCP retry must retain its prior text simulation result');
  assert.equal((await call(writer,'designer_try_step',args(1,'ALT ? m'))).ok,false,'An undeclared glyph must reject the entire simulation step');
  assert.equal((await call(writer,'designer_try_step',args(1,'ALT '+'1'.repeat(20)+' m'))).ok,false,'Overlength text must reject the entire simulation step');
  const next=await call(writer,'designer_try_step',args(1,'ALT 456.7 m'));assert.equal(next.ok,true,JSON.stringify(next));assert.equal(next.data.sequence,2);
  const ended=await call(writer,'designer_try_end',{operationId:randomUUID(),tryId});assert.equal(ended.data.state,'ended');
  assert.equal((await call(writer,'designer_try_step',args(2,'ALT 0.0 m'))).ok,false,'Ended text sessions must not accept later feedback');
}
