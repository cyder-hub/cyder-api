import type {
  CreateLogicalModelPayload,
  LogicalModelDetail,
  ModelCapability,
  UpdateLogicalModelPayload,
} from "@/services/types";
import { normalizeModelCapabilities } from "../../model-edit/composables/modelCapabilities.ts";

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
  policy_mode: "FOLLOW_TARGET" | "ALLOW_ONLY";
  allowed_capabilities: ModelCapability[];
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
    name: detail?.public_name ?? "",
    description: detail?.description ?? "",
    target_model_id: detail ? String(detail.target_model_id) : "",
    is_enabled: detail?.is_enabled ?? true,
    policy_mode: detail?.capability_policy.mode ?? "FOLLOW_TARGET",
    allowed_capabilities:
      detail?.capability_policy.mode === "ALLOW_ONLY"
        ? [...detail.capability_policy.capabilities]
        : [],
    expected_revision: detail?.revision ?? null,
  };
}

export function validateLogicalModelForm(
  draft: LogicalModelFormDraft,
  _mode: LogicalModelFormMode,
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
  if (parseTargetId(draft.target_model_id) === null) {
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
  const common: CreateLogicalModelPayload = {
    public_name: draft.name.trim(),
    description: draft.description.trim() || null,
    target_model_id: parseTargetId(draft.target_model_id) as number,
    is_enabled: draft.is_enabled,
    capability_policy:
      draft.policy_mode === "FOLLOW_TARGET"
        ? { mode: "FOLLOW_TARGET" }
        : {
            mode: "ALLOW_ONLY",
            capabilities: normalizeModelCapabilities(draft.allowed_capabilities),
          },
  };
  if (mode === "create") return common;
  if (draft.expected_revision === null || draft.expected_revision < 0) {
    throw new Error("Logical Model revision is missing");
  }
  return { ...common, expected_revision: draft.expected_revision };
}
