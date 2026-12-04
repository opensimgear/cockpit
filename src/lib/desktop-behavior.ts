import type { ObservationState } from './streams/shared';

export type DesktopBehavior = {
  trayAvailable: boolean;
  trayError: string | null;
  autostartSupported: boolean;
  autostartObserved: boolean;
};

/** Only a retained desktop-runtime baseline authorizes desktop controls. */
export function desktopBehavior(state: ObservationState): DesktopBehavior | undefined {
  const payload = state.frame?.payload as Partial<DesktopBehavior> | undefined;
  if (state.status !== 'ready' || state.frame?.source !== 'desktop-runtime' || !payload
      || typeof payload.trayAvailable !== 'boolean'
      || (payload.trayError !== null && typeof payload.trayError !== 'string')
      || typeof payload.autostartSupported !== 'boolean'
      || typeof payload.autostartObserved !== 'boolean') return;
  return {
    trayAvailable: payload.trayAvailable, trayError: payload.trayError,
    autostartSupported: payload.autostartSupported, autostartObserved: payload.autostartObserved,
  };
}
