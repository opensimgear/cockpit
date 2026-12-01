import type { LibraryModel, RuntimeModel, ModelState } from './profile-read-models/models';
import { diagramLayout } from './profile-diagram';
import { DEFAULT_PROFILE_ID, MAX_PROFILES, captureProfileSession, parseProfileDocument, profileAssignmentsError, profileDocumentError, type DeepReadonly, type ProfileDocument, type ProfileLocalAssignment, type ProfileResult, type ProfileSession, type ProfileSummary } from './profiles';
import type { ProfileInventoryClient, ResourcePage, ResourceSummary } from './profile-inventory';
import { profileTabNodeIds, profileStampVehicleNodes } from './profile-vehicle-tabs';
import {profileBrokenResourceError} from './profile-resource-state';
import type { ProfileEditorOpenConfirmation, ProfileEditorOpenSource } from './profile-editor-open';
export const PROFILE_RESOURCE_CAPACITY = 64;
export const PROFILE_BLOCK_WIDTH = 288;
export const PROFILE_BLOCK_HEIGHT = 128;
export type EditorSaveResult = ProfileResult & {
    document: ProfileDocument;
    assignments: ProfileLocalAssignment[];
    profiles: ProfileSummary[];
};
export type ProfileEditorApi = {
    list(): Promise<ProfileResult>;
    getAssignments(id: string): Promise<ProfileResult>;
    editorSave(document: ProfileDocument, expectedRevision: number | null, assignments: ProfileLocalAssignment[]): Promise<EditorSaveResult>;
};
export type ProfileDraft = {
    document: ProfileDocument;
    assignments: ProfileLocalAssignment[];
    baseDocument: ProfileDocument;
    baseAssignments: ProfileLocalAssignment[];
    baseRevision: number | null;
};
export type ProfileSaveNotification = Readonly<{ message: string; kind: 'info' | 'warning' }>;
export type ProfileWorkspaceState = {
    view: 'list' | 'editor';
    profiles: ProfileSummary[];
    session: DeepReadonly<ProfileSession> | null;
    editor: ProfileDraft | null;
    inventory: DeepReadonly<ResourceSummary>[];
    inventoryLoaded: boolean;
    busy: boolean;
    inventoryBusy: boolean;
    readOnly: boolean;
    diagnostics: string[];
    error: string;
    inventoryError: string;
};
const clone = <T>(value: T): T => JSON.parse(JSON.stringify(value));
const uuid = (value: string) => /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/.test(value) && value !== DEFAULT_PROFILE_ID;
const freeze = <T>(value: T): DeepReadonly<T> => { if (value && typeof value === 'object' && !Object.isFrozen(value)) {
    Object.values(value).forEach(freeze);
    Object.freeze(value);
} return value as DeepReadonly<T>; };
export function profileResourceKind(resource: Pick<ResourceSummary, 'resourceType'>): 'device' | 'companion' | 'game' {
    return resource.resourceType === 'companion' ? 'companion' : resource.resourceType === 'game-integration' ? 'game' : 'device';
}
export function profileCategory(resource: Pick<ResourceSummary, 'resourceType'>): string {
    return { 'host-controller': 'Physical controller', 'osg-module': 'OSG peripheral', companion: 'Companion', 'game-integration': 'Game integration' }[resource.resourceType];
}
export function profileAutoLayout(ids: string[], bindings:readonly DeepReadonly<ProfileDocument['bindings'][number]>[]=[]): ProfileDocument['editor']['positions'] {
    if(bindings.length)return diagramLayout(ids,bindings,PROFILE_BLOCK_WIDTH,PROFILE_BLOCK_HEIGHT);
    const columns = Math.max(1, Math.ceil(Math.sqrt(ids.length)));
    return ids.map((nodeId, index) => ({ nodeId, x: 48 + index % columns * (PROFILE_BLOCK_WIDTH + 48), y: 48 + Math.floor(index / columns) * (PROFILE_BLOCK_HEIGHT + 48) }));
}
export function blankProfile(id: string, name = 'New profile'): ProfileDocument {
    if (!uuid(id))
        throw new Error('A new profile requires a fresh canonical UUID.');
    const document: ProfileDocument = { schemaVersion: 2, id, name, revision: 1, eligibility: { gameIds: [] }, resources: [], bindings: [], processingNodes: [], virtualOutputs: [], visibility: [], overrides: [], companionAssignments: [], editor: { positions: [], viewport: { x: 0, y: 0, zoom: 1 } } };
    const error = profileDocumentError(document);
    if (error)
        throw new Error(error);
    return document;
}
const boundedName = (name: string) => [...name.trim()].slice(0, 80).join('') || 'Resource';
function freshResourceId(document: ProfileDocument): string {
    const used = new Set([...document.resources, ...document.processingNodes, ...document.virtualOutputs,...(document.desktopOutputs??[])].map(node => node.id));
    for (let n = 1; n <= 400; n++)
        if (!used.has(`resource-${n}`))
            return `resource-${n}`;
    throw new Error('No resource identity is available.');
}
/** Native identities stay solely in machine assignments, never in the portable document. */
export function addProfileResources(document: ProfileDocument, assignments: ProfileLocalAssignment[], resources: readonly DeepReadonly<ResourceSummary>[], activeVehicleTabId = ''): {
    document: ProfileDocument;
    assignments: ProfileLocalAssignment[];
} {
    const scope = profileTabNodeIds(document, activeVehicleTabId);
    const known = new Set(assignments.filter(assignment => scope.has(assignment.resourceId)).map(assignment => assignment.sourceId));
    const incoming = resources.filter(resource => !known.has(resource.id)).sort((a, b) => a.resourceType === b.resourceType ? (a.id < b.id ? -1 : a.id > b.id ? 1 : 0) : a.resourceType < b.resourceType ? -1 : 1);
    if (new Set(incoming.map(resource => resource.id)).size !== incoming.length)
        throw new Error('Inventory contains duplicate resource identities. Refresh before adding resources.');
    if (document.resources.length + incoming.length > PROFILE_RESOURCE_CAPACITY)
        throw new Error(`This inventory needs ${document.resources.length + incoming.length} resource blocks; a profile supports ${PROFILE_RESOURCE_CAPACITY}. Add a smaller explicit selection from inventory. No resources were omitted or added.`);
    const next = clone(document), local = clone(assignments);
    for (const resource of incoming) {
        const id = freshResourceId(next);
        next.resources.push({ id, name: boundedName(resource.name), kind: profileResourceKind(resource), required: false, ports: [] });
        local.push({ resourceId: id, sourceId: resource.id, ports: [] });
    }
    const placed = new Set(next.editor.positions.map(position => position.nodeId));
    const missing = [...next.resources, ...next.processingNodes, ...next.virtualOutputs,...(next.desktopOutputs??[])].map(node => node.id).filter(id => !placed.has(id));
    const bottom = next.editor.positions.reduce((value, position) => Math.max(value, position.y + PROFILE_BLOCK_HEIGHT + 48), 0);
    next.editor.positions.push(...profileAutoLayout(missing).map(position => ({ ...position, y: position.y + bottom })));
    profileStampVehicleNodes(document, next, activeVehicleTabId);
    const error = profileDocumentError(next) || profileAssignmentsError(local);
    if (error)
        throw new Error(error);
    return { document: next, assignments: local };
}
export function seedProfile(id: string, resources: readonly DeepReadonly<ResourceSummary>[], name = 'New profile'): {
    document: ProfileDocument;
    assignments: ProfileLocalAssignment[];
} {
    if (resources.length > PROFILE_RESOURCE_CAPACITY)
        throw new Error(`Inventory contains ${resources.length} resources; a profile supports ${PROFILE_RESOURCE_CAPACITY}. Start with an explicit selection of at most ${PROFILE_RESOURCE_CAPACITY} resources. Nothing was truncated or saved.`);
    return addProfileResources(blankProfile(id, name), [], resources);
}
export function copyProfile(document: ProfileDocument, id: string, existingNames: readonly string[] = []): ProfileDocument {
    const next = clone(document);
    if (!uuid(id) || id === document.id)
        throw new Error('A copy requires a new independent canonical UUID.');
    next.id = id;
    next.revision = 1;
    const names = new Set(existingNames);
    for (let number = 0; ; number++) {
        const suffix = number ? ` copy ${number}` : ' copy';
        next.name = `${[...document.name].slice(0, 80 - suffix.length).join('')}${suffix}`;
        if (!names.has(next.name)) break;
    }
    return parseProfileDocument(JSON.stringify(next));
}
export function profileEditorDirty(editor: DeepReadonly<ProfileDraft>): boolean {
    return editor.baseRevision === null || JSON.stringify(editor.document) !== JSON.stringify(editor.baseDocument) || JSON.stringify(editor.assignments) !== JSON.stringify(editor.baseAssignments);
}
const structure = (value: unknown) => JSON.stringify(value, (_key,item) => item && typeof item === 'object' && !Array.isArray(item) ? Object.fromEntries(Object.entries(item).sort(([a],[b])=>a.localeCompare(b))) : item);
/** Library metadata never changes the editor draft, history or native runtime session. */
export function mergeProfileLibrary(state: ProfileWorkspaceState, model: DeepReadonly<LibraryModel>): ProfileWorkspaceState {
    return {...state,profiles:clone(model.profiles) as ProfileSummary[],diagnostics:[...model.diagnostics],readOnly:model.readOnly};
}
function draft(document: ProfileDocument, assignments: ProfileLocalAssignment[], baseRevision: number | null): ProfileDraft {
    const checked = parseProfileDocument(JSON.stringify(document));
    const error = profileAssignmentsError(assignments);
    if (error)
        throw new Error(error);
    return { document: checked, assignments: clone(assignments), baseDocument: clone(checked), baseAssignments: clone(assignments), baseRevision };
}
/** Editing completeness is feedback after persistence, never a condition for saving. */
function saveWarnings(document: ProfileDocument, assignments: ProfileLocalAssignment[], inventory: readonly DeepReadonly<ResourceSummary>[], inventoryLoaded: boolean): string {
    const endpoint = (port: { nodeId: string; portId: string }) => JSON.stringify([port.nodeId, port.portId]);
    const bound = new Set(document.bindings.flatMap(binding => [endpoint(binding.from), endpoint(binding.to)]));
    const ports = [
        ...document.resources.flatMap(resource => resource.ports.map(port => ({ nodeId: resource.id, portId: port.id }))),
        ...document.processingNodes.flatMap(node => [...node.inputs, ...node.outputs].map(port => ({ nodeId: node.id, portId: port.id }))),
    ];
    const unconnected = ports.filter(port => !bound.has(endpoint(port))).length;
    const used = (resource: ProfileDocument['resources'][number]) => resource.ports.length || document.companionAssignments.some(panel => panel.resourceId === resource.id)
        || document.visibility.some(intent => intent.resourceId === resource.id && intent.mode === 'hidden-while-active')
        || document.overrides.some(intent => intent.resourceId === resource.id);
    const unassigned = document.resources.filter(resource => used(resource) && !assignments.some(assignment => assignment.resourceId === resource.id)).length;
    const offline = inventoryLoaded ? document.resources.filter(resource => {
        const assignment = assignments.find(assignment => assignment.resourceId === resource.id);
        return used(resource) && assignment && inventory.find(source => source.id === assignment.sourceId)?.availability !== 'online';
    }).length : 0;
    return [
        unassigned ? `${unassigned} component${unassigned === 1 ? ' is' : 's are'} unassigned` : '',
        offline ? `${offline} component${offline === 1 ? ' is' : 's are'} offline or unavailable` : '',
        unconnected ? `${unconnected} selected port${unconnected === 1 ? ' is' : 's are'} not connected` : '',
    ].filter(Boolean).join('; ');
}
/** Local authoring state. Its API deliberately has no select/apply/start methods. */
export class ProfileEditorStore {
    private value: ProfileWorkspaceState = { view: 'list', profiles: [], session: null, editor: null, inventory: [], inventoryLoaded: false, busy: false, inventoryBusy: false, readOnly: false, diagnostics: [], error: '', inventoryError: '' };
    private listeners = new Set<(state: DeepReadonly<ProfileWorkspaceState>) => void>();
    private saveListeners = new Set<(notification: ProfileSaveNotification) => void>();
    private epoch = 0;
    private mount = 0;
    private inventoryEpoch = 0;
    private inventoryVersion = 0;
    private inventorySignature = '';
    private inventoryCursor?: Pick<ResourcePage, 'session' | 'revision'>;
    private savedRefreshing = false;
    private libraryObservation: ModelState<LibraryModel> | null = null;
    private observedRequest = '';
    private observedReading = false;
    /** Summaries replace atomically. Passive observations never touch a dirty draft. */
    observeLibrary(state: ModelState<LibraryModel>): void {
        this.libraryObservation = state;
        if (state.status !== 'ready' || !state.value) return;
        this.set(mergeProfileLibrary(this.value,state.value));
        void this.refreshObserved();
    }
    observeRuntime(state: ModelState<RuntimeModel>): void {
        if (state.status === 'ready' && state.value) this.set({session:state.value.session});
    }
    private observationKey(id: string, state = this.libraryObservation): string {
        const version = state?.status === 'ready' ? state.value?.versions[id] : undefined;
        return version === undefined ? '' : JSON.stringify([state?.clockId,state?.session,state?.generation,id,version]);
    }
    private async refreshObserved(): Promise<void> {
        const state = this.libraryObservation, captured = this.value.editor;
        if (this.observedReading || this.value.busy || state?.status !== 'ready' || !state.value || !captured || captured.baseRevision === null || profileEditorDirty(captured)) return;
        const version = state.value.versions[captured.document.id];
        if (version === undefined) return;
        const key = this.observationKey(captured.document.id,state);
        if (this.observedRequest === key) return;
        this.observedRequest = key; this.observedReading = true;
        const epoch = this.epoch;
        try {
            const saved = await this.api.getAssignments(captured.document.id);
            const latest = this.libraryObservation;
            if (epoch !== this.epoch || this.value.busy || this.value.editor !== captured || profileEditorDirty(captured)
                || latest?.status !== 'ready' || latest.generation !== state.generation || latest.clockId !== state.clockId || latest.session !== state.session || latest.value?.versions[captured.document.id] !== version) return;
            if (!saved.document || saved.document.id !== captured.document.id || !saved.assignments) throw new Error('The saved profile and assignments are unavailable.');
            if (saved.document.revision < captured.baseRevision) return;
            const refreshed = draft(saved.document,saved.assignments,saved.document.revision);
            if (structure(refreshed.document) === structure(captured.document) && structure(refreshed.assignments) === structure(captured.assignments)) return;
            this.epoch++;
            this.set({editor:refreshed,error:''});
        } catch (error) { if (epoch === this.epoch && this.value.editor === captured && this.libraryObservation === state) this.set({error:error instanceof Error?error.message:String(error)}); }
        finally { this.observedReading = false; void this.refreshObserved(); }
    }
    constructor(private api: ProfileEditorApi, private inventory: Pick<ProfileInventoryClient, 'listAll'>, private newId: () => string = () => globalThis.crypto.randomUUID()) { }
    get state(): DeepReadonly<ProfileWorkspaceState> { return freeze(this.value); }
    get editorEpoch(): number { return this.epoch; }
    get editorMount(): number { return this.mount; }
    get inventoryRevision(): number { return this.inventoryVersion; }
    subscribe(listener: (state: DeepReadonly<ProfileWorkspaceState>) => void): () => void { this.listeners.add(listener); listener(this.state); return () => { this.listeners.delete(listener); }; }
    /** Save completions are events: inventory polling and remounting must never replay one. */
    subscribeSaveNotifications(listener: (notification: ProfileSaveNotification) => void): () => void { this.saveListeners.add(listener); return () => { this.saveListeners.delete(listener); }; }
    private set(patch: Partial<ProfileWorkspaceState>) { if (patch.view === 'editor' && patch.editor && patch.editor !== this.value.editor) this.mount++; this.value = { ...this.value, ...patch }; for (const listener of this.listeners)
        listener(this.state); if (!this.value.busy) void this.refreshObserved(); }
    private session(result: ProfileResult) { return result.session ? captureProfileSession(result.session) : this.value.session; }
    async refresh(): Promise<void> { const epoch = ++this.epoch; this.set({ busy: true, error: '' }); try {
        const result = await this.api.list();
        if (epoch !== this.epoch)
            return;
        if (!result.profiles)
            throw new Error('The profile list response is missing its profiles.');
        this.set({ profiles: clone(result.profiles), session: this.session(result), diagnostics: clone(result.diagnostics ?? []), readOnly: result.readOnly === true });
    }
    catch (error) {
        if (epoch === this.epoch)
            this.set({ error: String(error instanceof Error ? error.message : error) });
    }
    finally {
        if (epoch === this.epoch)
            this.set({ busy: false });
    } }
    private olderInventory(page: DeepReadonly<ResourcePage>): boolean {
        const cursor = this.inventoryCursor;
        return !!cursor?.session && page.session === cursor.session && BigInt(page.revision) < BigInt(cursor.revision);
    }

