import assert from 'node:assert/strict';
import test from 'node:test';
import {altitudeTiming,traceAltitudeWorker,verifyStallReleases} from './profile-companion-timing.mjs';

const canvas = (at, lit) => ({kind:'canvas', at, lit});
const frame = (at, value, extra = {}) => ({
  kind:'feedback', generation:1, bindingGeneration:1, sequence:at, at, value,
  status:'fresh', sourceAgeMs:20, queueMs:1, ...extra,
});

test('the overload scenario requires a measured gap per neutral release and rejects replay', () => {
  const sample = (value, gapMs) => ({
    sent:[true,false,value].map(value=>({type:'input', changes:[{controlId:'preset_in_toggle',value}]})),
    events:[0,0,gapMs].map(gapMs=>({kind:'input',gapMs})),
  });
  verifyStallReleases(sample(false, 1200), 2);
  assert.throws(()=>verifyStallReleases(sample(true, 1200), 2), /replay/);
  assert.throws(()=>verifyStallReleases(sample(false, 1000), 2), /measured/);
  assert.throws(()=>verifyStallReleases(sample(false, null), 2), /measured/);
  assert.throws(()=>verifyStallReleases(sample(false, 1200), 3), /after resume/);
});

test('worker queue and page-to-canvas include independent observations', () => {
  const timing = altitudeTiming([
    canvas(0, false), frame(1, true, {queueMs:150}), frame(2, true),
    frame(3, undefined, {status:undefined}), canvas(7, true), canvas(8, true),
    frame(10, false), canvas(11, false),
  ]);
  assert.deepEqual(timing.workerToPageMs, {count:4, p50:1, p95:150, p99:150, max:150});
  assert.equal(timing.reportedSourceAgeMs.count, 3);
  assert.equal(timing.reportedSourceAgeMs.max, 20);
  assert.equal(timing.missingTimestamps, 0);
  assert.deepEqual(timing.matches.map(row => [row.sequence, row.pageToCanvasMs]), [[1,6], [10,1]]);
  assert.deepEqual(timing.pageToCanvasMs, {count:2, p50:1, p95:6, p99:6, max:6});
});

test('a stale sample, replaced owner or superseding value cannot claim a later paint', () => {
  for (const change of [{status:'stale'}, {bindingGeneration:2}, {generation:2}, {value:false}]) {
    const timing = altitudeTiming([
      canvas(0, false), frame(1, true), frame(2, undefined, {queueMs:null, ...change}), canvas(3, true),
    ]);
    assert.equal(timing.cancelled, 1);
    assert.equal(timing.missingTimestamps, 1);
    assert.equal(timing.pending, false);
    assert.equal(timing.pageToCanvasMs.count, 0);
  }
});

test('unknown initial pixels and missing writes never invent a duration', () => {
  const timing = altitudeTiming([canvas(0, null), frame(1, true), canvas(2, true), frame(3, false)]);
  assert.equal(timing.pageToCanvasMs.count, 0);
  assert.equal(timing.pending, true);
});

test('passive probe forwards messages and canvas calls without changing them', t => {
  const outgoing = [], writes = [];
  class SharedWorker {
    port = Object.assign(new EventTarget(), {
      postMessage(...args) { outgoing.push(args); return true; },
    });
  }
  class CanvasRenderingContext2D {
    canvas = {matches:selector => selector.includes('dcs-altitude-indicator')};
    putImageData(...args) { writes.push(args); return 'painted'; }
  }
  globalThis.window = {SharedWorker};
  globalThis.CanvasRenderingContext2D = CanvasRenderingContext2D;
  t.after(() => {
    delete globalThis.window;
    delete globalThis.CanvasRenderingContext2D;
  });
  traceAltitudeWorker('warn');
  const worker = new window.SharedWorker();
  const message = {frame:{type:'input', changes:[true]}};
  assert.equal(worker.port.postMessage(message, []), true);
  assert.deepEqual(outgoing, [[message, []]]);
  worker.port.postMessage({type:'page-activity'});
  worker.port.postMessage(message);
  const emit = data => worker.port.dispatchEvent(new MessageEvent('message', {data}));
  emit({type:'connected'});
  const canvas = new CanvasRenderingContext2D();
  const draw = data => {
    const image = {width:1, height:1, data:new Uint8ClampedArray(data)};
    assert.equal(canvas.putImageData(image, 0, 0), 'painted');
    assert.deepEqual(writes.at(-1), [image,0,0]);
  };
  draw([33,49,66,255]);
  const feedback = {values:[{channelId:'text'}, {channelId:'warn', status:'fresh', value:true}]};
  emit({reply:{type:'feedback', feedback}, sentAt:performance.timeOrigin + performance.now() - 150});
  draw([255,32,33,255]);
  emit({reply:{feedback:{values:[]}}});
  draw([0,0,0,0]);
  const trace = window.__altitudeWire;
  assert.deepEqual(trace.sent, [message.frame,message.frame]);
  assert.equal(trace.events[0].gapMs,null);
  assert.ok(Number.isFinite(trace.events[1].gapMs));
  assert.equal(trace.received.length, 2);
  assert.equal(trace.received[0].feedback, feedback);
  const timing = altitudeTiming(trace.events);
  assert.ok(timing.workerToPageMs.max >= 149);
  assert.equal(timing.missingTimestamps, 1);
  assert.equal(timing.matches.length, 1);
  assert.equal(timing.matches[0].lit, true);
});
