import type { CompanionHostState } from '../companions';
import type { SharedObservations } from '../streams/shared';
import { visibleObservation } from '../visible-observation.ts';

type Projection = Pick<CompanionHostState, 'listener' | 'interfaces'>;
/** Listener state comes only from retained delivery; focus reads refresh interfaces. */
export function observeCompanionListener(options: {
  observations: Pick<SharedObservations, 'subscribe'>;
  apply: (projection: Projection) => void;
  unavailable: (message: string) => void;
  interfaces: (addresses: string[]) => void;
  readInterfaces: () => Promise<string[]>;
}) {
  let closed = false;
  let ready = false;
  let generation = 0;
  let reading: object | undefined;
  const retire = (message = '') => {
    ready = false;
    generation++;
    reading = undefined;
    options.unavailable(message);
  };
  const reader = visibleObservation(options.observations, 'companion.listener', state => {
    if (closed) return;
    if (state.status !== 'ready') {
      retire(state.error ?? '');
      return;
    }
    const projection = state.frame?.payload as Projection | undefined;
    if (!projection?.listener || typeof projection.listener.enabled !== 'boolean'
      || !Number.isSafeInteger(projection.listener.settingsRevision)) {
      retire('Companion listener settings are unavailable.');
      return;
    }
    ready = true;
    generation++;
    options.apply(projection);
  }, () => retire());
  return {
    setVisible: reader.setVisible,
    async focus() {
      if (closed || !ready || document.hidden || reading) return;
      const request = {};
      const version = generation;
      reading = request;
      try {
        const addresses = await options.readInterfaces();
        if (!closed && ready && !document.hidden && version === generation) options.interfaces(addresses);
      } catch {
        // Interface refresh failure does not invalidate retained listener state.
      } finally {
        if (reading === request) reading = undefined;
      }
    },
    close() {
      closed = true;
      reader.close();
    },
  };
}
