import {summarize} from './dcs-panel-presentation-timing.mjs';
import assert from 'node:assert/strict';

// Runs as a Playwright init script. Timestamp receipt before the application
// listener, then inspect the pixels handed to the real canvas implementation.
export function traceAltitudeWorker(channelId) {
  const trace = window.__altitudeWire = {sent:[], received:[], events:[]};
  const Native = window.SharedWorker;
  window.SharedWorker = class extends Native {
    constructor(...args) {
      super(...args);
      this.port.addEventListener('message', ({data}) => {
        const at = performance.now();
        const feedback = data?.reply?.feedback;
        if (!feedback) return;
        const sample = feedback.values.find(value => value.channelId === channelId);
        trace.events.push({
          kind:'feedback', at,
          queueMs:Number.isFinite(data.sentAt) ? Math.max(0, performance.timeOrigin + at - data.sentAt) : null,
          generation:feedback.generation, bindingGeneration:feedback.bindingGeneration, sequence:feedback.sequence,
          status:sample?.status, value:sample?.value, sourceAgeMs:sample?.sourceAgeMs,
        });
        trace.received.push({type:data.reply.type, feedback});
      });
      const post = this.port.postMessage.bind(this.port);
      let lastActivity;
      this.port.postMessage = (data, ...rest) => {
        if (data.type === 'page-activity') lastActivity = performance.now();
        if (data.frame?.type === 'input') {
          const at = performance.now();
          trace.events.push({kind:'input', at, gapMs:lastActivity === undefined ? null : at - lastActivity});
          lastActivity = at;
          trace.sent.push({type:'input', changes:data.frame.changes});
        }
        return post(data, ...rest);
      };
    }
  };
  const context = CanvasRenderingContext2D.prototype;
  const put = context.putImageData;
  context.putImageData = function(image, ...args) {
    const result = put.call(this, image, ...args);
    const at = performance.now();
    if (this.canvas.matches('[data-artifact-id="dcs-altitude-indicator"] canvas')) {
      const offset = (Math.floor(image.height / 2) * image.width + Math.floor(image.width / 2)) * 4;
      const rgba = image.data.slice(offset, offset + 4).join(',');
      // The compiled indicator stores #ff2020 and #203040 as RGB565. The
      // presentation probe sees their decoded 8-bit channels on the canvas.
      const lit = rgba === '255,32,33,255' ? true : rgba === '33,49,66,255' ? false : null;
      trace.events.push({kind:'canvas', at, lit, rgba});
    }
    return result;
  };
}

// Only the explicit overload scenario can accept an additional input frame.
// Each release needs its own observed gap since the last activity or input.
export function verifyStallReleases(worker, beforePause) {
  const inputs = worker.events.filter(event => event.kind === 'input');
  assert.equal(inputs.length, worker.sent.length);
  assert.ok(beforePause >= 2 && inputs.length > beforePause, 'The paused page must release controls after resume');
  const neutral = {type:'input', changes:[{controlId:'preset_in_toggle', value:false}]};
  assert.deepEqual(worker.sent.slice(0,2), [
    {type:'input', changes:[{controlId:'preset_in_toggle', value:true}]}, neutral,
  ]);
  for (let index = 2; index < inputs.length; index++) {
    assert.deepEqual(worker.sent[index], neutral, 'Overload must never replay a press or another control');
    assert.ok(inputs[index].gapMs > 1000, 'Extra release requires a measured page activity gap over one second');
  }
}

// Match the first delivery for a changed value to the next visible transition.
// Refreshes must not shorten the measured interval. A withdrawal or replacement
// can cancel work, so it must never be credited for a later state change.
export function altitudeTiming(events) {
  const queue = [], ages = [], matches = [];
  let pending, lit, generation, missingTimestamps = 0, cancelled = 0;
  for (const event of events) {
    if (event.kind === 'feedback') {
      if (Number.isFinite(event.queueMs)) queue.push(event.queueMs);
      else missingTimestamps++;
      const next = JSON.stringify([event.generation, event.bindingGeneration]);
      if (next !== generation) {
        if (pending) cancelled++;
        pending = undefined;
        generation = next;
      }
      if (event.status === undefined) continue; // delta for the other widget
      const valid = event.status === 'fresh' && typeof event.value === 'boolean';
      if (pending && (!valid || pending.value !== event.value)) {
        cancelled++;
        pending = undefined;
      }
      if (!valid) continue;
      if (Number.isFinite(event.sourceAgeMs)) ages.push(event.sourceAgeMs);
      if (typeof lit === 'boolean' && event.value !== lit) pending ??= event;
    } else if (event.kind === 'canvas' && typeof event.lit === 'boolean') {
      if (pending && event.lit !== lit && pending.value === event.lit && event.at >= pending.at) {
        matches.push({
          generation:pending.generation, bindingGeneration:pending.bindingGeneration, sequence:pending.sequence,
          lit:event.lit, pageToCanvasMs:event.at - pending.at,
        });
        pending = undefined;
      }
      lit = event.lit;
    }
  }
  return {
    workerToPageMs:summarize(queue), missingTimestamps,
    reportedSourceAgeMs:summarize(ages), pageToCanvasMs:summarize(matches.map(row => row.pageToCanvasMs)),
    cancelled, pending:Boolean(pending), matches,
  };
}
