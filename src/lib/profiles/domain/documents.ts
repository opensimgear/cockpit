import {
  MAX_PROFILE_BYTES,
  type ProfileDocument,
  type ProfileEditorState,
} from './model.ts';
import { clone, profileDocumentError } from './validation.ts';

export function parseProfileDocument(source: string): ProfileDocument {
  if (new TextEncoder().encode(source).length > MAX_PROFILE_BYTES) throw new Error('Use a profile no larger than 512 KiB.');
  const value: unknown = JSON.parse(source);
  const error = profileDocumentError(value);
  if (error) throw new Error(error);
  return value as ProfileDocument;
}
export function exportProfileDocument(document: ProfileDocument): string {
  const error = profileDocumentError(document);
  if (error) throw new Error(error);
  return JSON.stringify(document);
}
export function profileDraft(document: ProfileDocument): ProfileEditorState {
  const error = profileDocumentError(document);
  if (error) throw new Error(error);
  const checked = parseProfileDocument(JSON.stringify(document));
  return { document: clone(checked), baseDocument: checked, baseRevision: checked.revision };
}
export function profileDraftDirty(editor: ProfileEditorState): boolean {
  return JSON.stringify(editor.document) !== JSON.stringify(editor.baseDocument);
}
