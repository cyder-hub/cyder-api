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
    id: "logical-registry-diagnostic",
    keyTemplates: ["logicalModelPage.registry.diagnostic.{kind}"],
    values: ["invalid_base_name", "invalid_suffix", "invalid_public_name", "public_name_conflict", "missing_target_model", "missing_provider", "invalid_patch_scope", "duplicate_patch_scope"],
    placeholders: { kind: ["invalid_base_name", "invalid_suffix", "invalid_public_name", "public_name_conflict", "missing_target_model", "missing_provider", "invalid_patch_scope", "duplicate_patch_scope"] },
    valueSource: "front/src/services/types/publicNames.ts LogicalPublicNameDiagnosticKind",
  },

  {
    "id": "record-diagnostics",
    "keyTemplates": [
      "recordDiagnosticLabels.availability.{availability}",
      "recordDiagnosticLabels.availabilityHelp.{availability}",
      "recordDiagnosticLabels.reasons.{reason}",
      "recordDiagnosticLabels.actions.{action}",
      "recordDiagnosticLabels.impacts.{impact}",
      "recordDiagnosticLabels.parameters.{key}"
    ],
    "values": [
      "COMPLETE",
      "PARTIAL",
      "UNAVAILABLE",
      "COLLECTION_FAILED",
      "OBSERVATION_FAILED",
      "MISSING_SAVED_DIAGNOSTIC",
      "INVALID_SAVED_DIAGNOSTIC",
      "SUPPLEMENT",
      "DROP",
      "APPROXIMATE",
      "MERGE",
      "REJECT",
      "ERROR",
      "OBSERVATION_LIMIT",
      "EQUIVALENT",
      "SEMANTIC_LOSS",
      "REJECTED",
      "OBSERVATION_ONLY",
      "source_protocol",
      "target_protocol",
      "default_max_tokens",
      "input_count",
      "output_count",
      "observed_bytes"
    ],
    "placeholders": {
      "availability": [
        "COMPLETE",
        "PARTIAL",
        "UNAVAILABLE"
      ],
      "reason": [
        "COLLECTION_FAILED",
        "OBSERVATION_FAILED",
        "MISSING_SAVED_DIAGNOSTIC",
        "INVALID_SAVED_DIAGNOSTIC"
      ],
      "action": [
        "SUPPLEMENT",
        "DROP",
        "APPROXIMATE",
        "MERGE",
        "REJECT",
        "ERROR",
        "OBSERVATION_LIMIT"
      ],
      "impact": [
        "EQUIVALENT",
        "SEMANTIC_LOSS",
        "REJECTED",
        "ERROR",
        "OBSERVATION_ONLY"
      ],
      "key": [
        "source_protocol",
        "target_protocol",
        "default_max_tokens",
        "input_count",
        "output_count",
        "observed_bytes"
      ]
    },
    "valueSource": "front/src/services/types/records.ts TransformDiagnosticSide and TransformDiagnosticEvent"
  },

  {
    id: "record-statuses",
    keyTemplates: ["recordDiagnosticLabels.statuses.{value}"],
    values: ["NOT_EXECUTED", "PASSTHROUGH", "CONVERTED", "LOSSY", "REJECTED", "ERROR", "UNKNOWN"],
    placeholders: { value: ["NOT_EXECUTED", "PASSTHROUGH", "CONVERTED", "LOSSY", "REJECTED", "ERROR", "UNKNOWN"] },
    valueSource: "front/src/services/types/records.ts REQUEST_TRANSFORM_STATUSES",
  },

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
    id: "self-key-status",
    keyTemplates: ["selfKeys.status.{status}"],
    values: ["ACTIVE", "DISABLED", "EXPIRED"],
    placeholders: { status: ["ACTIVE", "DISABLED", "EXPIRED"] },
    valueSource: "front/src/pages/account-key/SelfKeyPage.vue",
  },
  {
    id: "self-home-base",
    keyTemplates: ["selfHome.base.{base}"],
    values: ["aggregate", "openai", "anthropic", "gemini"],
    placeholders: { base: ["aggregate", "openai", "anthropic", "gemini"] },
    valueSource: "front/src/pages/account-home/SelfHomePage.vue",
  },
  {
    id: "self-analysis-presets",
    keyTemplates: ["selfStatistics.presets.{preset}"],
    values: ["LAST_HOUR", "LAST_TWENTY_FOUR_HOURS", "TODAY", "YESTERDAY", "LAST_SEVEN_DAYS", "LAST_THIRTY_DAYS", "THIS_MONTH", "LAST_MONTH"],
    placeholders: { preset: ["LAST_HOUR", "LAST_TWENTY_FOUR_HOURS", "TODAY", "YESTERDAY", "LAST_SEVEN_DAYS", "LAST_THIRTY_DAYS", "THIS_MONTH", "LAST_MONTH"] },
    valueSource: "front/src/pages/account-statistics/SelfStatisticsRangePicker.vue",
  },
  {
    id: "self-analysis-trend",
    keyTemplates: ["selfStatistics.metrics.{metric}"],
    values: ["REQUESTS", "SUCCESS", "ERROR", "CANCELLED", "INPUT_TOKENS", "OUTPUT_TOKENS", "WALLET"],
    placeholders: { metric: ["REQUESTS", "SUCCESS", "ERROR", "CANCELLED", "INPUT_TOKENS", "OUTPUT_TOKENS", "WALLET"] },
    valueSource: "front/src/pages/account-statistics/SelfStatisticsPage.vue",
  },
  {
    id: "self-record-status-source-consumption",
    keyTemplates: ["selfRecords.statusValue.{status}", "selfRecords.sourceValue.{source}", "selfRecords.consumption.{consumption}"],
    values: ["SUCCESS", "ERROR", "CANCELLED", "STANDARD", "ADMIN_DIAGNOSTIC", "DEBITED", "ZERO", "NOT_CHARGED", "UNSETTLED", "UNKNOWN"],
    placeholders: {
      status: ["SUCCESS", "ERROR", "CANCELLED"],
      source: ["STANDARD", "ADMIN_DIAGNOSTIC"],
      consumption: ["DEBITED", "ZERO", "NOT_CHARGED", "UNSETTLED", "UNKNOWN"],
    },
    valueSource: "front/src/pages/account-record/SelfRecordPage.vue",
  },
  {
    id: "self-connection-errors-and-shapes",
    keyTemplates: ["selfConnection.errors.{error}", "selfConnection.shapes.{shape}"],
    values: ["failed", "unavailable", "changed", "TEXT", "TEXT_DOCUMENTS", "IMAGE_PROMPT", "LOCAL_IMAGE", "GEMINI_IMAGE"],
    placeholders: { error: ["failed", "unavailable", "changed"], shape: ["TEXT", "TEXT_DOCUMENTS", "IMAGE_PROMPT", "LOCAL_IMAGE", "GEMINI_IMAGE"] },
    valueSource: "front/src/pages/account-model/SelfConnectionGuide.vue",
  },
  {
    id: "self-model-price-status",
    keyTemplates: ["selfModels.priceStatus.{status}"],
    values: ["FREE", "METERED", "PRICE_UNAVAILABLE"],
    placeholders: { status: ["FREE", "METERED", "PRICE_UNAVAILABLE"] },
    valueSource: "front/src/pages/account-model/SelfPricePopover.vue",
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
      "requestPatchVariant.contracts.{contract}",
      "requestPatchVariant.applicability.{applicability}",
      "requestPatchVariant.violations.{violation}",
      "requestPatchVariant.origins.{origin}",
      "requestPatchVariant.status.{status}",
    ],
    values: ["requestPatchVariant", "HEADER", "QUERY", "BODY", "SET", "REMOVE"],
    placeholders: {
      placement: ["HEADER", "QUERY", "BODY"],
      operation: ["SET", "REMOVE"],
      contract: [
        "CHAT_COMPLETIONS",
        "RESPONSES",
        "IMAGES_GENERATIONS",
        "IMAGES_EDITS",
        "ANTHROPIC_MESSAGES",
        "GEMINI_GENERATE_CONTENT",
        "GEMINI_COUNT_TOKENS",
        "OPENAI_EMBEDDINGS",
        "COMPATIBLE_RERANK",
        "SILICONFLOW_IMAGES",
        "OPENROUTER_IMAGES",
      ],
      applicability: [
        "APPLICABLE",
        "UNSUPPORTED_REQUEST_CONTRACT",
        "DUPLICATE_SCOPE",
        "INVALID_RULES",
      ],
      violation: [
        "TemperatureRange",
        "ProbabilityRange",
        "PositiveInteger",
        "NonNegativeInteger",
        "GeminiOpenaiTokenBiasUnsupported",
        "InvalidRuleJson",
        "RuleBudget",
        "KnownParameterShape",
      ],
      origin: ["ProviderBase", "ModelBase", "ProviderSuffix", "ModelSuffix"],
      status: ["Effective", "Overridden", "Conflicted", "Masked", "Dormant"],
    },
    valueSource:
      "front/src/components/request-patch/RequestPatchVariantEditor.vue dynamic placement/operation labels",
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
    id: "rate-card-version-state-phase",
    keyTemplates: ["rateCardVersion.phase.{phase}"],
    values: ["CANCELLED", "FUTURE", "CURRENT", "HISTORICAL"],
    placeholders: {
      phase: ["FUTURE", "CURRENT", "HISTORICAL", "CANCELLED"],
    },
    valueSource: "front/src/pages/rate-card/components/RateCardTimeline.vue",
  },
  {
    id: "rate-card-selector",
    keyTemplates: ["rateCard.selectors.{selector}"],
    values: [
      "request",
      "token_input_uncached",
      "token_input_cache_read",
      "token_input_cache_write",
      "token_input_aggregate",
      "token_output",
      "token_reasoning",
      "image_reference",
      "image_mask",
      "image_final",
    ],
    placeholders: {
      selector: [
        "request",
        "token_input_uncached",
        "token_input_cache_read",
        "token_input_cache_write",
        "token_input_aggregate",
        "token_output",
        "token_reasoning",
        "image_reference",
        "image_mask",
        "image_final",
      ],
    },
    valueSource:
      "front/src/pages/rate-card/composables/pricingProfileEditor.ts PRICE_SELECTOR_OPTIONS",
  },
  {
    id: "pricing-adjustment-phase",
    keyTemplates: ["pricingAdjustmentPage.phases.{phase}"],
    values: ["SCHEDULED", "ACTIVE", "STOPPED", "EXPIRED"],
    placeholders: {
      phase: ["SCHEDULED", "ACTIVE", "STOPPED", "EXPIRED"],
    },
    valueSource: "front/src/services/types/pricingAdjustments.ts",
  },
  {
    id: "provider-channel-types",
    keyTemplates: ["providerEditPage.channel.types.{channel}"],
    values: [
      "OPENAI",
      "ANTHROPIC",
      "GEMINI",
      "DEEPSEEK",
      "CLINEPASS",
      "CLIPROXYAPI",
      "SILICONFLOW",
      "OPENROUTER",
      "OPENCODE_ZEN",
      "OPENCODE_GO",
      "COMMAND_CODE",
      "OLLAMA_CLOUD",
      "VERTEX_AI",
      "OPENAI_COMPATIBLE",
      "RESPONSES_COMPATIBLE",
      "ANTHROPIC_COMPATIBLE",
      "GEMINI_COMPATIBLE",
    ],
    placeholders: {
      channel: [
        "OPENAI",
        "ANTHROPIC",
        "GEMINI",
        "DEEPSEEK",
        "CLINEPASS",
        "CLIPROXYAPI",
        "SILICONFLOW",
        "OPENROUTER",
        "OPENCODE_ZEN",
        "OPENCODE_GO",
        "COMMAND_CODE",
        "OLLAMA_CLOUD",
        "VERTEX_AI",
        "OPENAI_COMPATIBLE",
        "RESPONSES_COMPATIBLE",
        "ANTHROPIC_COMPATIBLE",
        "GEMINI_COMPATIBLE",
      ],
    },
    valueSource: "Manager channel definitions",
  },
  {
    id: "provider-channel-apis",
    keyTemplates: ["providerEditPage.channel.apis.{api}"],
    values: [
      "responses",
      "chat_completions",
      "images_generations",
      "images_edits",
      "embeddings",
      "messages",
      "generate_content",
      "count_tokens",
      "openai_chat",
      "openai_embeddings",
      "rerank",
    ],
    placeholders: {
      api: [
        "responses",
        "chat_completions",
        "images_generations",
        "images_edits",
        "embeddings",
        "messages",
        "generate_content",
        "count_tokens",
        "openai_chat",
        "openai_embeddings",
        "rerank",
      ],
    },
    valueSource: "Manager channel definitions",
  },
  {
    id: "provider-model-channel-failures",
    keyTemplates: ["providerEditPage.modelChannel.failures.{failure}"],
    values: [
      "instance_unavailable",
      "unsupported_operation",
      "credential_unavailable",
      "no_legal_api",
      "ambiguous_api",
      "unsupported_request_contract",
      "invalid_patch",
      "unsupported_control_field",
      "critical_semantic_mismatch",
    ],
    placeholders: {
      failure: [
        "instance_unavailable",
        "unsupported_operation",
        "credential_unavailable",
        "no_legal_api",
        "ambiguous_api",
        "unsupported_request_contract",
        "invalid_patch",
        "unsupported_control_field",
        "critical_semantic_mismatch",
      ],
    },
    valueSource: "Model channel summary",
  },
  { id: "self-errors-history", keyTemplates: ["selfErrors.history.{code}"], values: ["CREDENTIAL", "ACCESS", "LIMIT", "BALANCE", "REQUEST", "UPSTREAM_TIMEOUT", "UPSTREAM_LIMIT", "UPSTREAM", "GATEWAY", "CANCELLED"], placeholders: { code: ["CREDENTIAL", "ACCESS", "LIMIT", "BALANCE", "REQUEST", "UPSTREAM_TIMEOUT", "UPSTREAM_LIMIT", "UPSTREAM", "GATEWAY", "CANCELLED"] }, valueSource: "Closed self error codes" },
  { id: "self-errors-query", keyTemplates: ["selfErrors.query.{code}"], values: ["CREDENTIAL", "ACCESS", "INVALID", "NOT_FOUND", "BUSY", "TIMEOUT", "UNAVAILABLE"], placeholders: { code: ["CREDENTIAL", "ACCESS", "INVALID", "NOT_FOUND", "BUSY", "TIMEOUT", "UNAVAILABLE"] }, valueSource: "Closed self error codes" },
  { id: "self-errors-actions", keyTemplates: ["selfErrors.actions.{code}"], values: ["CHECK_KEYS", "VIEW_MODELS", "VIEW_CREDIT", "CHECK_REQUEST", "WAIT_AND_RETRY", "CONTACT_ADMIN"], placeholders: { code: ["CHECK_KEYS", "VIEW_MODELS", "VIEW_CREDIT", "CHECK_REQUEST", "WAIT_AND_RETRY", "CONTACT_ADMIN"] }, valueSource: "Closed self error codes" },
  { id: "self-errors-help", keyTemplates: ["selfErrors.help.{code}"], values: ["CHECK_KEYS", "VIEW_MODELS", "VIEW_CREDIT", "CHECK_REQUEST", "WAIT_AND_RETRY", "CONTACT_ADMIN"], placeholders: { code: ["CHECK_KEYS", "VIEW_MODELS", "VIEW_CREDIT", "CHECK_REQUEST", "WAIT_AND_RETRY", "CONTACT_ADMIN"] }, valueSource: "Closed self error codes" },
] as const satisfies readonly DynamicI18nKeySource[];

export const DYNAMIC_I18N_FALLBACK_EXCEPTIONS =
  [] as const satisfies readonly DynamicI18nFallbackException[];