    private acceptInventory(result: DeepReadonly<ResourcePage>): void {
        this.inventoryCursor = { session: result.session, revision: result.revision };
        if (result.readOnly) {
            this.rejectInventory(result.inventoryDiagnostics?.join(' ') || 'Resource inventory could not be verified. Resolve its diagnostics before saving assigned components.');
            return;
        }
        const signature = JSON.stringify([result.session, result.revision, result.resources, result.inventoryDiagnostics ?? []]);
        if (!this.value.inventoryLoaded || signature !== this.inventorySignature) this.inventoryVersion++;
        this.inventorySignature = signature;
        this.set({ inventory: clone(result.resources) as ResourceSummary[], inventoryLoaded: true, inventoryError: result.inventoryDiagnostics?.join(' ') ?? '' });
    }

    private rejectInventory(message: string): void {
        if (this.value.inventoryLoaded || this.value.inventoryError !== message) this.inventoryVersion++;
        this.set({ inventoryLoaded: false, inventoryError: message });
    }

    observeInventory(page: DeepReadonly<ResourcePage> | null, error?: string): void {
        if (page && this.olderInventory(page)) return;
        this.inventoryEpoch++;
        if (page) this.acceptInventory(page);
        else this.rejectInventory(error || 'Waiting for current resource inventory.');
        if (this.value.inventoryBusy) this.set({ inventoryBusy: false });
    }

