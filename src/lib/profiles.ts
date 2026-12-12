/** Public portable profile contracts. Native validation remains authoritative. */
export * from './profiles/domain/model.ts';
export * from './profiles/domain/documents.ts';
export {
  profilePortIdValid,
  profileScalarValid,
  profileScalarAccepts,
  profileContractError,
  profileAssignmentsError,
  profileDocumentError,
  captureProfileSummaries,
  captureProfilePublicationReferences,
  profileDocumentAssignmentsError,
  captureProfileSession,
} from './profiles/domain/validation.ts';
export { ProfilesClient } from './profiles/client.ts';
