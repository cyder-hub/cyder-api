import type {
  CreatePromotionPayload,
  PromotionDetail,
  PromotionScope,
  UpdatePromotionPayload,
} from "@/services/types";
import {
  discountPercentToMultiplier,
  multiplierToDiscountPercent,
  PromotionPercentError,
} from "../../../utils/promotion.ts";

export type PromotionFormMode = "create" | "edit";
export type PromotionFormField =
  | "name"
  | "description"
  | "target_id"
  | "discount_percent"
  | "starts_at"
  | "ends_at";
export type PromotionFormErrorCode =
  | "REQUIRED"
  | "TOO_LONG"
  | "CONTROL_CHARACTER"
  | "INVALID_INTEGER"
  | "INVALID_PERCENT"
  | "INVALID_UTC"
  | "BACKDATED_START"
  | "END_NOT_AFTER_START";

export interface PromotionFormDraft {
  name: string;
  description: string;
  scope: PromotionScope;
  target_id: string;
  discount_percent: string;
  starts_at_utc: string;
  ends_at_utc: string;
  expected_revision: number | null;
}

export type PromotionFormErrors = Partial<
  Record<PromotionFormField, PromotionFormErrorCode>
>;

const CONTROL_CHARACTER = /[\u0000-\u001f\u007f-\u009f]/u;
const UTC_INPUT =
  /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2})(?::(\d{2}))?$/;

const codePointLength = (value: string) => Array.from(value).length;

function parsePositiveId(raw: string): number | null {
  const value = raw.trim();
  if (!/^\d+$/.test(value)) return null;
  const parsed = Number(value);
  return Number.isSafeInteger(parsed) && parsed > 0 ? parsed : null;
}

export function parseUtcInput(raw: string): number | null {
  const match = UTC_INPUT.exec(raw.trim());
  if (!match) return null;
  const parts = match.slice(1).map(Number);
  const [year, month, day, hour, minute, second = 0] = parts;
  const timestamp = Date.UTC(year, month - 1, day, hour, minute, second);
  const date = new Date(timestamp);
  if (
    date.getUTCFullYear() !== year ||
    date.getUTCMonth() !== month - 1 ||
    date.getUTCDate() !== day ||
    date.getUTCHours() !== hour ||
    date.getUTCMinutes() !== minute ||
    date.getUTCSeconds() !== second
  ) {
    return null;
  }
  return Number.isSafeInteger(timestamp) && timestamp >= 0 ? timestamp : null;
}

export function formatUtcInput(timestamp: number | null): string {
  if (timestamp === null || !Number.isSafeInteger(timestamp) || timestamp < 0) {
    return "";
  }
  return new Date(timestamp).toISOString().slice(0, 19);
}

export function formatUtcTimestamp(timestamp: number | null): string {
  if (timestamp === null || !Number.isSafeInteger(timestamp) || timestamp < 0) {
    return "";
  }
  return new Date(timestamp)
    .toISOString()
    .replace("T", " ")
    .replace(/(?:\.000)?Z$/, " UTC");
}

export function createPromotionFormDraft(
  promotion?: PromotionDetail | null,
): PromotionFormDraft {
  return {
    name: promotion?.name ?? "",
    description: promotion?.description ?? "",
    scope: promotion?.target.scope ?? "PROVIDER",
    target_id: promotion
      ? String(
          promotion.target.scope === "PROVIDER"
            ? promotion.target.provider_id
            : promotion.target.model_id,
        )
      : "",
    discount_percent: promotion
      ? multiplierToDiscountPercent(promotion.multiplier)
      : "",
    starts_at_utc: formatUtcInput(promotion?.starts_at ?? null),
    ends_at_utc: formatUtcInput(promotion?.ends_at ?? null),
    expected_revision: promotion?.revision ?? null,
  };
}

export function validatePromotionForm(
  draft: PromotionFormDraft,
  mode: PromotionFormMode,
  now: number,
): PromotionFormErrors {
  const errors: PromotionFormErrors = {};
  const name = draft.name.trim();
  const description = draft.description;

  if (!name) errors.name = "REQUIRED";
  else if (codePointLength(name) > 120) errors.name = "TOO_LONG";
  else if (CONTROL_CHARACTER.test(name)) errors.name = "CONTROL_CHARACTER";

  if (codePointLength(description) > 1_000) errors.description = "TOO_LONG";
  else if (CONTROL_CHARACTER.test(description)) {
    errors.description = "CONTROL_CHARACTER";
  }

  if (parsePositiveId(draft.target_id) === null) {
    errors.target_id = "INVALID_INTEGER";
  }

  try {
    discountPercentToMultiplier(draft.discount_percent);
  } catch (error) {
    if (error instanceof PromotionPercentError) {
      errors.discount_percent = "INVALID_PERCENT";
    } else {
      throw error;
    }
  }

  const startsAt = draft.starts_at_utc
    ? parseUtcInput(draft.starts_at_utc)
    : null;
  const endsAt = draft.ends_at_utc ? parseUtcInput(draft.ends_at_utc) : null;
  if (mode === "edit" && startsAt === null) errors.starts_at = "REQUIRED";
  else if (draft.starts_at_utc && startsAt === null) errors.starts_at = "INVALID_UTC";
  else if (startsAt !== null && startsAt < now) {
    errors.starts_at = "BACKDATED_START";
  }
  if (draft.ends_at_utc && endsAt === null) errors.ends_at = "INVALID_UTC";

  const intervalStart = startsAt ?? (mode === "create" ? now : null);
  if (endsAt !== null && intervalStart !== null && endsAt <= intervalStart) {
    errors.ends_at = "END_NOT_AFTER_START";
  }
  return errors;
}

export function buildPromotionPayload(
  draft: PromotionFormDraft,
  mode: "create",
  now: number,
): CreatePromotionPayload;
export function buildPromotionPayload(
  draft: PromotionFormDraft,
  mode: "edit",
  now: number,
): UpdatePromotionPayload;
export function buildPromotionPayload(
  draft: PromotionFormDraft,
  mode: PromotionFormMode,
  now: number,
): CreatePromotionPayload | UpdatePromotionPayload {
  const errors = validatePromotionForm(draft, mode, now);
  if (Object.keys(errors).length > 0) {
    throw new Error("Promotion form is invalid");
  }
  const targetId = parsePositiveId(draft.target_id) as number;
  const target =
    draft.scope === "PROVIDER"
      ? ({ scope: "PROVIDER", provider_id: targetId } as const)
      : ({ scope: "MODEL", model_id: targetId } as const);
  const common = {
    name: draft.name.trim(),
    description: draft.description || null,
    multiplier: discountPercentToMultiplier(draft.discount_percent),
  };
  const startsAt = draft.starts_at_utc
    ? (parseUtcInput(draft.starts_at_utc) as number)
    : null;
  const endsAt = draft.ends_at_utc
    ? (parseUtcInput(draft.ends_at_utc) as number)
    : null;

  if (mode === "create") {
    return {
      ...common,
      target,
      ...(startsAt === null ? {} : { starts_at: startsAt }),
      ends_at: endsAt,
    };
  }
  return {
    ...common,
    expected_revision: draft.expected_revision as number,
    starts_at: startsAt as number,
    ends_at: endsAt,
  };
}
