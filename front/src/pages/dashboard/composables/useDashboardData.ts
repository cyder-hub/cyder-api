import { computed, ref } from "vue";
import type {
  DashboardOperationsSection,
  DashboardKpiSection,
  DashboardResponse,
  DashboardRuntimeSummary,
  DashboardResourcesSection,
  SupervisedTaskFailureCategory,
  SupervisedTaskPolicy,
  SupervisedTaskState,
} from "../../../services/types/dashboard.ts";
import type { ProviderRuntimeLevel } from "../../../services/types/providerRuntime.ts";
import type { RuntimeStateBackendStatus } from "../../../services/types/shared.ts";
import { TRANSFORM_DIAGNOSTIC_OUTCOMES } from "../../../services/types/records.ts";
import {
  buildEmptyUsageAggregate,
  hasKnownTokenSample,
} from "../../../services/types/usage.ts";
import {
  buildDefaultRuntimeStateBackendStatus,
  buildRuntimeStateBackendRows,
} from "../../../utils/runtimeBackend.ts";
import { formatTimestamp } from "../../../utils/datetime.ts";
import { formatNumberValue } from "../../../utils/number.ts";
import type {
  DashboardApiClient,
  DashboardTranslator,
} from "../types";

const identityTranslate: DashboardTranslator = (key) => key;

export const TASK_POLICY_LABEL_KEYS: Record<SupervisedTaskPolicy, string> = {
  CRITICAL: "dashboard.taskSupervision.policy.CRITICAL",
  DEGRADABLE: "dashboard.taskSupervision.policy.DEGRADABLE",
};

export const TASK_POLICY_BADGE_CLASSES: Record<SupervisedTaskPolicy, string> = {
  CRITICAL: "border-gray-400 bg-gray-100 text-gray-900 hover:bg-gray-100",
  DEGRADABLE: "border-gray-200 bg-white text-gray-600 hover:bg-white",
};

export const TASK_STATE_LABEL_KEYS: Record<SupervisedTaskState, string> = {
  DISABLED: "dashboard.taskSupervision.state.DISABLED",
  STARTING: "dashboard.taskSupervision.state.STARTING",
  RUNNING: "dashboard.taskSupervision.state.RUNNING",
  DEGRADED: "dashboard.taskSupervision.state.DEGRADED",
  FAILED: "dashboard.taskSupervision.state.FAILED",
  STOPPING: "dashboard.taskSupervision.state.STOPPING",
  STOPPED: "dashboard.taskSupervision.state.STOPPED",
};

export const TASK_STATE_BADGE_CLASSES: Record<SupervisedTaskState, string> = {
  DISABLED: "border-gray-200 bg-gray-100 text-gray-600 hover:bg-gray-100",
  STARTING: "border-sky-200 bg-sky-50 text-sky-700 hover:bg-sky-50",
  RUNNING: "border-emerald-200 bg-emerald-50 text-emerald-700 hover:bg-emerald-50",
  DEGRADED: "border-orange-200 bg-orange-50 text-orange-700 hover:bg-orange-50",
  FAILED: "border-red-200 bg-red-50 text-red-700 hover:bg-red-50",
  STOPPING: "border-amber-200 bg-amber-50 text-amber-700 hover:bg-amber-50",
  STOPPED: "border-gray-300 bg-gray-50 text-gray-700 hover:bg-gray-50",
};

export const TASK_FAILURE_CATEGORY_LABEL_KEYS: Record<
  SupervisedTaskFailureCategory,
  string
> = {
  TICK_FAILED: "dashboard.taskSupervision.failureCategory.TICK_FAILED",
  UNEXPECTED_RETURN:
    "dashboard.taskSupervision.failureCategory.UNEXPECTED_RETURN",
  PANIC: "dashboard.taskSupervision.failureCategory.PANIC",
  JOIN_FAILED: "dashboard.taskSupervision.failureCategory.JOIN_FAILED",
};

