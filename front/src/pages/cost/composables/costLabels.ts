import type {
  CostAnalysisGapCode,
  CostAnalysisRatingContextState,
  CostAnalysisRatingStatus,
  CostAnalysisReportedComparisonReason,
  CostAnalysisReportedComparisonState,
  CostAnalysisReportedCostState,
  CostAnalysisUsageDetail,
  ModelKind,
  ReportedCostProfile,
  RequestRecordStatus,
  UsageBillability,
  UsageCompleteness,
  UsageEvidenceSource,
  UsageFinality,
  UsageMeter,
} from "@/services/types";

type Translate = (key: string) => string;

const requestStatusKeys: Record<RequestRecordStatus, string> = {
  SUCCESS: "costPage.requestStatus.success",
  ERROR: "costPage.requestStatus.error",
  CANCELLED: "costPage.requestStatus.cancelled",
};

const ratingStatusKeys: Record<CostAnalysisRatingStatus, string> = {
  RATED: "costPage.ratingStatus.rated",
  PARTIALLY_RATED: "costPage.ratingStatus.partiallyRated",
  UNRATED: "costPage.ratingStatus.unrated",
  RATING_FAILED: "costPage.ratingStatus.ratingFailed",
  NOT_BILLABLE: "costPage.ratingStatus.notBillable",
};

const usageKeys: Record<UsageMeter | CostAnalysisUsageDetail, string> = {
  "token.uncached_input": "costPage.usage.tokenUncachedInput",
  "token.cache_write": "costPage.usage.tokenCacheWrite",
  "token.cache_read": "costPage.usage.tokenCacheRead",
  "token.output": "costPage.usage.tokenOutput",
  "request.count": "costPage.usage.requestCount",
  "image.input_count": "costPage.usage.imageInputCount",
  "image.output_count": "costPage.usage.imageOutputCount",
  reasoning_output_tokens: "costPage.usage.reasoningOutputTokens",
  image_input_tokens: "costPage.usage.imageInputTokens",
  image_output_tokens: "costPage.usage.imageOutputTokens",
};

const gapKeys: Record<CostAnalysisGapCode, string> = {
  RATING_EVIDENCE_MISSING: "costPage.gapCode.RATING_EVIDENCE_MISSING",
  USAGE_EVIDENCE_MISSING: "costPage.gapCode.USAGE_EVIDENCE_MISSING",
  MISSING_BINDING: "costPage.gapCode.MISSING_BINDING",
  MISSING_EFFECTIVE_VERSION: "costPage.gapCode.MISSING_EFFECTIVE_VERSION",
  MISSING_USAGE: "costPage.gapCode.MISSING_USAGE",
  MISSING_PRICE: "costPage.gapCode.MISSING_PRICE",
  TIER_BASIS_UNAVAILABLE: "costPage.gapCode.TIER_BASIS_UNAVAILABLE",
  OVERFLOW: "costPage.gapCode.OVERFLOW",
  CONTEXT_RESOLUTION_FAILED: "costPage.gapCode.CONTEXT_RESOLUTION_FAILED",
  INTERNAL_RATING_FAILURE: "costPage.gapCode.INTERNAL_RATING_FAILURE",
  REPORTED_COST_MISSING: "costPage.gapCode.REPORTED_COST_MISSING",
  REPORTED_COST_INVALID: "costPage.gapCode.REPORTED_COST_INVALID",
  REPORTED_CURRENCY_MISMATCH: "costPage.gapCode.REPORTED_CURRENCY_MISMATCH",
  PROJECTION_INTEGRITY: "costPage.gapCode.PROJECTION_INTEGRITY",
};

export const costRequestStatusLabel = (
  value: RequestRecordStatus,
  t: Translate,
) => t(requestStatusKeys[value]);

export const costRatingStatusLabel = (
  value: CostAnalysisRatingStatus | null,
  t: Translate,
) => (value ? t(ratingStatusKeys[value]) : t("common.notAvailable"));

export const costUsageLabel = (
  value: UsageMeter | CostAnalysisUsageDetail,
  t: Translate,
) => t(usageKeys[value]);

export const costGapLabel = (value: CostAnalysisGapCode, t: Translate) =>
  t(gapKeys[value]);

