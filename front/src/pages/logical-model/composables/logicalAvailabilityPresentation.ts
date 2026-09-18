import type { AppI18nKey } from "@/i18n/typed";
import type {
  AvailabilityReasonCode,
  AvailabilityStage,
} from "@/services/types";

export type AvailabilityTone = "positive" | "negative" | "warning" | "neutral";

export interface AvailabilityReasonPresentation {
  labelKey: AppI18nKey;
  tone: AvailabilityTone;
  known: boolean;
}

const positive = (labelKey: AppI18nKey): AvailabilityReasonPresentation => ({
  labelKey,
  tone: "positive",
  known: true,
});
const negative = (labelKey: AppI18nKey): AvailabilityReasonPresentation => ({
  labelKey,
  tone: "negative",
  known: true,
});
const warning = (labelKey: AppI18nKey): AvailabilityReasonPresentation => ({
  labelKey,
  tone: "warning",
  known: true,
});
const neutral = (labelKey: AppI18nKey): AvailabilityReasonPresentation => ({
  labelKey,
  tone: "neutral",
  known: true,
});

export const AVAILABILITY_REASON_PRESENTATION: Record<
  AvailabilityReasonCode,
  AvailabilityReasonPresentation
> = {
  LOGICAL_MODEL_ENABLED: positive("logicalModelPage.availability.reasons.LOGICAL_MODEL_ENABLED"),
  LOGICAL_MODEL_DISABLED: negative("logicalModelPage.availability.reasons.LOGICAL_MODEL_DISABLED"),
  API_KEY_NOT_SELECTED: neutral("logicalModelPage.availability.reasons.API_KEY_NOT_SELECTED"),
  API_KEY_ACTIVE: positive("logicalModelPage.availability.reasons.API_KEY_ACTIVE"),
  API_KEY_DISABLED: negative("logicalModelPage.availability.reasons.API_KEY_DISABLED"),
  API_KEY_EXPIRED: negative("logicalModelPage.availability.reasons.API_KEY_EXPIRED"),
  LOGICAL_ACL_NOT_EVALUATED: neutral("logicalModelPage.availability.reasons.LOGICAL_ACL_NOT_EVALUATED"),
  LOGICAL_ACL_ALLOWED_BY_RULE: positive("logicalModelPage.availability.reasons.LOGICAL_ACL_ALLOWED_BY_RULE"),
  LOGICAL_ACL_DENIED_BY_RULE: negative("logicalModelPage.availability.reasons.LOGICAL_ACL_DENIED_BY_RULE"),
  LOGICAL_ACL_ALLOWED_BY_DEFAULT: positive("logicalModelPage.availability.reasons.LOGICAL_ACL_ALLOWED_BY_DEFAULT"),
  LOGICAL_ACL_DENIED_BY_DEFAULT: negative("logicalModelPage.availability.reasons.LOGICAL_ACL_DENIED_BY_DEFAULT"),
  TARGET_RESOLVED: positive("logicalModelPage.availability.reasons.TARGET_RESOLVED"),
  TARGET_PROVIDER_MISSING: negative("logicalModelPage.availability.reasons.TARGET_PROVIDER_MISSING"),
  TARGET_PROVIDER_DISABLED: negative("logicalModelPage.availability.reasons.TARGET_PROVIDER_DISABLED"),
  TARGET_MODEL_MISSING: negative("logicalModelPage.availability.reasons.TARGET_MODEL_MISSING"),
  TARGET_MODEL_DISABLED: negative("logicalModelPage.availability.reasons.TARGET_MODEL_DISABLED"),
  TARGET_KIND_INVARIANT: negative("logicalModelPage.availability.reasons.TARGET_KIND_INVARIANT"),
  OPERATION_SUPPORTED: positive("logicalModelPage.availability.reasons.OPERATION_SUPPORTED"),
  OPERATION_MODEL_KIND_MISMATCH: neutral("logicalModelPage.availability.reasons.OPERATION_MODEL_KIND_MISMATCH"),
  SUFFIX_OPERATION_NOT_APPLICABLE: neutral("logicalModelPage.availability.reasons.SUFFIX_OPERATION_NOT_APPLICABLE"),
  CHANNEL_CONFIG_INVALID: negative("logicalModelPage.availability.reasons.CHANNEL_CONFIG_INVALID"),
  CHANNEL_API_AVAILABLE: positive("logicalModelPage.availability.reasons.CHANNEL_API_AVAILABLE"),
  CHANNEL_API_UNAVAILABLE: negative("logicalModelPage.availability.reasons.CHANNEL_API_UNAVAILABLE"),
  PATCH_PLAN_EXECUTABLE: positive("logicalModelPage.availability.reasons.PATCH_PLAN_EXECUTABLE"),
  PATCH_SUFFIX_UNAVAILABLE: negative("logicalModelPage.availability.reasons.PATCH_SUFFIX_UNAVAILABLE"),
  PATCH_CONFIGURATION_CONFLICT: negative("logicalModelPage.availability.reasons.PATCH_CONFIGURATION_CONFLICT"),
  PATCH_CONFIGURATION_INVALID: negative("logicalModelPage.availability.reasons.PATCH_CONFIGURATION_INVALID"),
  REQUEST_INPUT_REQUIRED: warning("logicalModelPage.availability.reasons.REQUEST_INPUT_REQUIRED"),
  PREREQUISITE_BLOCKED: neutral("logicalModelPage.availability.reasons.PREREQUISITE_BLOCKED"),
};

const UNKNOWN_REASON: AvailabilityReasonPresentation = {
  labelKey: "logicalModelPage.availability.unknownReason",
  tone: "neutral",
  known: false,
};

export function availabilityReasonPresentation(
  reasonCode: string,
): AvailabilityReasonPresentation {
  return (
    AVAILABILITY_REASON_PRESENTATION[
      reasonCode as AvailabilityReasonCode
    ] ?? UNKNOWN_REASON
  );
}

export const AVAILABILITY_STAGE_LABELS: Record<AvailabilityStage, AppI18nKey> = {
  LOGICAL_MODEL_STATE: "logicalModelPage.availability.stages.LOGICAL_MODEL_STATE",
  API_KEY_STATE: "logicalModelPage.availability.stages.API_KEY_STATE",
  LOGICAL_ACL: "logicalModelPage.availability.stages.LOGICAL_ACL",
  TARGET_RESOLUTION: "logicalModelPage.availability.stages.TARGET_RESOLUTION",
  OPERATION_CAPABILITY: "logicalModelPage.availability.stages.OPERATION_CAPABILITY",
  CHANNEL_API_AVAILABILITY: "logicalModelPage.availability.stages.CHANNEL_API_AVAILABILITY",
  REQUEST_PATCH: "logicalModelPage.availability.stages.REQUEST_PATCH",
};
