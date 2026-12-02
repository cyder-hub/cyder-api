export interface MaintenanceDraft { start: string; end: string }
/** A range change must not overwrite a range actively edited by the operator. */
export function synchronizeMaintenanceRange(draft: MaintenanceDraft, previous: MaintenanceDraft, next: MaintenanceDraft): MaintenanceDraft {
  return draft.start === previous.start && draft.end === previous.end ? { ...next } : draft;
}
