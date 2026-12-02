import test from 'node:test';
import assert from 'node:assert/strict';
import {validateBehaviorDefinition,createBehaviorState,reduceBehavior} from '../src/behavior.ts';

const text={type:'text',maxLength:8,characters:'0123456789.-+ '};
function definition(){return {version:1,signals:[{id:'display',source:'feedback',...text,initial:'',freshnessMs:100}],events:[{id:'update',updates:['display']}],regions:[]};}
test('bounded text feedback accepts changing formatted strings, clears and expires',()=>{
  const d=definition();assert.equal(validateBehaviorDefinition(d).ok,true);
  let state=createBehaviorState(d);
  for(const [nowMs,value] of [[1,'-123.4'],[2,'+56.7'],[3,'']]){
    const result=reduceBehavior(d,state,{type:'event',event:'update',nowMs,feedback:{display:{status:'fresh',value}}});
    assert.equal(result.error,undefined);assert.equal(result.state.values.display,value);state=result.state;
  }
  state=reduceBehavior(d,state,{type:'event',event:'update',nowMs:4,feedback:{display:{status:'fresh',value:'123'}}}).state;
  assert.equal(reduceBehavior(d,state,{type:'tick',nowMs:104}).state.values.display,'');
  for(const value of ['123456789','NaN','é','\n']){
    const result=reduceBehavior(d,state,{type:'event',event:'update',nowMs:5,feedback:{display:{status:'fresh',value}}});
    assert.match(result.error,/invalid value|outside signal domain/);assert.equal(result.state.values.display,'123');
  }
});
test('text declarations reject unsafe alphabets and assignment domains',()=>{
  for(const patch of [{maxLength:0},{maxLength:33},{characters:''},{characters:'00'},{characters:'é'},{characters:'\n'}]){
    const d=definition();Object.assign(d.signals[0],patch);assert.equal(validateBehaviorDefinition(d).ok,false);
  }
  const d=definition();d.signals[0].source='input';delete d.signals[0].freshnessMs;
  d.outputs=[{id:'result',...text,neutral:''}];
  d.regions=[{id:'r',initial:'ready',states:['ready'],transitions:[{id:'emit',from:'*',event:'update',actions:[{type:'emit',port:'result',value:{ref:'display'}}]}]}];
  assert.equal(validateBehaviorDefinition(d).ok,true);
  d.outputs[0].maxLength=7;assert.equal(validateBehaviorDefinition(d).ok,false);
  d.outputs[0]={id:'result',type:'enum',values:['ready'],neutral:'ready'};assert.equal(validateBehaviorDefinition(d).ok,false);
});