export function buildEmptyDashboard(): DashboardResponse {
  return {
    overview: {
      provider_count: 0,
      enabled_provider_count: 0,
      model_count: 0,
      enabled_model_count: 0,
      provider_credential_count: 0,
      enabled_provider_credential_count: 0,
      api_key_count: 0,
      enabled_api_key_count: 0,
    },
    today: {
      request_count: 0,
      success_count: 0,
      error_count: 0,
      success_rate: null,
      usage: buildEmptyUsageAggregate(),
      avg_time_to_first_response_body_ms: null,
      time_to_first_response_body_sample_count: 0,
      avg_ttft_ms: null,
      ttft_sample_count: 0,
      avg_total_latency_ms: null,
      total_latency_sample_count: 0,
      active_provider_count: 0,
      active_model_count: 0,
      active_api_key_count: 0,
    },
    runtime: {
      window: "1h",
      generated_at: 0,
      total_provider_count: 0,
      enabled_provider_count: 0,
      total_channel_api_count: 0,
      enabled_channel_api_count: 0,
      healthy_count: 0,
      degraded_count: 0,
      no_traffic_count: 0,
    },
    runtime_state_backend: buildDefaultRuntimeStateBackendStatus(),
    task_supervision: {
      evaluated_at: 0,
      summary: {
        total: 0,
        disabled: 0,
        running: 0,
        degraded: 0,
        failed: 0,
        stopping: 0,
        stopped: 0,
      },
      tasks: [],
    },
    operational_signals: {
      degraded_providers: [],
      top_error_providers: [],
    },
    top_providers: [],
    top_models: [],
    transform_diagnostics: {
      window: "1h",
      window_start: 0,
      window_end: 3_600_000,
      scope_request_count: 0,
      classified_request_count: 0,
      not_reached_request_count: 0,
      attention_request_count: 0,
      outcomes: TRANSFORM_DIAGNOSTIC_OUTCOMES.map((outcome) => ({
        outcome,
        request_count: 0,
      })),
      top_issues: [],
    },
  };
}

export function buildEmptyDashboardKpiSection(): DashboardKpiSection {
  const dashboard = buildEmptyDashboard();
  return {
    today: dashboard.today,
    runtime: dashboard.runtime,
  };
}

export function buildEmptyDashboardResourcesSection(): DashboardResourcesSection {
  const dashboard = buildEmptyDashboard();
  return {
    overview: dashboard.overview,
    today: dashboard.today,
    runtime: dashboard.runtime,
    runtime_state_backend: dashboard.runtime_state_backend,
    task_supervision: dashboard.task_supervision,
  };
}

export function buildEmptyDashboardOperationsSection(): DashboardOperationsSection {
  const dashboard = buildEmptyDashboard();
  return {
    operational_signals: dashboard.operational_signals,
    top_providers: dashboard.top_providers,
    top_models: dashboard.top_models,
    transform_diagnostics: dashboard.transform_diagnostics,
  };
}

export interface UseDashboardDataOptions {
  api: DashboardApiClient;
  t?: DashboardTranslator;
  getUnknownErrorMessage?: () => string;
  logError?: (message: string, error: unknown) => void;
}

