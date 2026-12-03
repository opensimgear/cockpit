import assert from 'node:assert/strict';
import test from 'node:test';
import {observeCompanionListener} from './observation.ts';

const deferred = () => { let resolve,reject;const promise=new Promise((yes,no)=>{resolve=yes;reject=no;});return {promise,resolve,reject}; };
const projection = (revision,enabled=false) => ({listener:{settingsRevision:revision,enabled,configuredEnabled:enabled},interfaces:['127.0.0.1']});
test('baseline, updates and visibility reopen use retained listener state without snapshot reads', async () => {
  const document = new EventTarget();document.hidden=false;globalThis.document=document;
  let subscriber,opens=0,closes=0,reads=0,current;
  const updates=[],errors=[];
  const observer=observeCompanionListener({
    observations:{subscribe(topic,listener){assert.equal(topic,'companion.listener');opens++;subscriber=listener;listener({status:'ready',frame:{payload:projection(opens)}});return()=>closes++;}},
    apply:value=>{current=value;updates.push(value);},unavailable:error=>errors.push(error),
    interfaces:interfaces=>{current={...current,interfaces};},readInterfaces:async()=>{reads++;return ['10.0.0.1'];},
  });
  const hidden = value => {document.hidden=value;document.dispatchEvent(new Event('visibilitychange'));};
  try {
    observer.setVisible(true);observer.setVisible(true);
    assert.equal(opens,1);assert.equal(current.listener.settingsRevision,1);
    subscriber({status:'ready',frame:{payload:projection(2,true)}});
    assert.equal(current.listener.enabled,true);assert.equal(reads,0);
    hidden(true);assert.equal(closes,1);await observer.focus();assert.equal(reads,0);
    hidden(false);assert.equal(opens,2);assert.equal(updates.length,3);assert.equal(reads,0);
    subscriber({status:'ready',frame:{payload:{listener:null,interfaces:[]}}});
    assert.match(errors.at(-1),/unavailable/);await observer.focus();assert.equal(reads,0);
    subscriber({status:'ready',frame:{payload:projection(3)}});
    await observer.focus();assert.equal(reads,1);assert.deepEqual(current.interfaces,['10.0.0.1']);
    observer.close();observer.close();observer.setVisible(true);assert.equal(opens,2);assert.equal(closes,2);
    subscriber({status:'ready',frame:{payload:projection(99)}});assert.equal(current.listener.settingsRevision,3);
  } finally {observer.close();delete globalThis.document;}
});

test('focus refresh is latched and cannot replace newer listener data or cross observation retirement', async () => {
  const document=new EventTarget();document.hidden=false;globalThis.document=document;
  let subscriber,current;
  const pending=[],errors=[];
  const observer=observeCompanionListener({
    observations:{subscribe(_topic,listener){subscriber=listener;return()=>{};}},
    apply:value=>{current=value;},unavailable:error=>errors.push(error),
    interfaces:interfaces=>{current={...current,interfaces};},
    readInterfaces:()=>{const request=deferred();pending.push(request);return request.promise;},
  });
  const deliver=value=>subscriber({status:'ready',frame:{payload:value}});
  try {
    observer.setVisible(true);await observer.focus();assert.equal(pending.length,0);
    deliver(projection(1));const first=observer.focus();await observer.focus();assert.equal(pending.length,1);
    deliver(projection(2,true));pending[0].resolve(['10.0.0.2']);await first;
    assert.equal(current.listener.settingsRevision,2);assert.equal(current.listener.enabled,true);
    assert.deepEqual(current.interfaces,['127.0.0.1'],'An earlier focus read cannot overwrite interfaces from a later frame.');
    const retired=observer.focus();subscriber({status:'lost',error:'gap'});assert.equal(errors.at(-1),'gap');
    deliver(projection(3));const live=observer.focus();assert.equal(pending.length,3);
    pending[1].resolve(['retired']);await retired;
    await observer.focus();assert.equal(pending.length,3,'Retired completion cannot clear the new focus latch.');
    assert.deepEqual(current.interfaces,['127.0.0.1']);
    pending[2].reject(Error('interfaces unavailable'));await live;
    assert.equal(current.listener.settingsRevision,3);
    const next=observer.focus();observer.close();pending[3].resolve(['closed']);await next;
    assert.deepEqual(current.interfaces,['127.0.0.1']);
  } finally {observer.close();delete globalThis.document;}
});
