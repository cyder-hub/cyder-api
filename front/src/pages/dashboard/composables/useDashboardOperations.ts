import { computed, type Ref } from "vue";
import type {
  DashboardOperationalSignals,
  DashboardOperationsSection,
  ProviderRuntimeLevel,
  TransformDiagnosticOutcome,
} from "../../../services/types";
import { formatTimestamp } from "../../../utils/datetime.ts";
import { formatNumberValue } from "../../../utils/number.ts";
import type { DashboardTranslator } from "../types";

const identityTranslate: DashboardTranslator = (key) => key;

export function getDegradedProviders(signals: DashboardOperationalSignals) {
  return [...signals.degraded_providers].sort(
    (left, right) =>
      right.error_count - left.error_count || left.provider_id - right.provider_id,
  );
}

export interface UseDashboardOperationsOptions {
  t?: DashboardTranslator;
}

export function transformOutcomeBadgeClass(outcome: TransformDiagnosticOutcome) {
  switch (outcome) {
    case "FATAL_ERROR":
    case "EXPLICIT_REJECT":
      return "border-red-200 bg-red-50 text-red-700 hover:bg-red-50";
    case "CONTROLLED_LOSS_MAJOR":
      return "border-orange-200 bg-orange-50 text-orange-800 hover:bg-orange-50";
    case "EVIDENCE_INCOMPLETE":
      return "border-amber-200 bg-amber-50 text-amber-800 hover:bg-amber-50";
    case "OBSERVATION_DEGRADED":
    case "CONTROLLED_LOSS_MINOR":
      return "border-yellow-200 bg-yellow-50 text-yellow-800 hover:bg-yellow-50";
    case "LOSSLESS":
    case "PASSTHROUGH":
    case "NOT_REQUIRED":
      return "border-gray-200 bg-gray-50 text-gray-600 hover:bg-gray-50";
  }
}

export function useDashboardOperations(
  operationsSection: Ref<DashboardOperationsSection>,
  options: UseDashboardOperationsOptions = {},
) {
  const t = options.t ?? identityTranslate;

  const degradedProviders = computed(() =>
    getDegradedProviders(operationsSection.value.operational_signals),
  );
  const transformDiagnostics = computed(
    () => operationsSection.value.transform_diagnostics,
  );
  const topTransformIssues = computed(() =>
    operationsSection.value.transform_diagnostics.top_issues.slice(0, 5),
  );
  const formatCount = (value: number | null | undefined) =>
    formatNumberValue(value ?? 0);

  const formatPercentage = (value: number | null | undefined) =>
    value == null ? "0%" : `${(value * 100).toFixed(1)}%`;

  const formatLatency = (value: number | null | undefined) =>
    value == null
      ? t("dashboard.empty.noLatency")
      : `${formatNumberValue(Math.round(value))} ms`;

  const formatLatencyCoverage = (
    value: number | null | undefined,
    sampleCount: number | null | undefined,
  ) => {
    const coverage = sampleCount == null || sampleCount === 0
      ? t("common.noSamples")
      : sampleCount === 1
        ? t("common.oneSample")
        : t("common.samples", { count: formatNumberValue(sampleCount) });
    return `${formatLatency(value)} · ${coverage}`;
  };

  const formatDateTime = (value: number | null | undefined) =>
    formatTimestamp(value) || "-";

  const runtimeLevelLabel = (level: ProviderRuntimeLevel) =>
    t(`providerRuntimePage.status.${level}`);

  const runtimeLevelBadgeClass = (level: ProviderRuntimeLevel) => {
    switch (level) {
      case "degraded":
        return "border-orange-200 bg-orange-50 text-orange-700 hover:bg-orange-50";
      case "healthy":
        return "border-emerald-200 bg-emerald-50 text-emerald-700 hover:bg-emerald-50";
      case "no_traffic":
        return "border-gray-200 bg-gray-100 text-gray-600 hover:bg-gray-100";
    }
  };
  const transformOutcomeLabel = (outcome: TransformDiagnosticOutcome) =>
    t(`recordPage.diagnostics.enum.${outcome}`);

  return {
    formatCount,
    formatDateTime,
    formatLatency,
    formatLatencyCoverage,
    formatPercentage,
    runtimeLevelBadgeClass,
    runtimeLevelLabel,
    degradedProviders,
    topTransformIssues,
    transformDiagnostics,
    transformOutcomeBadgeClass,
    transformOutcomeLabel,
  };
}