    async refreshInventory(): Promise<void> {
        const epoch = ++this.inventoryEpoch;
        this.set({ inventoryBusy: true });
        try {
            const result = await this.inventory.listAll();
            if (epoch === this.inventoryEpoch && !this.olderInventory(result)) this.acceptInventory(result);
        } catch (error) {
            if (epoch === this.inventoryEpoch) this.rejectInventory(error instanceof Error ? error.message : String(error));
        } finally {
            if (epoch === this.inventoryEpoch) this.set({ inventoryBusy: false });
        }
    }
    /** Panel saves can refresh a clean profile externally. Never replace local
     * edits or replay a Save completion while observing those saved changes. */
    async refreshSaved(): Promise<void> {
        if(this.savedRefreshing||this.value.busy)return;
        this.savedRefreshing=true;const epoch=this.epoch,captured=this.value.editor;
        try{
            const result=await this.api.list();
            if(epoch!==this.epoch||this.value.busy)return;
            if(!result.profiles)throw new Error('The profile list response is missing its profiles.');
            this.set({profiles:clone(result.profiles),session:this.session(result),diagnostics:clone(result.diagnostics??[]),readOnly:result.readOnly===true});
            const latest=captured&&result.profiles.find(profile=>profile.id===captured.document.id);
            if(!captured||captured.baseRevision===null||!latest||latest.revision===captured.baseRevision
                ||this.value.editor!==captured||profileEditorDirty(captured))return;
            const saved=await this.api.getAssignments(captured.document.id);
            if(epoch!==this.epoch||this.value.busy||this.value.editor!==captured||profileEditorDirty(this.value.editor))return;
            if(!saved.document||!saved.assignments)throw new Error('The saved profile and assignments are unavailable.');
            const refreshed=draft(saved.document,saved.assignments,saved.document.revision);
            this.epoch++;
            this.set({editor:refreshed,session:this.session(saved),error:''});
        }catch(error){if(epoch===this.epoch&&!this.value.busy)this.set({error:error instanceof Error?error.message:String(error)});}
        finally{this.savedRefreshing=false;}
    }
    async open(id: string): Promise<void> { const observationKey = this.observationKey(id); const epoch = ++this.epoch; this.set({ busy: true, error: '' }); try {
        const result = await this.api.getAssignments(id);
        if (epoch !== this.epoch)
            return;
        if (!result.document || result.document.id !== id || !result.assignments)
            throw new Error('The requested profile and its local assignments were not returned together.');
        if (observationKey && observationKey === this.observationKey(id)) this.observedRequest = observationKey;
        this.set({ view: 'editor', editor: draft(result.document, result.assignments, result.document.revision), session: this.session(result) });
    }
    catch (error) {
        if (epoch === this.epoch)
            this.set({ error: error instanceof Error ? error.message : String(error) });
    }
    finally {
        if (epoch === this.epoch)
            this.set({ busy: false });
    } }
    /** Commits a native-confirmed open in one synchronous store transition. */
    openConfirmed(source: ProfileEditorOpenSource, confirmation: ProfileEditorOpenConfirmation): void {
        const current = this.value.editor;
        if (this.value.busy || current && profileEditorDirty(current)) throw new Error('The mounted profile editor has unsaved changes or is busy. Save or close it first.');
        if (!Array.isArray(confirmation.profiles)) throw new Error('The native profile list response is missing its profiles.');
        if (source.kind !== 'saved' && confirmation.readOnly) throw new Error('The profile library is read-only. Resolve its diagnostics before creating a profile.');
        if (confirmation.profiles.length >= MAX_PROFILES && source.kind !== 'saved') throw new Error('The profile library is full (32 including Default). Remove an unused named profile first.');
        let document: ProfileDocument, assignments: ProfileLocalAssignment[], baseRevision: number | null;
        if (source.kind === 'blank') {
            document = blankProfile(this.newId(), source.name);
            assignments = [];
            baseRevision = null;
        } else {
            const saved = confirmation.document as ProfileDocument | undefined;
            if (!saved || saved.id !== source.profileId || saved.revision !== source.expectedRevision) throw new Error('The requested saved profile revision changed. Inspect the profile again.');
            if (source.kind === 'copy') {
                document = copyProfile(saved, this.newId(), confirmation.profiles.map(profile => (profile as ProfileSummary).name));
                assignments = [];
                baseRevision = null;
            } else {
                if (!Array.isArray(confirmation.assignments)) throw new Error('The saved profile and its local assignments were not returned together.');
                document = saved;
                assignments = confirmation.assignments as ProfileLocalAssignment[];
                baseRevision = saved.revision;
            }
        }
        const next = draft(document, assignments, baseRevision);
        this.epoch++;
        this.set({ view: 'editor', editor: next, profiles: clone(confirmation.profiles) as ProfileSummary[], readOnly: confirmation.readOnly === true, busy: false, error: '' });
    }
    beginBlank(resources: readonly DeepReadonly<ResourceSummary>[] = this.value.inventory): void { this.authoringAllowed(); if (resources.length && !this.value.inventoryLoaded)
        throw new Error('Refresh resource inventory before creating a seeded profile.'); if (this.value.profiles.length >= MAX_PROFILES)
        throw new Error('The profile library is full (32 including Default). Remove an unused named profile first.'); const seeded = seedProfile(this.newId(), resources); this.epoch++; this.set({ view: 'editor', editor: draft(seeded.document, seeded.assignments, null), busy: false, error: '' }); }
    async beginCopy(id: string): Promise<void> { this.authoringAllowed(); if (this.value.profiles.length >= MAX_PROFILES)
        throw new Error('The profile library is full (32 including Default). Remove an unused named profile first.'); const epoch = ++this.epoch; this.set({ busy: true, error: '' }); try {
        const result = await this.api.getAssignments(id);
        if (epoch !== this.epoch)
            return;
        if (!result.document || result.document.id !== id)
            throw new Error('The requested copy source was not returned.');
        const document = copyProfile(result.document, this.newId(), this.value.profiles.map(profile => profile.name));
        this.set({ view: 'editor', editor: draft(document, [], null), session: this.session(result) });
    }
    catch (error) {
        if (epoch === this.epoch)
            this.set({ error: error instanceof Error ? error.message : String(error) });
    }
    finally {
        if (epoch === this.epoch)
            this.set({ busy: false });
    } }
    private authoringAllowed() { if (this.value.readOnly)
        throw new Error('The profile library is read-only. Resolve its diagnostics before saving changes.'); }
    update(document: ProfileDocument, assignments?: ProfileLocalAssignment[]): void { this.authoringAllowed(); const editor = this.value.editor; if (!editor || document.id !== editor.document.id || document.revision !== editor.document.revision)
        throw new Error('Keep the current editor identity and revision.'); const error = profileDocumentError({ ...document, name: 'Profile draft' }) || profileAssignmentsError(assignments ?? editor.assignments); if (error)
        throw new Error(error); this.set({ editor: { ...editor, document: clone(document), assignments: clone(assignments ?? editor.assignments) }, error: '' }); }
    addResources(resources: readonly DeepReadonly<ResourceSummary>[]): void { const editor = this.value.editor; if (!editor)
        throw new Error('Open a profile first.'); const next = addProfileResources(editor.document, editor.assignments, resources); this.update(next.document, next.assignments); }
    back(discard = false): boolean { if (this.value.editor && profileEditorDirty(this.value.editor) && !discard)
        return false; this.epoch++; this.set({ view: 'list', editor: null, busy: false, error: '' }); return true; }
    async save(persist: ProfileEditorApi['editorSave'] = this.api.editorSave.bind(this.api)): Promise<void> { this.authoringAllowed(); const editor = this.value.editor; if (!editor || this.value.busy)
        return; const epoch = this.epoch; const submitted = clone(editor); this.set({ busy: true, error: '' }); try {
        const error = profileDocumentError(submitted.document) || profileAssignmentsError(submitted.assignments) || profileBrokenResourceError(submitted.document,submitted.assignments,this.value.inventory,this.value.inventoryLoaded);
        if (error)
            throw new Error(error);
        const result = await persist(submitted.document, submitted.baseRevision, submitted.assignments);
        if (!result.document || !result.assignments || result.document.id !== submitted.document.id)
            throw new Error('Save did not return this profile and its local assignments.');
        const summaries = result.profiles?.filter(row => row.id === result.document.id) ?? [];
        const summary = summaries[0];
        if (summaries.length !== 1 || summary.name !== result.document.name || summary.revision !== result.document.revision || summary.isDefault !== (result.document.id === DEFAULT_PROFILE_ID) || !/^sha256:[0-9a-f]{64}$/.test(summary.semanticHash))
            throw new Error('Save did not return the exact committed profile summary. Refresh the saved profile before saving again.');
        const committed = draft(result.document, result.assignments, result.document.revision);
        if (epoch !== this.epoch)
            return;
        const current = this.value.editor;
        if (!current || current.document.id !== submitted.document.id || current.baseRevision !== submitted.baseRevision)
            return;
        const unchanged = JSON.stringify(current.document) === JSON.stringify(submitted.document) && JSON.stringify(current.assignments) === JSON.stringify(submitted.assignments);
        const next = unchanged ? committed : { ...current, document: { ...clone(current.document), revision: result.document.revision }, baseRevision: result.document.revision, baseDocument: clone(result.document), baseAssignments: clone(result.assignments) };
        const rows = this.value.profiles.filter(row => row.id !== result.document.id);
        rows.push(clone(summary));
        this.set({ editor: next, profiles: rows, session: this.session(result) });
        const warnings = saveWarnings(committed.document, committed.assignments, this.value.inventory, this.value.inventoryLoaded);
        const success = result.saveApplication?.state === 'applied' ? 'Profile saved and active changes applied.' : 'Profile saved.';
        const notification: ProfileSaveNotification = Object.freeze({ kind: result.saveApplication?.state === 'failed' || warnings ? 'warning' : 'info', message: result.saveApplication?.state === 'failed' ? result.saveApplication.error?.replace('its running changes', 'its active changes') || 'Profile saved, but its active changes could not be applied.' : success + (warnings ? ` ${warnings}.` : '') });
        for (const listener of this.saveListeners) listener(notification);
    }
    catch (error) {
        if (epoch === this.epoch)
            this.set({ error: error instanceof Error ? error.message : String(error) });
    }
    finally {
        if (epoch === this.epoch)
            this.set({ busy: false });
    } }
    dispose(): void { this.libraryObservation = null; this.epoch++; this.inventoryEpoch++; this.listeners.clear(); this.saveListeners.clear(); }
}