export function useDashboardData(options: UseDashboardDataOptions) {
  const api = options.api;
  const t = options.t ?? identityTranslate;
  const getUnknownErrorMessage =
    options.getUnknownErrorMessage ?? (() => "Unknown error");
  const logError = options.logError ?? (() => {});

  if (!api) {
    throw new Error("useDashboardData requires an api client");
  }

  const kpiSection = ref(buildEmptyDashboardKpiSection());
  const resourcesSection = ref(buildEmptyDashboardResourcesSection());
  const operationsSection = ref(buildEmptyDashboardOperationsSection());

  const kpiLoading = ref(true);
  const resourcesLoading = ref(true);
  const operationsLoading = ref(true);

  const kpiError = ref<string | null>(null);
  const resourcesError = ref<string | null>(null);
  const operationsError = ref<string | null>(null);

  const isRefreshing = computed(
    () => kpiLoading.value || resourcesLoading.value || operationsLoading.value,
  );

  const toErrorMessage = (error: unknown) =>
    error instanceof Error && error.message ? error.message : getUnknownErrorMessage();

  const fetchDashboard = async () => {
    kpiLoading.value = true;
    resourcesLoading.value = true;
    operationsLoading.value = true;
    kpiError.value = null;
    resourcesError.value = null;
    operationsError.value = null;
    try {
      const dashboard = await api.getSystemDashboard();
      kpiSection.value = {
        today: dashboard.today,
        runtime: dashboard.runtime,
      };
      resourcesSection.value = {
        overview: dashboard.overview,
        today: dashboard.today,
        runtime: dashboard.runtime,
        runtime_state_backend: dashboard.runtime_state_backend,
        task_supervision: dashboard.task_supervision,
      };
      operationsSection.value = {
        operational_signals: dashboard.operational_signals,
        top_providers: dashboard.top_providers,
        top_models: dashboard.top_models,
        transform_diagnostics: dashboard.transform_diagnostics,
      };
    } catch (error) {
      logError("Failed to fetch dashboard snapshot:", error);
      kpiSection.value = buildEmptyDashboardKpiSection();
      resourcesSection.value = buildEmptyDashboardResourcesSection();
      operationsSection.value = buildEmptyDashboardOperationsSection();
      const message = toErrorMessage(error);
      kpiError.value = message;
      resourcesError.value = message;
      operationsError.value = message;
    } finally {
      kpiLoading.value = false;
      resourcesLoading.value = false;
      operationsLoading.value = false;
    }
  };

  const formatCount = (value: number | null | undefined) =>
    formatNumberValue(value ?? 0);

  const formatPercentage = (value: number | null | undefined) =>
    value == null ? "0%" : `${(value * 100).toFixed(1)}%`;

  const formatLatency = (value: number | null | undefined) =>
    value == null
      ? t("dashboard.empty.noLatency")
      : `${formatNumberValue(Math.round(value))} ms`;

  const formatSampleCount = (sampleCount: number) =>
    sampleCount === 0
      ? t("common.noSamples")
      : sampleCount === 1
        ? t("common.oneSample")
        : t("common.samples", { count: formatNumberValue(sampleCount) });

  const formatLatencyCoverage = (value: number | null, sampleCount: number) =>
    `${formatLatency(value)} · ${formatSampleCount(sampleCount)}`;

  const formatDateTime = (value: number | null | undefined) =>
    formatTimestamp(value) || t("common.notAvailable");

  const taskPolicyLabel = (policy: SupervisedTaskPolicy) =>
    t(TASK_POLICY_LABEL_KEYS[policy]);

  const taskPolicyBadgeClass = (policy: SupervisedTaskPolicy) =>
    TASK_POLICY_BADGE_CLASSES[policy];

  const taskStateLabel = (state: SupervisedTaskState) =>
    t(TASK_STATE_LABEL_KEYS[state]);

  const taskStateBadgeClass = (state: SupervisedTaskState) =>
    TASK_STATE_BADGE_CLASSES[state];

  const taskFailureCategoryLabel = (
    category: SupervisedTaskFailureCategory | null,
  ) =>
    category == null
      ? t("common.notAvailable")
      : t(TASK_FAILURE_CATEGORY_LABEL_KEYS[category]);

  const taskSupervision = computed(
    () => resourcesSection.value.task_supervision,
  );

  const runtimeWindowLabel = (window: DashboardRuntimeSummary["window"]) =>
    t(`providerRuntimePage.window.${window}`);

  const backendLabel = (
    backend: RuntimeStateBackendStatus["runtime_effective_backend"],
  ) =>
    backend === "memory" || backend === "redis"
      ? t(`dashboard.runtimeState.backend.${backend}`)
      : backend;

  const runtimeBadgeClass = (key: string) => {
    switch (key) {
      case "degraded_count":
        return "border-orange-200 bg-orange-50 text-orange-700 hover:bg-orange-50";
      case "healthy_count":
        return "border-emerald-200 bg-emerald-50 text-emerald-700 hover:bg-emerald-50";
      default:
        return "border-gray-200 bg-gray-50 text-gray-700 hover:bg-gray-50";
    }
  };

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

  const runtimeBackendStatus = computed(
    () => resourcesSection.value.runtime_state_backend,
  );

  const runtimeBackendHeadline = computed(() =>
    t("dashboard.runtimeState.description", {
      runtime: backendLabel(runtimeBackendStatus.value.runtime_effective_backend),
      catalog: backendLabel(runtimeBackendStatus.value.catalog_cache_backend),
    }),
  );

  const runtimeBackendRows = computed(() =>
    buildRuntimeStateBackendRows(runtimeBackendStatus.value).map((row) => ({
      key: row.key,
      label: t(`dashboard.runtimeState.scope.${row.key}`),
      configured: backendLabel(row.configured),
      effective: backendLabel(row.effective),
      changed: row.changed,
    })),
  );

  const runtimeBackendBadgeLabel = computed(() => {
    if (runtimeBackendStatus.value.runtime_degraded) {
      return t("dashboard.runtimeState.status.degraded");
    }
    if (
      runtimeBackendStatus.value.runtime_effective_backend === "memory" &&
      !runtimeBackendStatus.value.fallback_reason
    ) {
      return t("dashboard.runtimeState.status.recommended");
    }
    return backendLabel(runtimeBackendStatus.value.runtime_effective_backend);
  });

  const runtimeBackendBadgeClass = computed(() => {
    if (runtimeBackendStatus.value.runtime_degraded) {
      return "border-red-200 bg-red-50 text-red-700 hover:bg-red-50";
    }
    return "border-gray-200 bg-gray-50 text-gray-700 hover:bg-gray-50";
  });

  const runtimeBackendDetail = computed(() => {
    if (runtimeBackendStatus.value.fallback_reason) {
      return t("dashboard.runtimeState.fallback", {
        reason: runtimeBackendStatus.value.fallback_reason,
      });
    }
    if (runtimeBackendStatus.value.catalog_cache_fallback_reason) {
      return t("dashboard.runtimeState.catalogFallback", {
        reason: runtimeBackendStatus.value.catalog_cache_fallback_reason,
      });
    }
    if (
      runtimeBackendStatus.value.runtime_effective_backend === "memory"
    ) {
      return t("dashboard.runtimeState.recommendedHint");
    }
    if (runtimeBackendStatus.value.runtime_effective_backend === "redis") {
      return t("dashboard.runtimeState.redisHint");
    }
    return "";
  });

  const kpiCards = computed(() => [
    {
      key: "requests",
      label: t("dashboard.kpi.requests"),
      value: formatCount(kpiSection.value.today.request_count),
      description: `${t("dashboard.kpi.success")} ${formatCount(
        kpiSection.value.today.success_count,
      )} / ${t("dashboard.kpi.errors")} ${formatCount(
        kpiSection.value.today.error_count,
      )}`,
    },
    {
      key: "success_rate",
      label: t("dashboard.kpi.successRate"),
      value: formatPercentage(kpiSection.value.today.success_rate),
      description: t("dashboard.kpi.windowToday"),
    },
    {
      key: "tokens",
      label: t("dashboard.kpi.totalTokens"),
      value: hasKnownTokenSample(kpiSection.value.today.usage)
        ? formatCount(kpiSection.value.today.usage.known_token_lower_bound)
        : t("common.notAvailable"),
      description: `${t("dashboard.kpi.inputTokens")} ${formatCount(
        kpiSection.value.today.usage.known_input_token_lower_bound,
      )} · ${t("dashboard.kpi.usageGaps")} ${formatCount(
        kpiSection.value.today.usage.token_usage_gap_count,
      )}`,
    },
    {
      key: "first_response_body_latency",
      label: t("dashboard.kpi.firstResponseBody"),
      value: formatLatencyCoverage(
        kpiSection.value.today.avg_time_to_first_response_body_ms,
        kpiSection.value.today.time_to_first_response_body_sample_count,
      ),
      description: t("dashboard.kpi.latencyTooltip"),
      title: t("dashboard.kpi.latencyTooltip"),
    },
    {
      key: "ttft",
      label: t("dashboard.kpi.ttft"),
      value: formatLatencyCoverage(
        kpiSection.value.today.avg_ttft_ms,
        kpiSection.value.today.ttft_sample_count,
      ),
      description: t("dashboard.kpi.latencyTooltip"),
      title: t("dashboard.kpi.latencyTooltip"),
    },
    {
      key: "total_latency",
      label: t("dashboard.kpi.avgLatency"),
      value: formatLatencyCoverage(
        kpiSection.value.today.avg_total_latency_ms,
        kpiSection.value.today.total_latency_sample_count,
      ),
      description: t("dashboard.kpi.latencyTooltip"),
      title: t("dashboard.kpi.latencyTooltip"),
    },
    {
      key: "runtime_issues",
      label: t("dashboard.kpi.runtimeIssues"),
      value: formatCount(kpiSection.value.runtime.degraded_count),
      description: `${t("dashboard.kpi.runtimeWindow")} ${runtimeWindowLabel(
        kpiSection.value.runtime.window,
      )}`,
    },
  ]);

  const resourceItems = computed(() => [
    {
      key: "providers",
      label: t("dashboard.resources.providers"),
      value: `${formatCount(
        resourcesSection.value.overview.enabled_provider_count,
      )} / ${formatCount(resourcesSection.value.overview.provider_count)}`,
      description: t("dashboard.resources.enabledTotal"),
    },
    {
      key: "models",
      label: t("dashboard.resources.models"),
      value: `${formatCount(
        resourcesSection.value.overview.enabled_model_count,
      )} / ${formatCount(resourcesSection.value.overview.model_count)}`,
      description: t("dashboard.resources.enabledTotal"),
    },
    {
      key: "provider_credentials",
      label: t("dashboard.resources.providerCredentials"),
      value: `${formatCount(
        resourcesSection.value.overview.enabled_provider_credential_count,
      )} / ${formatCount(resourcesSection.value.overview.provider_credential_count)}`,
      description: t("dashboard.resources.enabledTotal"),
    },
    {
      key: "api_keys",
      label: t("dashboard.resources.apiKeys"),
      value: `${formatCount(
        resourcesSection.value.overview.enabled_api_key_count,
      )} / ${formatCount(resourcesSection.value.overview.api_key_count)}`,
      description: `${t("dashboard.resources.activeToday")} ${formatCount(
        resourcesSection.value.today.active_api_key_count,
      )}`,
    },
  ]);

  const runtimeItems = computed(() => [
    {
      key: "total_provider_count",
      label: t("dashboard.runtime.providers"),
      value: formatCount(resourcesSection.value.runtime.total_provider_count),
      description: t("dashboard.runtime.windowDetail", {
        window: runtimeWindowLabel(resourcesSection.value.runtime.window),
      }),
    },
    {
      key: "total_channel_api_count",
      label: t("dashboard.runtime.channelApis"),
      value: formatCount(resourcesSection.value.runtime.total_channel_api_count),
      description: t("dashboard.runtime.windowDetail", {
        window: runtimeWindowLabel(resourcesSection.value.runtime.window),
      }),
    },
    {
      key: "enabled_channel_api_count",
      label: t("dashboard.runtime.enabledChannelApis"),
      value: formatCount(resourcesSection.value.runtime.enabled_channel_api_count),
      description: t("dashboard.runtime.windowDetail", {
        window: runtimeWindowLabel(resourcesSection.value.runtime.window),
      }),
    },
    {
      key: "healthy_count",
      label: t("providerRuntimePage.summary.healthy"),
      value: formatCount(resourcesSection.value.runtime.healthy_count),
      description: t("dashboard.runtime.windowDetail", {
        window: runtimeWindowLabel(resourcesSection.value.runtime.window),
      }),
    },
    {
      key: "degraded_count",
      label: t("providerRuntimePage.summary.degraded"),
      value: formatCount(resourcesSection.value.runtime.degraded_count),
      description: t("dashboard.runtime.degradedHint"),
    },
    {
      key: "no_traffic_count",
      label: t("providerRuntimePage.summary.noTraffic"),
      value: formatCount(resourcesSection.value.runtime.no_traffic_count),
      description: t("dashboard.runtime.noTrafficHint"),
    },
    {
      key: "active_provider_count",
      label: t("dashboard.runtime.activeProviders"),
      value: formatCount(resourcesSection.value.today.active_provider_count),
      description: `${t("dashboard.runtime.activeModels")} ${formatCount(
        resourcesSection.value.today.active_model_count,
      )}`,
    },
  ]);

  return {
    operationsError,
    operationsLoading,
    operationsSection,
    fetchDashboard,
    formatCount,
    formatDateTime,
    formatLatency,
    formatPercentage,
    isRefreshing,
    kpiCards,
    kpiError,
    kpiLoading,
    kpiSection,
    resourceItems,
    resourcesError,
    resourcesLoading,
    resourcesSection,
    runtimeBackendBadgeClass,
    runtimeBackendBadgeLabel,
    runtimeBackendDetail,
    runtimeBackendHeadline,
    runtimeBackendRows,
    runtimeBackendStatus,
    runtimeBadgeClass,
    runtimeItems,
    runtimeLevelBadgeClass,
    taskFailureCategoryLabel,
    taskPolicyBadgeClass,
    taskPolicyLabel,
    taskStateBadgeClass,
    taskStateLabel,
    taskSupervision,
  };
}
