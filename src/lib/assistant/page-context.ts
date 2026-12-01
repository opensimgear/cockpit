import type { CockpitRoute } from '../cockpit-history';

export type AssistantPageContext = {
  view: string;
  label: string;
  entityKind?: string;
  entityId?: string;
};

export type AssistantSettingsSection = 'general' | 'styling' | 'outputs' | 'companions' | 'ai';

const views = {
  overview: 'Overview', devices: 'Devices', device: 'Device', profiles: 'Profiles',
  companions: 'Companions', games: 'Games', activity: 'Activity', debug: 'Debug', preferences: 'Settings',
};
const settings = { general: 'General', styling: 'Styling', outputs: 'Devices', companions: 'Companions', ai: 'AI integration' };
const encoder = new TextEncoder();

function displayLabel(value: string): string {
  let label = '', bytes = 0;
  for (const character of value.replace(/[\u0000-\u001f\u007f-\u009f]/g, ' ')) {
    const length = encoder.encode(character).length;
    if (bytes + length > 256) break;
    label += character;
    bytes += length;
  }
  return label.trim();
}

/** Snapshot only navigation identity and its visible label, without editor or settings content. */
export function assistantPageContext(route: CockpitRoute, options: {
  entityName?: string;
  settingsSection?: AssistantSettingsSection;
} = {}): AssistantPageContext {
  let entity: { kind: string; id: string } | undefined;
  if (route.view === 'profiles' && route.profileId) entity = { kind: 'profile', id: route.profileId };
  else if (route.view === 'games' && route.gameId) entity = { kind: 'game', id: route.gameId };
  else if (route.view === 'devices' && route.componentId) entity = { kind: 'component', id: route.componentId };
  else if (route.view === 'device' && route.deviceId) entity = { kind: 'device', id: route.deviceId };
  else if (route.view === 'companions' && route.companion && route.companion.kind !== 'main') {
    entity = { kind: route.companion.kind, id: route.companion.id };
  }
  const section = views[route.view];
  const detail = route.view === 'preferences' ? settings[options.settingsSection ?? 'general']
    : options.entityName || (entity && entity.kind !== route.view && `${entity.kind[0].toUpperCase()}${entity.kind.slice(1)}`);
  const result: AssistantPageContext = { view: route.view, label: displayLabel(detail ? `${section} · ${detail}` : section) };
  if (entity && entity.id.trim() && encoder.encode(entity.id).length <= 512 && !/[\u0000-\u001f\u007f-\u009f]/.test(entity.id)) {
    result.entityKind = entity.kind;
    result.entityId = entity.id;
  }
  return result;
}
