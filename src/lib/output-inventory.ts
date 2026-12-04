import type { ObservationState } from './streams/shared';
import type { NativeSystemInventory } from './system-inventory-providers';

export type OutputInventory = {
  ready: boolean;
  observedAt: number | null;
  virtualDevices: { id: string; name: string; status: string; owner: string | null }[];
  diagnostics: string[];
};

type RecordValue = Record<string, unknown>;
const record = (value: unknown): value is RecordValue => !!value && typeof value === 'object' && !Array.isArray(value);
const nullableString = (value: unknown) => value === null || typeof value === 'string';
export function outputDrivers(value: unknown): value is NativeSystemInventory['drivers'] & {observationError?: string} {
  if (!record(value) || typeof value.supported !== 'boolean'
      || (value.observationError !== undefined && typeof value.observationError !== 'string')) return false;
  return ['vjoy', 'hidhide'].every(key => {
    const driver = value[key];
    return record(driver) && (driver.installed === null || typeof driver.installed === 'boolean')
      && nullableString(driver.version) && nullableString(driver.error);
  });
}

/** An absolute retained summary; commands never replace this authority. */
export function outputInventory(state: ObservationState): OutputInventory | null {
  if (state.status !== 'ready' || state.frame?.source !== 'system-inventory'
      || state.frame.topic !== 'system.inventory' || !['snapshot', 'change'].includes(state.frame.kind)) return null;
  const value = state.frame.payload;
  if (!record(value) || typeof value.ready !== 'boolean'
      || !Array.isArray(value.virtualDevices) || !Array.isArray(value.diagnostics)
      || !value.diagnostics.every(message => typeof message === 'string')) return null;
  if (!value.ready) {
    return value.observedAt === null && value.virtualDevices.length === 0 && value.diagnostics.length === 0
      ? {ready:false,observedAt:null,virtualDevices:[],diagnostics:[]} : null;
  }
  if (!Number.isSafeInteger(value.observedAt) || (value.observedAt as number) <= 0) return null;
  const ids = new Set<string>();
  for (const slot of value.virtualDevices) {
    if (!record(slot) || typeof slot.id !== 'string' || !slot.id || ids.has(slot.id)
        || typeof slot.name !== 'string' || typeof slot.status !== 'string' || !nullableString(slot.owner)) return null;
    ids.add(slot.id);
  }
  return structuredClone({ready:true,observedAt:value.observedAt,virtualDevices:value.virtualDevices,diagnostics:value.diagnostics}) as OutputInventory;
}