/** Routes are UI continuations, never runtime selection or activation requests. */
export class ProfileNavigationGuard {
    private pending: { continueNavigation: () => void; editorEpoch: number } | null = null;
    constructor(private store: ProfileEditorStore) {}
    get awaitingChoice(): boolean { return this.pending !== null; }
    request(continueNavigation: () => void = () => {}): 'left' | 'confirm' | 'busy' {
        if (this.store.state.busy) return 'busy';
        this.pending = { continueNavigation, editorEpoch: this.store.editorEpoch };
        if (!this.store.back()) return 'confirm';
        this.complete();
        return 'left';
    }
    keepEditing(): void { this.pending = null; }
    discard(): boolean {
        if (this.store.state.busy) return false;
        this.store.back(true);
        this.complete();
        return true;
    }
    async save(): Promise<boolean> {
        const pending = this.pending;
        if (!pending || this.store.state.busy || this.store.state.readOnly) return false;
        await this.store.save();
        if (this.pending !== pending) return false;
        if (this.store.editorEpoch !== pending.editorEpoch) { this.pending = null; return false; }
        const current = this.store.state;
        if (current.error || current.editor && profileEditorDirty(current.editor)) return false;
        if (!this.store.back()) return false;
        this.complete();
        return true;
    }
    private complete(): void {
        const next = this.pending;
        this.pending = null;
        next?.continueNavigation();
    }
}