export function costModelKindLabel(value: ModelKind | null, t: Translate): string {
  if (!value) return t("common.notAvailable");
  const keys: Record<ModelKind, string> = {
    CHAT: "modelKinds.CHAT",
    EMBEDDING: "modelKinds.EMBEDDING",
    RERANK: "modelKinds.RERANK",
  };
  return t(keys[value]);
}

export function costContextStateLabel(
  value: CostAnalysisRatingContextState | null,
  t: Translate,
): string {
  if (!value) return t("common.notAvailable");
  const keys: Record<CostAnalysisRatingContextState, string> = {
    RESOLVED: "costPage.contextState.resolved",
    MISSING_BINDING: "costPage.contextState.missingBinding",
    MISSING_EFFECTIVE_VERSION: "costPage.contextState.missingEffectiveVersion",
    RESOLUTION_FAILED: "costPage.contextState.resolutionFailed",
  };
  return t(keys[value]);
}

export function costUsageEvidenceLabel(
  value: UsageEvidenceSource | null,
  t: Translate,
): string {
  if (!value) return t("common.notAvailable");
  const keys: Record<UsageEvidenceSource, string> = {
    PROVIDER_REPORTED: "costPage.usageEvidence.providerReported",
    DERIVED_EXACT: "costPage.usageEvidence.derivedExact",
    UNAVAILABLE: "costPage.usageEvidence.unavailable",
  };
  return t(keys[value]);
}

export function costUsageBillabilityLabel(
  value: UsageBillability | null,
  t: Translate,
): string {
  if (value === "BILLABLE") return t("costPage.usageBillability.billable");
  if (value === "NOT_BILLABLE") return t("costPage.usageBillability.notBillable");
  return t("common.notAvailable");
}

export function costUsageCompletenessLabel(
  value: UsageCompleteness | null,
  t: Translate,
): string {
  if (value === "COMPLETE") return t("costPage.usageCompleteness.complete");
  if (value === "PARTIAL") return t("costPage.usageCompleteness.partial");
  return t("common.notAvailable");
}

export function costUsageFinalityLabel(
  value: UsageFinality | null,
  t: Translate,
): string {
  if (value === "FINAL") return t("costPage.usageFinality.final");
  if (value === "NON_FINAL") return t("costPage.usageFinality.nonFinal");
  return t("common.notAvailable");
}

export function costReportedProfileLabel(
  value: ReportedCostProfile,
  t: Translate,
): string {
  return value === "NONE"
    ? t("costPage.reportedProfile.none")
    : t("costPage.reportedProfile.openRouterUsd");
}

export function costReportedStateLabel(
  value: CostAnalysisReportedCostState,
  t: Translate,
): string {
  const keys: Record<CostAnalysisReportedCostState, string> = {
    ABSENT: "costPage.reportedState.absent",
    REPORTED: "costPage.reportedState.reported",
    INVALID: "costPage.reportedState.invalid",
  };
  return t(keys[value]);
}

export function costComparisonStateLabel(
  value: CostAnalysisReportedComparisonState,
  t: Translate,
): string {
  const keys: Record<CostAnalysisReportedComparisonState, string> = {
    NOT_CONFIGURED: "costPage.comparisonState.notConfigured",
    NOT_COMPARABLE: "costPage.comparisonState.notComparable",
    COMPARABLE: "costPage.comparisonState.comparable",
  };
  return t(keys[value]);
}

export function costComparisonReasonLabel(
  value: CostAnalysisReportedComparisonReason,
  t: Translate,
): string {
  const keys: Record<CostAnalysisReportedComparisonReason, string> = {
    PRODUCER_NOT_CONFIGURED: "costPage.comparisonReason.producerNotConfigured",
    REPORTED_COST_MISSING: "costPage.comparisonReason.reportedCostMissing",
    REPORTED_COST_INVALID: "costPage.comparisonReason.reportedCostInvalid",
    LOCAL_COST_NOT_RATED: "costPage.comparisonReason.localCostNotRated",
    LOCAL_CURRENCY_UNAVAILABLE: "costPage.comparisonReason.localCurrencyUnavailable",
    CURRENCY_MISMATCH: "costPage.comparisonReason.currencyMismatch",
    COMPARABLE: "costPage.comparisonReason.comparable",
  };
  return t(keys[value]);
}
