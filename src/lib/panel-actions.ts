import { companionPanelReason } from './companion-screen.ts';
import { sendPublication, stableCompanionId, type CompanionSend, type CompanionHostState, type CompanionPublication } from './companions.ts';

function panelInstances(state: CompanionHostState, panelId: string, knownHashes: readonly string[]) {
  const hashes = new Set(knownHashes);
  for (const publication of state.host?.publications ?? []) {
    if (publication.uiId === panelId && typeof publication.publicationHash === 'string') hashes.add(publication.publicationHash);
  }
  return (state.host?.instances ?? []).filter(instance =>
    typeof instance.publicationHash === 'string' && hashes.has(instance.publicationHash));
}

function applyAssignmentEdits(ids: unknown[], edits?: ReadonlyMap<string, boolean>) {
  const targets = new Set(ids.map(stableCompanionId));
  for (const [id, assigned] of edits ?? []) {
    if (assigned) targets.add(stableCompanionId(id));
    else targets.delete(stableCompanionId(id));
  }
  return [...targets];
}

export function panelAssignmentTargets(state: CompanionHostState, panelId: string, knownHashes: readonly string[], edits: ReadonlyMap<string, boolean>) {
  return applyAssignmentEdits(panelInstances(state, panelId, knownHashes).map(instance => instance.companionId), edits);
}

/** Mutable panel identities use immutable transport snapshots internally. */
export async function synchronizePanel(panel: CompanionPublication, previousHashes: string[], send: CompanionSend, selected?: string[] | ReadonlyMap<string, boolean>, options: {expectedHostToken?:string;reportApplication?:boolean} = {}): Promise<CompanionHostState> {

  const state = await send('companion_status');
  if(options.expectedHostToken!==undefined&&state.host?.snapshotToken!==options.expectedHostToken)throw new Error('Companion assignments changed. Prepare Save again.');
  const instances = state.host?.instances ?? [];
  const profileOwnedCompanions=new Set(instances.filter(instance=>instance.profileOwned===true).map(instance=>instance.companionId));
  const owned = panelInstances(state, panel.document.ui.id, [panel.publicationHash, ...previousHashes]);
  const desired = Array.isArray(selected)
    ? applyAssignmentEdits(selected)
    : applyAssignmentEdits(owned.map(instance => instance.companionId), selected);
  for(const companionId of desired) {
    if(selected!==undefined && !(state.host?.clients ?? []).some(c => c.companionId===companionId)) throw new Error('The selected companion is no longer paired.');
    if(!owned.some(i => i.companionId===companionId) && instances.filter(i => i.companionId===companionId).length>1) throw new Error('This companion has multiple controller assignments. Disconnect its extra assignments before assigning a panel.');
  }
  for(const id of desired)if(!profileOwnedCompanions.has(id)){
    const reason=companionPanelReason(panel,state,id);if(reason)throw new Error(reason);
  }
  const expectedHostToken=state.host?.snapshotToken;
  if(typeof expectedHostToken!=='string'||!expectedHostToken)throw new Error('Refresh companion assignments before saving.');
  const published=await sendPublication(panel,send,{selection:{expectedHostToken,...(selected===undefined?{}:{companionIds:desired})}});
  if(published.selectionCommitted!==true)throw new Error('The native panel selection was not acknowledged. Refresh before saving.');
  if(!options.reportApplication&&published.panelSaveApplication?.state==='failed')throw new Error(published.panelSaveApplication.error??'The panel was saved, but its active profile could not be updated.');
  return published;
}

export async function removePanelAssignments(hashes: string[], send: CompanionSend): Promise<void> {
  const state = await send('companion_status');
  for(const instance of state.host?.instances ?? []) {
    if(typeof instance.publicationHash==='string' && hashes.includes(instance.publicationHash)) await send('companion_unassign',{instanceId:stableCompanionId(instance.instanceId)});
  }
}
