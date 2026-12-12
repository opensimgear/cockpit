import type { CockpitRoute, CockpitView } from '../cockpit-history.ts';

export type View = CockpitView | 'gateways' | 'topology';

export function canonicalView(view: View): CockpitView {
  return view === 'gateways' || view === 'topology' ? 'devices' : view;
}

type Editor = {
  requestNavigation(proceed: () => void, cancel: () => void, preferences?: boolean): void;
};
type ProfileEditor = Editor & { getNavigation(): string | null };

/** A linked settings visit keeps its originating profile mounted. History
 * transitions to another editor first wait for the current editor to let go. */
export function approveHistoryVisit(
  current: View,
  target: CockpitRoute,
  origin: CockpitRoute | undefined,
  profiles: ProfileEditor | undefined,
  companions: Editor | undefined,
): Promise<boolean> {
  if (current === 'profiles' && profiles) {
    if (origin?.view === 'profiles' && origin.profileId === profiles.getNavigation()) return Promise.resolve(true);
    if (target.view === 'profiles' && target.profileId === profiles.getNavigation()) return Promise.resolve(true);
    return new Promise(resolve => {
      profiles.requestNavigation(() => resolve(true), () => resolve(false), target.view === 'preferences');
    });
  }
  if (current === 'companions' && companions) {
    return new Promise(resolve => {
      companions.requestNavigation(() => resolve(true), () => resolve(false));
    });
  }
  return Promise.resolve(true);
}
