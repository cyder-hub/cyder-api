export interface DynamicI18nKeySource {
  id: string;
  keyTemplates: readonly string[];
  values: readonly string[];
  placeholders?: Readonly<Record<string, readonly string[]>>;
  valueSource: string;
  notes?: string;
}

export interface DynamicI18nFallbackException {
  id: string;
  keyTemplate: string;
  guard: string;
  fallback: string;
}

export const DYNAMIC_I18N_KEY_SOURCES = [
  {
    id: "route-title",
    keyTemplates: ["{route.meta.titleKey}"],
    values: [],
    valueSource: "front/src/router/index.ts route meta.titleKey",
  },
  {
    id: "sidebar-item",
    keyTemplates: ["{navItem.i18nKey}"],
    values: [],
    valueSource: "front/src/router/nav-items.ts navItems[].i18nKey",
  },
  {
    id: "sidebar-section",
    keyTemplates: ["sidebar.sections.{section}"],
    values: ["operations", "traffic", "resources", "governance"],
    placeholders: {
      section: ["operations", "traffic", "resources", "governance"],
    },
    valueSource: "front/src/router/nav-items.ts NavSection",
  },
  {
    id: "dashboard-usage-metric",
    keyTemplates: ["dashboard.usageStats.metrics.{metric}"],
    values: [
      "known_token_lower_bound",
      "request_count",
      "success_rate",
      "error_count",
      "avg_latency",
      "avg_time_to_first_response_body",
      "avg_ttft",
      "known_input_token_lower_bound",
      "token_output_known_sum",
      "reasoning_output_tokens_known_sum",
    ],
    placeholders: {
      metric: [
        "known_token_lower_bound",
        "request_count",
        "success_rate",
        "error_count",
        "avg_latency",
        "avg_time_to_first_response_body",
        "avg_ttft",
        "known_input_token_lower_bound",
        "token_output_known_sum",
        "reasoning_output_tokens_known_sum",
      ],
    },
    valueSource: "front/src/components/UsageChart.vue metricOptions",
  },
  {
    id: "request-patch-prefix",
    keyTemplates: [
      "requestPatchVariant.placements.{placement}",
      "requestPatchVariant.operations.{operation}",
    ],
    values: ["requestPatchVariant", "HEADER", "QUERY", "BODY", "SET", "REMOVE"],
    placeholders: {
      placement: ["HEADER", "QUERY", "BODY"],
      operation: ["SET", "REMOVE"],
    },
    valueSource:
      "front/src/components/request-patch/RequestPatchVariantEditor.vue dynamic placement/operation labels",
  },
  {
    id: "api-key-governance",
    keyTemplates: [
      "apiKeyPage.status.{lifecycle}",
      "apiKeyPage.runtimeRejection.{reason}",
    ],
    values: [
      "active",
      "disabled",
      "expired",
      "expiringSoon",
      "none",
      "rpm",
      "concurrency",
      "dailyRequests",
      "dailyTokens",
      "monthlyTokens",
    ],
    placeholders: {
      lifecycle: ["active", "disabled", "expired", "expiringSoon"],
      reason: [
        "none",
        "disabled",
        "expired",
        "rpm",
        "concurrency",
        "dailyRequests",
        "dailyTokens",
        "monthlyTokens",
      ],
    },
    valueSource: "front/src/pages/api-key/** lifecycle and runtime rejection values",
  },
  {
    id: "api-key-edit-modal",
    keyTemplates: [
      "apiKeyEditModal.action.{action}",
      "apiKeyEditModal.scope.{scope}",
    ],
    values: ["ALLOW", "DENY", "PROVIDER", "MODEL"],
    placeholders: {
      action: ["ALLOW", "DENY"],
      scope: ["PROVIDER", "MODEL"],
    },
    valueSource: "front/src/pages/api-key/components/ApiKeyEditDialog.vue",
  },
  {
    id: "model-source-config-warnings",
    keyTemplates: [
      "modelSourceConfig.warnings.{warning}",
      "modelSourceConfig.warnings.{warning}Description",
    ],
    values: [
      "invalid_mode_binding_state",
      "explicit_empty",
      "no_visible_source",
      "no_enabled_source",
      "model_default_unavailable",
    ],
    placeholders: {
      warning: [
        "invalid_mode_binding_state",
        "explicit_empty",
        "no_visible_source",
        "no_enabled_source",
        "model_default_unavailable",
      ],
    },
    valueSource:
      "front/src/components/model-source-config/ModelSourceConfigEditor.vue warning summary",
  },
  {
    id: "model-kind",
    keyTemplates: ["modelKinds.{kind}"],
    values: ["CHAT", "EMBEDDING", "RERANK"],
    placeholders: {
      kind: ["CHAT", "EMBEDDING", "RERANK"],
    },
    valueSource: "front/src/pages/model*/** model kind selectors and summaries",
  },
  {
    id: "provider-source-operation",
    keyTemplates: [
      "providerEditPage.sources.operations.{operation}.label",
      "providerEditPage.sources.operations.{operation}.help",
    ],
    values: ["chatCompletions", "embeddings", "rerank"],
    placeholders: {
      operation: ["chatCompletions", "embeddings", "rerank"],
    },
    valueSource: "front/src/pages/provider-edit/** operationRows",
  },
] as const satisfies readonly DynamicI18nKeySource[];

export const DYNAMIC_I18N_FALLBACK_EXCEPTIONS =
  [] as const satisfies readonly DynamicI18nFallbackException[];
