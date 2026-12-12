import {
  DEFAULT_PROFILE_ID,
  type ProfileDocument,
  type ProfileLocalAssignment,
  type ProfileSelectionMode,
  type ProfileSession,
  type ProfilePublicationReferences,
  type ProfileRequest,
  type ProfileResult,
  type ProfileEditorSaveResult,
  type ProfileSend,
  type DeepReadonly,
  type ProfileEditorState,
} from './domain/model.ts';
import { exportProfileDocument, parseProfileDocument, profileDraft } from './domain/documents.ts';
import {
  captureProfilePublicationReferences,
  captureProfileSession,
  clone,
  profileAssignmentsError,
  profileDocumentAssignmentsError,
  profileDocumentError,
  validProfileSummaries,
  whole,
} from './domain/validation.ts';

function documentResult(result: ProfileResult): ProfileDocument {
  if (!result.document) throw new Error('Profile response is missing its document.');
  return parseProfileDocument(JSON.stringify(result.document));
}

/** Storage and selection helpers only. No method applies a profile or activates hardware. */
export class ProfilesClient {
  private readonly send: ProfileSend;
  private currentEditor: ProfileEditorState | null = null;
  private currentSession: DeepReadonly<ProfileSession> | null = null;
  private editorEpoch = 0;
  constructor(send: ProfileSend) { this.send = send; }
  get editor(): ProfileEditorState | null { return this.currentEditor ? clone(this.currentEditor) : null; }
  get session(): DeepReadonly<ProfileSession> | null { return this.currentSession; }
  private async request(request: ProfileRequest): Promise<ProfileResult> {
    const result = clone(await this.send(clone(request)));
    if (result.session) this.currentSession = captureProfileSession(result.session);
    return result;
  }
  async list(): Promise<ProfileResult> { return this.request({ command: 'profile_list' }); }
  async status(): Promise<ProfileResult> { return this.request({ command: 'profile_status' }); }
  async companionReferences(): Promise<DeepReadonly<ProfilePublicationReferences>> { return captureProfilePublicationReferences((await this.request({ command: 'profile_companion_references' })).publicationReferences); }
  async get(id: string): Promise<ProfileDocument> { return documentResult(await this.request({ command: 'profile_get', id })); }
  async open(id: string): Promise<ProfileEditorState> {
    const epoch = ++this.editorEpoch;
    const editor = profileDraft(await this.get(id));
    if (epoch === this.editorEpoch) this.currentEditor = editor;
    return clone(editor);
  }
  close(): void { this.editorEpoch++; this.currentEditor = null; }
  updateDraft(document: ProfileDocument): void {
    if (!this.currentEditor || document.id !== this.currentEditor.document.id || document.revision !== this.currentEditor.baseRevision) throw new Error('Open this profile before changing its draft; keep its saved identity and revision.');
    const error = profileDocumentError(document);
    if (error) throw new Error(error);
    this.currentEditor = { ...this.currentEditor, document: clone(document) };
  }
  async create(name: string): Promise<ProfileDocument> { return documentResult(await this.request({ command: 'profile_create', name })); }
  async rename(id: string, name: string, expectedRevision: number): Promise<ProfileDocument> { return documentResult(await this.request({ command: 'profile_rename', id, name, expectedRevision })); }
  async duplicate(id: string, name?: string): Promise<ProfileDocument> { return documentResult(await this.request({ command: 'profile_duplicate', id, ...(name === undefined ? {} : { name }) })); }
  async delete(id: string, expectedRevision: number): Promise<ProfileResult> {
    const result = await this.request({ command: 'profile_delete', id, expectedRevision });
    if (this.currentEditor?.document.id === id) this.close();
    return result;
  }
  async save(document: ProfileDocument, expectedRevision = document.revision): Promise<ProfileDocument> {
    const error = profileDocumentError(document);
    if (error) throw new Error(error);
    const checked = parseProfileDocument(JSON.stringify(document));
    return documentResult(await this.request({ command: 'profile_save', document: checked, expectedRevision }));
  }
  /** Save the graph and local assignments; native also updates this profile if it is running. */
  async editorSave(document: ProfileDocument, expectedRevision: number | null, assignments: ProfileLocalAssignment[], send: ProfileSend = this.send): Promise<ProfileEditorSaveResult> {
    const error = profileDocumentError(document) || profileDocumentAssignmentsError(document, assignments);
    if (error) throw new Error(error);
    if (expectedRevision === null ? document.revision !== 1 || document.id === DEFAULT_PROFILE_ID : !whole(expectedRevision, 1, Number.MAX_SAFE_INTEGER) || document.revision !== expectedRevision) throw new Error('Keep the saved revision, or use a fresh profile identity at revision 1.');
    if (document.id === DEFAULT_PROFILE_ID && document.name !== 'Default') throw new Error('The built-in Default profile keeps its protected name.');
    const checked = parseProfileDocument(JSON.stringify(document));
    const result = clone(await send({ command: 'profile_editor_save', document: checked, expectedRevision, assignments: clone(assignments) }));
    const saved = documentResult(result);
    if (saved.id !== document.id || saved.revision !== (expectedRevision === null ? 1 : expectedRevision + 1) || profileDocumentAssignmentsError(saved, result.assignments) || !result.session || !validProfileSummaries(result.profiles)) throw new Error('Malformed atomic editor save response.');
    const summary = result.profiles.find(summary => summary.id === saved.id);
    if (!summary || summary.name !== saved.name || summary.revision !== saved.revision || summary.isDefault !== (saved.id === DEFAULT_PROFILE_ID)) throw new Error('Atomic editor save summary does not match its saved document.');
    this.currentSession = captureProfileSession(result.session);
    return { document: saved, assignments: clone(result.assignments!), profiles: clone(result.profiles), session: clone(result.session), ...(result.saveApplication ? {saveApplication: clone(result.saveApplication)} : {}) };
  }
  async saveDraft(): Promise<ProfileDocument> {
    const editor = this.currentEditor;
    if (!editor) throw new Error('Open a profile before saving its draft.');
    const epoch = this.editorEpoch;
    const saved = await this.save(editor.document, editor.baseRevision);
    const current = this.currentEditor;
    if (epoch === this.editorEpoch && current?.document.id === editor.document.id && current.baseRevision === editor.baseRevision) {
      // Edits made while this save was pending remain dirty against the newly
      // committed baseline and can be saved with its optimistic revision.
      this.currentEditor = current === editor ? profileDraft(saved) : {
        document: { ...current.document, revision: saved.revision },
        baseDocument: clone(saved), baseRevision: saved.revision,
      };
    }
    return saved;
  }
  async import(source: string, name?: string): Promise<ProfileDocument> {
    return documentResult(await this.request({ command: 'profile_import', document: parseProfileDocument(source), ...(name === undefined ? {} : { name }) }));
  }
  async export(id: string): Promise<string> { return exportProfileDocument(documentResult(await this.request({ command: 'profile_export', id }))); }
  async getAssignments(id: string): Promise<ProfileResult> {
    const result = await this.request({ command: 'profile_assignments_get', id });
    if (profileAssignmentsError(result.assignments)) throw new Error('Malformed local assignment response.');
    documentResult(result);
    return result;
  }
  async saveAssignments(id: string, expectedRevision: number, assignments: ProfileLocalAssignment[]): Promise<ProfileResult> {
    const error = profileAssignmentsError(assignments);
    if (error || !whole(expectedRevision, 1, Number.MAX_SAFE_INTEGER)) throw new Error(error || 'Choose a safe expected revision.');
    const result = await this.request({ command: 'profile_assignments_save', id, expectedRevision, assignments });
    if (profileAssignmentsError(result.assignments)) throw new Error('Malformed local assignment response.');
    documentResult(result);
    return result;
  }
  async select(id: string, selectionSource: ProfileSelectionMode = 'manual'): Promise<ProfileResult> { return this.request({ command: 'profile_select', id, selectionSource }); }
  async selectionMode(mode: ProfileSelectionMode): Promise<ProfileResult> { return this.request({ command: 'profile_selection_mode', mode }); }
  async reset(): Promise<ProfileResult> {
    const result = await this.request({ command: 'profile_reset', confirm: true });
    this.close();
    return result;
  }
}
