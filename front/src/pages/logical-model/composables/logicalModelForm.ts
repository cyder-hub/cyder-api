import type {
  CreateLogicalModelPayload,
  LogicalModelDetail,
  UpdateLogicalModelPayload,
} from "@/services/types";

export type LogicalModelFormMode = "create" | "edit";
export type LogicalModelFormField = "name" | "description" | "target_model_id";
export type LogicalModelFormErrorCode =
  | "REQUIRED"
  | "INVALID_NAME"
  | "TOO_LONG"
  | "CONTROL_CHARACTER"
  | "INVALID_TARGET";

export interface LogicalModelFormDraft {
  name: string;
  description: string;
  target_model_id: string;
  is_enabled: boolean;
  expected_revision: number | null;
}

export type LogicalModelFormErrors = Partial<
  Record<LogicalModelFormField, LogicalModelFormErrorCode>
>;

const LOGICAL_MODEL_NAME =
  /^[A-Za-z0-9](?:[A-Za-z0-9._-]{0,126}[A-Za-z0-9])?$/;
const CONTROL_CHARACTER = /[\u0000-\u001f\u007f-\u009f]/u;

function codePointLength(value: string): number {
  return Array.from(value).length;
}

function parseTargetId(value: string): number | null {
  if (!/^\d+$/.test(value)) return null;
  const parsed = Number(value);
  return Number.isSafeInteger(parsed) && parsed > 0 ? parsed : null;
}

export function createLogicalModelFormDraft(
  detail?: LogicalModelDetail | null,
): LogicalModelFormDraft {
  return {
    name: detail?.logical_model.public_name ?? "",
    description: detail?.logical_model.description ?? "",
    target_model_id: detail ? String(detail.logical_model.target_model_id) : "",
    is_enabled: detail?.logical_model.is_enabled ?? true,
    expected_revision: detail?.logical_model.revision ?? null,
  };
}

export function validateLogicalModelForm(
  draft: LogicalModelFormDraft,
  mode: LogicalModelFormMode,
): LogicalModelFormErrors {
  const errors: LogicalModelFormErrors = {};
  const name = draft.name.trim();
  if (!name) errors.name = "REQUIRED";
  else if (name.length > 128) errors.name = "TOO_LONG";
  else if (!LOGICAL_MODEL_NAME.test(name)) errors.name = "INVALID_NAME";

  if (codePointLength(draft.description) > 500) {
    errors.description = "TOO_LONG";
  } else if (CONTROL_CHARACTER.test(draft.description)) {
    errors.description = "CONTROL_CHARACTER";
  }

  if (mode === "create" && parseTargetId(draft.target_model_id) === null) {
    errors.target_model_id = "INVALID_TARGET";
  }
  return errors;
}

export function buildLogicalModelPayload(
  draft: LogicalModelFormDraft,
  mode: "create",
): CreateLogicalModelPayload;
export function buildLogicalModelPayload(
  draft: LogicalModelFormDraft,
  mode: "edit",
): UpdateLogicalModelPayload;
export function buildLogicalModelPayload(
  draft: LogicalModelFormDraft,
  mode: LogicalModelFormMode,
): CreateLogicalModelPayload | UpdateLogicalModelPayload {
  if (Object.keys(validateLogicalModelForm(draft, mode)).length > 0) {
    throw new Error("Logical Model form is invalid");
  }
  const common = {
    description: draft.description.trim() || null,
    is_enabled: draft.is_enabled,
  };
  if (mode === "create") {
    return {
      ...common,
      public_name: draft.name.trim(),
      target_model_id: parseTargetId(draft.target_model_id) as number,
    };
  }
  if (draft.expected_revision === null || draft.expected_revision < 0) {
    throw new Error("Logical Model revision is missing");
  }
  return {
    ...common,
    expected_revision: draft.expected_revision,
  };
}
