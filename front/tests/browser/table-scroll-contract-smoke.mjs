#!/usr/bin/env node

import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { createServer } from "node:http";
import { mkdtempSync, readFileSync, rmSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { extname, join, normalize } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(fileURLToPath(new URL("../../", import.meta.url)));
const distRoot = join(root, "dist");
const chromeBinary = process.env.CHROME_BIN || "/usr/bin/google-chrome";
const temporaryRoot = mkdtempSync(join(tmpdir(), "cyder-table-scroll-smoke-"));
const chromeProfile = join(temporaryRoot, "chrome-profile");
const now = 1_788_100_000_000;
const revealedProviderKey = "sk-browser-provider-revealed";

statSync(join(distRoot, "index.html"));

const apiKey = {
  id: 91,
  version_id: 191,
  version_no: 1,
  name: "ops-key",
  credential: { id: 291, key_prefix: "cyder-ab", key_last4: "1234" },
};
const provider = {
  id: 7,
  version_id: 71,
  version_no: 1,
  provider_key: "openai-main",
  name: "OpenAI Main",
};
const model = {
  id: 11,
  version_id: 111,
  version_no: 1,
  public_name: "gpt-4o",
  upstream_model_name: "gpt-4o",
  model_kind: "CHAT",
};

const usageAggregate = () => ({
  token_uncached_input: { known_sum: 120, known_count: 1 },
  token_cache_write: { known_sum: 0, known_count: 0 },
  token_cache_read: { known_sum: 0, known_count: 0 },
  token_output: { known_sum: 48, known_count: 1 },
  request_count: { known_sum: 1, known_count: 1 },
  image_input_count: { known_sum: 0, known_count: 0 },
  image_output_count: { known_sum: 0, known_count: 0 },
  reasoning_output_tokens: { known_sum: 0, known_count: 0 },
  image_input_tokens: { known_sum: 0, known_count: 0 },
  image_output_tokens: { known_sum: 0, known_count: 0 },
  usage_fact_count: 1,
  usage_complete_count: 1,
  usage_partial_count: 0,
  usage_non_final_count: 0,
  token_usage_gap_count: 0,
  known_input_token_lower_bound: 120,
  known_token_lower_bound: 168,
});

const records = Array.from({ length: 52 }, (_, index) => ({
  identity: {
    request_id: `request-${index + 1}`,
    client_request_id: null,
  },
  api_key: apiKey,
  request: {
    operation: "GENERATION",
    downstream_protocol: "OPENAI",
    stream_mode: "NON_STREAMING",
  },
  requested_model: {
    namespace: "DIRECT",
    variant: "BASE",
    full_name: "gpt-4o",
    base_name: "gpt-4o",
    suffix: null,
  },
  logical_model: null,
  target: {
    provider,
    model,
    channel_api: {
      identity: {
        provider_id: provider.id,
        provider_version_id: provider.version_id,
        model_id: model.id,
        model_version_id: model.version_id,
        api: { channel_type: "OPENAI_COMPATIBLE", api_id: "chat_completions" },
        request_contract: "CHAT_COMPLETIONS",
        rules_version: 1,
      },
      selection_reason: "ONLY_LEGAL_API",
    },
  },
  outcome: {
    status: "SUCCESS",
    terminal_stage: "downstream_send",
    visibility: "body_started",
    error_code: null,
    error_http_status: null,
    upstream_http_status: 200,
    upstream_outcome: "SUCCEEDED",
    actual_response_mode: "NON_STREAMING",
    downstream_http_status: 200,
  },
  timing: {
    received_at: now - index * 60_000,
    completed_at: now - index * 60_000 + 850,
    total_duration_ms: 850,
    first_token_after_ms: 130,
  },
  usage: {
    fact_present: true,
    billability: "BILLABLE",
    completeness: "COMPLETE",
    finality: "FINAL",
    total_input_tokens: 120 + index,
    cache_read_input_tokens: 0,
    output_tokens: 48,
    observed_total_tokens: 168 + index,
    known_token_lower_bound: 168 + index,
    token_usage_gap: false,
  },
  cost: {
    status: "RATED",
    currency: "USD",
    amount_picos: 1000 + index,
    settled: true,
  },
}));

const recordDetail = {
  ...records[0],
  identity: { ...records[0].identity, client_ip: "127.0.0.1" },
  request: { ...records[0].request, method: "POST", route_id: "/v1/chat/completions" },
  upstream: {
    protocol: "OPENAI",
    outcome: "SUCCEEDED",
    request_target: { value: "https://provider.example.test/v1/chat/completions", truncated: false, original_bytes: 56 },
    http_status: 200,
  },
  timing: {
    ...records[0].timing,
    persisted_at: now + 900,
    upstream_request_sent_at: now - 3_000,
    upstream_request_sent_after_ms: 100,
    upstream_response_headers_after_ms: 180,
    upstream_first_body_chunk_after_ms: 210,
    first_response_body_after_ms: 220,
    first_token_after_ms: 200,
    max_upstream_response_idle_ms: 30,
  },
  evidence: { schema_version: 15 },
  usage_fact: {
    schema_version: 1,
    billability: "BILLABLE",
    completeness: "COMPLETE",
    finality: "FINAL",
    meters: {
      token_uncached_input: { quantity: 14_834, source: "PROVIDER_REPORTED" },
      token_cache_write: { quantity: 0, source: "DERIVED_EXACT" },
      token_cache_read: { quantity: 1_000, source: "PROVIDER_REPORTED" },
      token_output: { quantity: 1_102, source: "PROVIDER_REPORTED" },
      request_count: { quantity: 1, source: "DERIVED_EXACT" },
      image_input_count: null,
      image_output_count: null,
    },
    details: {
      reasoning_output_tokens: { quantity: 12, source: "PROVIDER_REPORTED" },
      image_input_tokens: { quantity: 0, source: "DERIVED_EXACT" },
      image_output_tokens: null,
    },
    derived: {
      total_input_tokens: 15_834,
      total_tokens: 16_936,
      known_token_lower_bound: 16_936,
      token_usage_gap: false,
    },
  },
};

const recordCostView = {
  request_id: "request-1",
  local: {
    created_at: now,
    fact: {
      schema_version: 2,
      engine_version: 2,
      billing_mode: "METERED",
      non_billable_reason: null,
      status: "RATED",
      context: null,
      calculated: { currency: "CNY", amount_picos: 2_500_000_000_000 },
      known_subtotal: null,
      selected_band: null,
      adjustment_math: null,
      lines: [{
        ordinal: 1,
        meter: "token.uncached_input",
        usage_quantity: 14_834,
        usage_source: "PROVIDER_REPORTED",
        price_profile: "STANDARD",
        band_ordinal: 0,
        band_min_total_input_tokens: 0,
        price_item_ordinal: 0,
        quoted_amount_picos: 1000,
        pricing_quantity: 1_000_000,
        charge_trigger: null,
        trigger_matched: null,
        adjustment_factor_ppm: 1_000_000,
        unadjusted_amount_picos: 2_500_000_000_000,
        currency: "CNY",
        amount_picos: 2_500_000_000_000,
      }],
      issues: [],
      input_fingerprint: "a".repeat(64),
    },
  },
  settlement: {
    request_record_id: 1,
    schema_version: 1,
    api_key_id: apiKey.id,
    credit_account_id: 50001,
    fx_rate_fact_id: 60001,
    status: "SETTLED",
    account_currency: "CNY",
    converted_amount_picos: 750_000_000_000,
    failure_reason: null,
    created_at: now + 1_000,
  },
  usd: {
    status: "AVAILABLE",
    fact: {
      schema_version: 1,
      request_record_id: 1,
      source: { coverage: "COMPLETE", currency_code: "CNY", amount_picos: "2500000000000", pricing_at: now, rating_fingerprint: "a".repeat(64), detail_sha256: "b".repeat(64) },
      fx: { source_currency_code: "CNY", ratio: { numerator: "1", denominator: "7" }, fact_id: 60001, observation_id: 60002, derivation: "DIRECT", provider: "ECB", published_at: now, observed_at: now, effective_at: now },
      usd_amount_picos: "1234567890123",
      capture_source: "REALTIME",
      created_at: now,
    },
    initial: null,
  },
};

const requestTransformSummary = {
  sequence: 3,
  scope: "TRANSFORM",
  stage: "transform",
  kind: "TRANSFORM_SEGMENT_SUMMARIZED",
  event_schema_version: 4,
  occurred_after_ms: 220,
  summary: "request transform summary",
  summary_truncated: false,
  summary_original_bytes: 25,
  detail: {
    segment: "REQUEST",
    total_fact_count: 3,
    internal_retained_count: 3,
    internal_dropped_count: 0,
    issue_group_retained_count: 1,
    omitted_fatal_issue_fact_count: 0,
    omitted_reject_issue_fact_count: 0,
    omitted_major_loss_issue_fact_count: 0,
    omitted_observation_degraded_issue_fact_count: 0,
    omitted_minor_loss_issue_fact_count: 0,
    passthrough_count: 0,
    lossless_count: 3,
    controlled_loss_minor_count: 0,
    controlled_loss_major_count: 0,
    explicit_reject_count: 0,
    fatal_error_count: 0,
    observation_degraded_count: 0,
    highest_outcome: "LOSSLESS",
  },
};

const recordDiagnostics = {
  diagnostics_schema_version: 4,
  request_id: "request-1",
  event_count: 7,
  has_truncation: true,
  transform_context: {
    downstream_protocol: "OPENAI",
    upstream_protocol: "ANTHROPIC",
    request_segment: { segment: "REQUEST", status: "OBSERVED" },
    response_segment: { segment: "NON_STREAM_RESPONSE", status: "OBSERVED" },
  },
  events: [
    {
      sequence: 2,
      scope: "REQUEST_PATCH",
      stage: "patch",
      kind: "PATCH_EVALUATED",
      event_schema_version: 4,
      occurred_after_ms: 180,
      summary: "request patch evaluated",
      summary_truncated: false,
      summary_original_bytes: 24,
      detail: {
        provider_id: provider.id,
        request_contract: "CHAT_COMPLETIONS",
        applicability: "APPLICABLE",
        model_id: 11,
        suffix: "ops",
        suffix_truncated: false,
        suffix_original_bytes: 3,
        executable: true,
        relevant_layer_count: 1,
        applied_count: 1,
        overridden_count: 0,
        conflict_count: 0,
        failure: null,
      },
    },
    {
      sequence: 1,
      scope: "CHANNEL_API",
      stage: "connect",
      kind: "CHANNEL_API_SELECTED",
      event_schema_version: 4,
      occurred_after_ms: 180,
      summary: "channel API selected",
      summary_truncated: false,
      summary_original_bytes: 15,
      detail: {
        identity: records[0].target.channel_api.identity,
        downstream_protocol: "OPENAI",
        reason: "ONLY_LEGAL_API",
        total_count: 1,
        eligible_count: 1,
        protocol_match_count: 1,
      },
    },
    requestTransformSummary,
    { ...requestTransformSummary, detail: { ...requestTransformSummary.detail } },
    {
      sequence: 4,
      scope: "TRANSFORM",
      stage: "transform",
      kind: "TRANSFORM_ISSUE_GROUPED",
      event_schema_version: 4,
      occurred_after_ms: 220,
      summary: "request transform issue",
      summary_truncated: false,
      summary_original_bytes: 23,
      detail: {
        segment: "REQUEST",
        phase: "REQUEST_ENCODE",
        semantic_unit: "TOOL_DEFINITIONS",
        outcome: "CONTROLLED_LOSS_MAJOR",
        action: "DROP",
        reason_code: "UNSUPPORTED_TOOL_DEFINITIONS",
        occurrence_count: 1,
        first_internal_sequence: 1,
        failure_origin: null,
      },
    },
    {
      sequence: 5,
      scope: "TRANSFORM",
      stage: "upstream_response",
      kind: "TRANSFORM_SEGMENT_SUMMARIZED",
      event_schema_version: 4,
      occurred_after_ms: 300,
      summary: "response transform summary",
      summary_truncated: false,
      summary_original_bytes: 26,
      detail: {
        ...requestTransformSummary.detail,
        segment: "NON_STREAM_RESPONSE",
      },
    },
    {
      sequence: 6,
      scope: "EVIDENCE",
      stage: "downstream_send",
      kind: "COLLECTION_TRUNCATED",
      event_schema_version: 4,
      occurred_after_ms: 320,
      summary: "evidence collection truncated",
      summary_truncated: false,
      summary_original_bytes: 30,
      detail: {
        limit: 128,
        observed: 140,
        recorded: 128,
        omitted: 12,
        omitted_applied: 0,
        omitted_overridden: 0,
        omitted_conflict: 12,
      },
    },
  ],
};

const payloadBody = JSON.stringify({
  fixture: "payload",
  request: true,
  items: Array.from({ length: 800 }, (_, index) => ({
    index,
    value: `payload-value-${index}`,
  })),
});
const upstreamSseBody = [
  ": retained comment\n\n",
  "event: delta\nid: 1\ndata: {\"token\":\"hello\"}\n\n",
  "data: plain-no-event-id\n\n",
  "event: done\ndata: [DONE]\n\n",
  `event: long\nid: long-1\ndata: ${"x".repeat(900)}\n\n`,
  ...Array.from({ length: 205 }, (_, index) => `event: batch\ndata: batch-${index}\n\n`),
  "tail: unterminated",
].join("");
const downstreamSseBody = [
  "event: downstream\nid: d-1\ndata: downstream-ready\n\n",
  "data: downstream-plain\n\n",
].join("");

const recordArtifacts = {
  artifact_schema_version: 4,
  request_id: "request-1",
  actual_response_mode: "STREAMING",
  downstream_http_status: 200,
  artifacts: [
    ["DOWNSTREAM_REQUEST", "JSON"],
    ["UPSTREAM_REQUEST", "JSON"],
    ["UPSTREAM_RESPONSE", "TEXT"],
    ["DOWNSTREAM_RESPONSE", "TEXT"],
  ].map(([artifact_kind, content_type], index) => ({
    artifact_kind,
    capture_outcome: "COMPLETE",
    partial_reason: null,
    failure_code: null,
    body_representation: "EXACT_APPLICATION_BODY_V1",
    storage_format: "GZIP_V1",
    content_type,
    content_encoding: "IDENTITY",
    original_size_bytes:
      artifact_kind === "DOWNSTREAM_REQUEST"
        ? Buffer.byteLength(payloadBody)
        : artifact_kind === "UPSTREAM_RESPONSE"
          ? Buffer.byteLength(upstreamSseBody)
          : artifact_kind === "DOWNSTREAM_RESPONSE"
            ? Buffer.byteLength(downstreamSseBody)
        : 64 + index,
    stored_size_bytes: 80 + index,
    content_sha256: String.fromCharCode(97 + index).repeat(64),
    object_sha256: "b".repeat(64),
    storage_backend: "LOCAL",
    object_state: "PRESENT",
    captured_at: now,
    object_state_updated_at: now,
    last_verified_at: now,
  })),
};

const rateCards = Array.from({ length: 48 }, (_, index) => ({
  id: index + 1,
  name_key: `ops-card-${index + 1}`,
  name: `Operational rate card ${index + 1}`,
  description: "Browser scroll contract fixture",
  model_kind: "CHAT",
  currency_code: index % 2 === 0 ? "USD" : "CNY",
  state: "ACTIVE",
  revision: 1,
  created_at: now - index * 86_400_000,
  updated_at: now - index * 86_400_000,
  binding_count: index % 5,
  current_version: {
    id: 10_000 + index,
    version_no: 1,
    phase: "CURRENT",
    effective_from: now - index * 86_400_000,
    pricing_schema_version: 1,
    payload_hash: `hash-${index + 1}`,
    cancelled_at: null,
    cancellation_reason: null,
    created_at: now - index * 86_400_000,
  },
  next_future_version: null,
  warnings: [],
}));

const providers = Array.from({ length: 44 }, (_, index) => ({
  id: index + 1,
  provider_key: `provider-${index + 1}`,
  name: `Provider ${index + 1}`,
  is_enabled: true,
  channel_type: "OPENAI_COMPATIBLE",
  balance_query_available: false,
}));
const providerDetails = providers.map((provider, index) => ({
  provider: {
    ...provider,
    current_version_id: 30_000 + index,
    revision: 1,
    balance_query_config: null,
    deleted_at: null,
    created_at: now,
    updated_at: now,
    credential_selection_mode: "QUEUE",
    config_structure_version: 2,
    channel_config: {
      channel_type: "OPENAI_COMPATIBLE",
      config: { base_url: "https://provider.example.test/v1", use_proxy: false, generation_api_policy: { default_api: "chat_completions", disabled_apis: [] } },
    },
  },
  models: [],
  provider_credentials: [],
  request_patch_variants: [],
}));

const currentChannelIdentity = { ...records[1].target.channel_api.identity, rules_version: 2, api: { channel_type: "DEEPSEEK", api_id: "responses" }, request_contract: "RESPONSES" };
const currentFrozenPolicy = { schema_version: 1, provider_id: provider.id, provider_version_id: provider.version_id, channel_type: "DEEPSEEK", rules_version: 2, policy: { default_api: "responses", disabled_apis: ["chat_completions"] } };
const currentSelection = { policy: currentFrozenPolicy, model_id: model.id, model_version_id: model.version_id, downstream_protocol: "OPENAI", selected_api: "responses", selection_reason: "INSTANCE_DEFAULT", candidates: [
  { api_id: "chat_completions", disposition: { eligibility: "EXCLUDED", reason: "DISABLED" } },
  { api_id: "responses", disposition: { eligibility: "ELIGIBLE", loss: "LOSSLESS" } },
  { api_id: "messages", disposition: { eligibility: "EXCLUDED", reason: "SEMANTIC_REJECTED" } },
] };
const currentRecordDetail = { ...recordDetail, identity: records[1].identity, evidence: { schema_version: 16 }, target: { ...recordDetail.target, channel_api: { identity: currentChannelIdentity, selection_reason: "INSTANCE_DEFAULT", generation_api_policy: currentFrozenPolicy, generation_selection: currentSelection, provider_credential: null, request_patch: null, actual_upstream_method: "POST", actual_upstream_url: "https://provider.example.test/responses" } } };
const currentRecordDiagnostics = { diagnostics_schema_version: 4, request_id: "request-2", event_count: 1, has_truncation: false, transform_context: { downstream_protocol: "OPENAI", upstream_protocol: "RESPONSES", request_segment: { segment: "REQUEST", status: "OBSERVED" }, response_segment: { segment: "NON_STREAM_RESPONSE", status: "OBSERVED" } }, events: [{ sequence: 1, scope: "CHANNEL_API", stage: "connect", kind: "CHANNEL_API_SELECTED", event_schema_version: 5, occurred_after_ms: 100, summary: "frozen instance default selected", summary_truncated: false, summary_original_bytes: 32, detail: { identity: currentChannelIdentity, downstream_protocol: "OPENAI", reason: "INSTANCE_DEFAULT", total_count: 3, eligible_count: 1, protocol_match_count: 0, generation_selection: currentSelection } }] };

const providerWrites = [];
const providerPreviews = [];
const channelDefinitions = ["OPENAI", "ANTHROPIC", "GEMINI", "DEEPSEEK", "CLINEPASS", "VERTEX_AI", "OPENAI_COMPATIBLE", "RESPONSES_COMPATIBLE", "ANTHROPIC_COMPATIBLE", "GEMINI_COMPATIBLE"].map((channel_type) => {
  const compatible = channel_type.endsWith("_COMPATIBLE");
  const vertex = channel_type === "VERTEX_AI";
  const ids = channel_type === "OPENAI" ? ["responses", "chat_completions"]
    : channel_type === "DEEPSEEK" ? ["chat_completions", "responses", "messages"]
    : channel_type === "CLINEPASS" || channel_type === "OPENAI_COMPATIBLE" ? ["chat_completions"]
    : channel_type.startsWith("ANTHROPIC") ? ["messages"]
    : channel_type.startsWith("GEMINI") || vertex ? ["generate_content"] : ["responses"];
  return { config_structure_version: 2, rules_version: 2, channel_type,
    credential_form: vertex ? "VERTEX_SERVICE_ACCOUNT" : "API_KEY",
    config_shape: vertex ? "VERTEX_DEPLOYMENT" : compatible ? "COMPATIBLE_API_ROOT" : "KNOWN_API_ROOT",
    default_base_url: compatible || vertex ? null : "https://provider.example.test/v1", allows_base_url_override: !vertex,
    apis: ids.map((id, index) => ({ id, request_contract: id === "generate_content" ? "GEMINI_GENERATE_CONTENT" : id.toUpperCase(), operation: "GENERATION", supports_streaming: true, is_default_generation: index === 0, auth: "BEARER_API_KEY", endpoint: `/${id}`, constraint_policy: channel_type, response_adapter: id.toUpperCase() })),
  };
});

const channelSummary = (providerId) => ({
  provider_id: providerId,
  channel_type: "OPENAI_COMPATIBLE",
  provider_enabled: true,
  model_enabled: true,
  direct_access_enabled: true,
  model_kind: "CHAT",
  operation: "GENERATION",
  executable: true,
  failure: null,
  candidate_apis: [{
    api_id: "chat_completions",
    request_contract: "CHAT_COMPLETIONS",
    supports_streaming: true,
  }],
});
const models = Array.from({ length: 44 }, (_, index) => ({
  id: 10_000 + index,
  provider_id: providers[index % providers.length].id,
  provider_key: providers[index % providers.length].provider_key,
  provider_name: providers[index % providers.length].name,
  current_version_id: 11_000 + index,
  revision: 1,
  public_name: `Model ${index + 1}`,
  upstream_model_name: `upstream-model-${index + 1}`,
  model_kind: "CHAT",
  billing_mode: "FREE",
  billing_readiness: "FREE",
  channel: channelSummary(providers[index % providers.length].id),
  rate_card: null,
  is_enabled: true,
  direct_access_enabled: true,
}));

const providerEditModels = models.map((item, index) => ({
  model: {
    id: item.id,
    provider_id: item.provider_id,
    current_version_id: item.current_version_id,
    revision: 1,
    public_name: item.public_name,
    upstream_model_name: item.upstream_model_name,
    model_kind: item.model_kind,
    billing_mode: item.billing_mode,
    deleted_at: null,
    is_enabled: true,
    direct_access_enabled: true,
    created_at: now,
    updated_at: now,
  },
  billing_readiness: "FREE",
  channel: item.channel,
  rate_card: null,
  request_patch_variants: [],
  index,
}));

providerDetails[0].models = providerEditModels;
providerDetails[0].provider_credentials = Array.from({ length: 3 }, (_, index) => ({
  id: 70_000 + index,
  provider_id: 1,
  credential_form: "API_KEY",
  description: index === 0 ? "Primary production credential" : `Credential ${index + 1}`,
  key_prefix: "sk-browser",
  key_last4: String(1200 + index),
  is_enabled: index !== 2,
  created_at: now - index * 86_400_000,
  updated_at: now - index * 86_400_000,
}));

const runtimeItems = Array.from({ length: 44 }, (_, index) => ({
  provider_id: providers[index].id,
  provider_key: providers[index].provider_key,
  provider_name: providers[index].name,
  provider_is_enabled: true,
  channel_api: { channel_type: "OPENAI_COMPATIBLE", api_id: "chat_completions" },
  channel_api_root: "https://provider.example.test/v1",
  channel_use_proxy: false,
  enabled_model_count: 3,
  enabled_provider_credential_count: 1,
  runtime_level: index % 9 === 0 ? "degraded" : "healthy",
  runtime_state_backend_degraded: false,
  runtime_state_backend_error: null,
  request_count: 100 + index,
  success_count: 90 + index,
  error_count: 10,
  usage: usageAggregate(),
  success_rate: 0.9,
  avg_time_to_first_response_body_ms: 120,
  time_to_first_response_body_sample_count: 1,
  avg_ttft_ms: 180,
  ttft_sample_count: 1,
  avg_total_latency_ms: 820,
  total_latency_sample_count: 1,
  last_request_at: now - index * 60_000,
  last_success_at: now - index * 60_000,
  last_error_at: now - index * 60_000,
  last_error_summary: index % 9 === 0 ? "fixture upstream timeout" : null,
  status_code_breakdown: [{ status_code: 200, count: 90 + index }],
  transform_diagnostics: {
    provider_id: providers[index].id,
    channel_api: { channel_type: "OPENAI_COMPATIBLE", api_id: "chat_completions" },
    scope_request_count: 100 + index,
    classified_request_count: 100 + index,
    not_reached_request_count: 0,
    attention_request_count: 0,
    highest_attention_outcome: null,
    highest_attention_request_count: 0,
  },
}));

const runtimeBackendStatus = {
  catalog_cache_backend: "memory",
  catalog_cache_configured_backend: "memory",
  catalog_cache_effective_backend: "memory",
  catalog_cache_fallback_reason: null,
  runtime_configured_backend: "memory",
  runtime_effective_backend: "memory",
  runtime_degraded: false,
  fallback_reason: null,
  last_error: null,
  last_checked_at: now,
};

const taskIds = [
  "request_evidence_persistence",
  "request_evidence_post_commit",
  "request_artifact_writer",
  "request_artifact_reconciler",
  "catalog_memory_cache_cleanup",
  "api_key_governance_reconciliation",
  "metrics_reconciliation",
  "cost_analysis_reconciliation",
  "fx_rate_refresh",
  "credit_replenishment",
  "credit_runtime_reconciliation",
  "manager_session_cleanup",
];
const taskSupervision = {
  evaluated_at: now,
  summary: { total: taskIds.length, disabled: 0, running: taskIds.length, degraded: 0, failed: 0, stopping: 0, stopped: 0 },
  tasks: taskIds.map((task_id, index) => ({
    task_id,
    policy: index < 4 ? "CRITICAL" : "DEGRADABLE",
    state: "RUNNING",
    started_at: now - 3_600_000,
    last_success_at: now - 60_000,
    last_failure_at: null,
    failure_category: null,
  })),
};

const fxCurrencies = ["CNY", "EUR", "JPY", "GBP"];
const fxFacts = Array.from({ length: 44 }, (_, index) => ({
  id: 70_000 + index,
  observation_id: 7_000 + Math.floor(index / 4),
  observation_kind: "AUTOMATIC",
  source: "ecb",
  base_currency: "USD",
  quote_currency: fxCurrencies[index % fxCurrencies.length],
  rate_numerator: String((index % fxCurrencies.length + 1) * 700_000 + index),
  rate_denominator: "100000",
  derivation: "DIRECT",
  parent_fact_ids: [],
  provider_date: "2026-09-15",
  published_at: now - index * 60_000,
  observed_at: now - index * 60_000,
  effective_at: now - index * 60_000,
  manual_reason: null,
}));
const fxCurrentRates = {
  as_of: now,
  pairs: fxCurrencies.map((currency) => {
    const history = fxFacts
      .filter((fact) => fact.quote_currency === currency)
      .slice(0, 5)
      .map((fact) => ({
        fact_id: fact.id,
        observation_id: fact.observation_id,
        source: fact.source,
        observation_kind: fact.observation_kind,
        source_base_currency: fact.base_currency,
        source_quote_currency: fact.quote_currency,
        rate_numerator: fact.rate_numerator,
        rate_denominator: fact.rate_denominator,
        inverted: false,
        derivation: fact.derivation,
        parent_fact_ids: fact.parent_fact_ids,
        provider_date: fact.provider_date,
        published_at: fact.published_at,
        observed_at: fact.observed_at,
        effective_at: fact.effective_at,
        manual_reason: fact.manual_reason,
      }));
    return {
      base_currency: "USD",
      quote_currency: currency,
      status: history.length ? "AVAILABLE" : "MISSING",
      current: history[0] ?? null,
      history,
    };
  }),
};
let usdBackfillRun = {
  run_id: "smoke-usd-backfill",
  status: "COMPLETED",
  scan_upper_created_at: now,
  scan_upper_request_record_id: 44,
  cursor_created_at: now,
  cursor_request_record_id: 44,
  scanned_count: 44,
  succeeded_count: 39,
  skipped_count: 5,
  failed_count: 0,
  started_at: now - 10_000,
  finished_at: now - 1_000,
  error_code: null,
  updated_at: now - 1_000,
};

const rateCardDetail = {
  ...rateCards[0],
  versions: [{
    ...rateCards[0].current_version,
    pricing: {
      standard: {
        base: {
          min_total_input_tokens: 0,
          items: [
            { meter: "token.uncached_input", amount_picos: 1000, pricing_quantity: 1_000_000, charge_trigger: null },
            { meter: "token.cache_write", amount_picos: 1000, pricing_quantity: 1_000_000, charge_trigger: null },
            { meter: "token.cache_read", amount_picos: 1000, pricing_quantity: 1_000_000, charge_trigger: null },
            { meter: "token.output", amount_picos: 1000, pricing_quantity: 1_000_000, charge_trigger: null },
            { meter: "request.count", amount_picos: 1000, pricing_quantity: 1, charge_trigger: "UPSTREAM_SUCCESS" },
          ],
        },
        tiers: [],
      },
      scheduled: null,
    },
  }],
  bindings: [],
};
const rateCardDetailWithLifecycle = {
  ...rateCardDetail,
  id: 2,
  name: "Operational rate card 2",
  versions: [
    { ...rateCardDetail.versions[0], id: 20_001, version_no: 1, phase: "HISTORICAL", effective_from: now - 172_800_000 },
    { ...rateCardDetail.versions[0], id: 20_002, version_no: 2, phase: "CURRENT", effective_from: now - 86_400_000 },
    { ...rateCardDetail.versions[0], id: 20_003, version_no: 3, phase: "FUTURE", effective_from: now + 86_400_000 },
  ],
};
const rateCardDetailWithoutVersion = {
  ...rateCardDetail,
  id: 3,
  name: "Operational rate card 3",
  current_version: null,
  next_future_version: null,
  versions: [],
};

const dashboardResponse = {
  overview: {
    provider_count: providers.length,
    enabled_provider_count: providers.length,
    model_count: models.length,
    enabled_model_count: models.length,
    provider_credential_count: providers.length,
    enabled_provider_credential_count: providers.length,
    api_key_count: 44,
    enabled_api_key_count: 44,
  },
  today: {
    request_count: runtimeItems.length,
    success_count: runtimeItems.length,
    error_count: 0,
    success_rate: 1,
    usage: usageAggregate(),
    avg_time_to_first_response_body_ms: 120,
    time_to_first_response_body_sample_count: 1,
    avg_ttft_ms: 180,
    ttft_sample_count: 1,
    avg_total_latency_ms: 820,
    total_latency_sample_count: 1,
    active_provider_count: providers.length,
    active_model_count: models.length,
    active_api_key_count: 44,
  },
  runtime: {
    window: "1h",
    generated_at: now,
    total_provider_count: providers.length,
    enabled_provider_count: providers.length,
    total_channel_api_count: providers.length,
    enabled_channel_api_count: providers.length,
    healthy_count: providers.length - 5,
    degraded_count: 5,
    no_traffic_count: 0,
  },
  runtime_state_backend: runtimeBackendStatus,
  task_supervision: taskSupervision,
  operational_signals: { degraded_providers: [], top_error_providers: [] },
  top_providers: [],
  top_models: [],
  transform_diagnostics: {
    window: "1h",
    window_start: now - 3_600_000,
    window_end: now,
    scope_request_count: runtimeItems.length,
    classified_request_count: runtimeItems.length,
    not_reached_request_count: 0,
    attention_request_count: 0,
    outcomes: [],
    top_issues: [],
  },
};

const periodSummaryResponse = {
  scope: {
    range: { start_time: now - 86_400_000, end_time: now },
    timezone: "Asia/Shanghai",
    filters: {},
  },
  interval: "HOUR",
  scan_count: 44,
  freshness: { projection_mode: "READY", projection_health: "HEALTHY" },
  totals: {
    request_count: 44,
    token_count: 7_392,
    token_known_request_count: 44,
    original_costs: [
      { currency_code: "CNY", amount_picos: "987654321012", request_count: 40 },
      { currency_code: "EUR", amount_picos: "2500000000000", request_count: 4 },
    ],
    usage_meters: [],
    usage_details: [],
  },
  trend: [
    {
      bucket: { bucket_start_ms: now - 3_600_000, bucket_end_ms: now },
      request_count: 44,
      token_count: 7_392,
      token_known_request_count: 44,
      original_costs: [
        { currency_code: "CNY", amount_picos: "987654321012", request_count: 40 },
        { currency_code: "EUR", amount_picos: "2500000000000", request_count: 4 },
      ],
    },
  ],
  top: {
    cost: [{ provider_id: 1, provider_name: "Provider 1", model_id: models[0].id, model_name: models[0].public_name, value: { metric: "COST", original_costs: [
      { currency_code: "CNY", amount_picos: "987654321012", request_count: 40 },
      { currency_code: "EUR", amount_picos: "2500000000000", request_count: 4 },
    ] } }],
    requests: [{ provider_id: 1, provider_name: "Provider 1", model_id: models[0].id, model_name: models[0].public_name, value: { metric: "REQUESTS", request_count: 44 } }],
    tokens: [{ provider_id: 1, provider_name: "Provider 1", model_id: models[0].id, model_name: models[0].public_name, value: { metric: "TOKENS", token_count: 7_392, request_count: 44 } }],
  },
};

const logicalModels = Array.from({ length: 44 }, (_, index) => {
  const target = models[index];
  const provider = providers[index % providers.length];
  return {
    logical_model: {
      id: 30_000 + index,
      current_version_id: 31_000 + index,
      public_name: `Logical Model ${index + 1}`,
      description: null,
      model_kind: "CHAT",
      target_model_id: target.id,
      is_enabled: true,
      revision: 1,
      deleted_at: null,
      created_at: now,
      updated_at: now,
    },
    target: {
      id: target.id,
      provider_id: provider.id,
      public_name: target.public_name,
      upstream_model_name: target.upstream_model_name,
      model_kind: "CHAT",
      is_enabled: true,
      provider: {
        id: provider.id,
        provider_key: provider.provider_key,
        name: provider.name,
        is_enabled: true,
      },
    },
  };
});

const creditAccount = (id) => ({
  id,
  currency_code: "USD",
  status: "OPEN",
  revision: 1,
  balance_revision: 1,
  available_amount_micros: 1_000_000,
  available_sub_micro_nonzero: false,
  consumed_amount_micros: 0,
  consumed_sub_micro_nonzero: false,
  is_negative: false,
  unknown_exposure_count: 0,
  in_flight_count: 0,
  replenishment_plan_revision: null,
  next_replenishment_at: null,
});
const apiKeys = Array.from({ length: 44 }, (_, index) => ({
  id: 40_000 + index,
  current_version_id: 41_000 + index,
  credential_id: 42_000 + index,
  revision: 1,
  can_reveal: false,
  key_prefix: "cyder-ab",
  key_last4: String(1000 + index).slice(-4),
  name: `API key ${index + 1}`,
  description: "Browser list fixture",
  default_action: "ALLOW",
  is_enabled: true,
  expires_at: null,
  rate_limit_rpm: 60,
  max_concurrent_requests: 4,
  quota_daily_requests: null,
  quota_daily_tokens: null,
  quota_monthly_tokens: null,
  credit_account: creditAccount(50_000 + index),
  created_at: now,
  updated_at: now,
}));
const apiKeyRuntimes = apiKeys.map((key) => ({
  api_key_id: key.id,
  current_concurrency: 0,
  current_minute_bucket: null,
  current_minute_request_count: 0,
  day_bucket: null,
  daily_request_count: 0,
  daily_known_token_lower_bound: 0,
  daily_token_usage_gap_count: 0,
  month_bucket: null,
  monthly_known_token_lower_bound: 0,
  monthly_token_usage_gap_count: 0,
}));
const apiKeyConsumption = {
  range: { start_time: now - 6 * 86_400_000, end_time: now },
  effective_timezone: "Asia/Shanghai",
  interval: "DAY",
  items: apiKeys.map((key, index) => ({
    api_key_id: key.id,
    credit_account_id: key.credit_account.id,
    currency_code: key.credit_account.currency_code,
    amount_picos: index === 0 ? "1234567890123" : String((index + 1) * 1_000_000_000_000),
    debit_request_count: index + 1,
    settlement_states: {
      settled_request_count: index + 1,
      zero_settled_request_count: 0,
      partially_settled_request_count: index === 0 ? 1 : 0,
      unsettled_request_count: index === 0 ? 1 : 0,
      unavailable_request_count: 0,
    },
    trend: [
      {
        bucket: {
          bucket_start_ms: now - 86_400_000,
          bucket_end_ms: now,
          local_start: "Sep 14",
          local_end: "Sep 15",
          utc_offset_seconds: 28_800,
          partial_start: false,
          partial_end: true,
        },
        amount_picos: index === 0 ? "1234567890123" : String((index + 1) * 1_000_000_000_000),
        debit_request_count: index + 1,
        settlement_states: {
          settled_request_count: index + 1,
          zero_settled_request_count: 0,
          partially_settled_request_count: index === 0 ? 1 : 0,
          unsettled_request_count: index === 0 ? 1 : 0,
          unavailable_request_count: 0,
        },
      },
    ],
  })),
};

const pricingAdjustments = Array.from({ length: 44 }, (_, index) => ({
  id: 60_000 + index,
  model_id: models[index].id,
  model_public_name: models[index].public_name,
  name: `Adjustment ${index + 1}`,
  description: null,
  factor_ppm: 1_000_000 + index,
  starts_at: now - 86_400_000,
  ends_at: now + 86_400_000,
  stopped_at: null,
  created_at: now,
  phase: "CURRENT",
  can_stop: true,
  can_delete: false,
}));

let rateCardMode = "ready";
const rateCardQueries = [];
let periodSummaryAttempts = 0;
let projectionStatusChecks = 0;
let projectionMode = "REBUILD_FAILED";
let projectionReadyAt = null;
let projectionRebuildRequests = 0;
const mime = new Map([
  [".html", "text/html; charset=utf-8"],
  [".js", "text/javascript; charset=utf-8"],
  [".css", "text/css; charset=utf-8"],
  [".json", "application/json; charset=utf-8"],
  [".svg", "image/svg+xml"],
  [".woff2", "font/woff2"],
]);

function json(res, status, data) {
  res.writeHead(status, {
    "content-type": "application/json; charset=utf-8",
    "cache-control": "no-store",
  });
  res.end(JSON.stringify(status < 400 ? { code: 0, data } : data));
}

function rateCardListResponse() {
  if (rateCardMode === "empty") {
    return { page: 1, page_size: 20, total: 0, items: [] };
  }
  return { page: 1, page_size: 20, total: rateCards.length, items: rateCards.slice(0, 20) };
}

function currentProjectionMode() {
  if (projectionReadyAt !== null && Date.now() >= projectionReadyAt) {
    projectionMode = "READY";
    projectionReadyAt = null;
  }
  return projectionMode;
}

const server = createServer(async (req, res) => {
  const url = new URL(req.url ?? "/", "http://127.0.0.1");
  const path = url.pathname;

  if (path === "/__smoke/mode") {
    rateCardMode = url.searchParams.get("value") || "ready";
    return json(res, 200, { mode: rateCardMode });
  }
  if (path === "/ai/manager/api/auth/bootstrap/status") {
    return json(res, 200, { state: "ready" });
  }
  if (path === "/ai/manager/api/auth/login/password") {
    return json(res, 200, {
      state: "totp_required",
      login_challenge: "table-scroll-login-challenge",
      expires_in: 300,
    });
  }
  if (path === "/ai/manager/api/auth/login/totp") {
    return json(res, 200, {
      access_token: "table-scroll-browser-totp",
      totp_state: "enabled",
      reauth: {
        scope: "secret_governance",
        method: "totp",
        verified_until: Math.floor(Date.now() / 1_000) + 3_600,
      },
    });
  }
  if (path === "/ai/manager/api/auth/access") {
    if (req.headers.referer?.endsWith("/ai/manager/ui/login")) {
      return json(res, 401, { code: 1431, msg: "fixture login has no session" });
    }
    return json(res, 200, {
      access_token: "table-scroll-browser",
      totp_state: "disabled",
      reauth: {
        scope: "secret_governance",
        method: "password",
        verified_until: Math.floor(Date.now() / 1_000) + 3_600,
      },
    });
  }
  if (path === "/ai/manager/api/rate-card/list") {
    rateCardQueries.push(url.searchParams.toString());
    if (rateCardMode === "delay") {
      return setTimeout(() => json(res, 200, rateCardListResponse()), 900);
    }
    if (rateCardMode === "error") return json(res, 503, { message: "fixture rate card failure" });
    return json(res, 200, rateCardListResponse());
  }
  if (path === "/ai/manager/api/rate-card/1") return json(res, 200, rateCardDetail);
  if (path === "/ai/manager/api/rate-card/2") return json(res, 200, rateCardDetailWithLifecycle);
  if (path === "/ai/manager/api/rate-card/3") return json(res, 200, rateCardDetailWithoutVersion);
  if (path === "/ai/manager/api/provider/summary/list") return json(res, 200, providers);
  if (path === "/ai/manager/api/provider/channel-definitions") return json(res, 200, channelDefinitions);
  if (path === "/__smoke/provider-writes") return json(res, 200, providerWrites);
  if (path === "/ai/manager/api/provider/1" && req.method === "PUT") {
    const chunks = [];
    for await (const chunk of req) chunks.push(chunk);
    const payload = JSON.parse(Buffer.concat(chunks).toString());
    providerWrites.push(payload);
    Object.assign(providerDetails[0].provider, payload, { revision: providerDetails[0].provider.revision + 1 });
    return json(res, 200, providerDetails[0].provider);
  }
  if (path === "/ai/manager/api/provider/1/channel-switch/preview") {
    const chunks = [];
    for await (const chunk of req) chunks.push(chunk);
    const { target_channel_config } = JSON.parse(Buffer.concat(chunks).toString());
    providerPreviews.push(target_channel_config);
    const config = structuredClone(target_channel_config);
    config.config.generation_api_policy = { default_api: "chat_completions", disabled_apis: [] };
    return json(res, 200, {
      provider_id: 1, current_channel_type: "OPENAI_COMPATIBLE", target_channel_type: config.channel_type,
      proposed_config: config, generation_policy_switch: { policy: config.config.generation_api_policy, cleared_apis: [], default_reset: false, issues: [] },
      cleared_fields: [], expected_credential_form: "API_KEY", incompatible_credential_ids: [], models: [], patches: [],
    });
  }
  if (path === "/ai/manager/api/provider/detail/list") return json(res, 200, providerDetails);
  if (path === "/ai/manager/api/provider/1/detail") return json(res, 200, providerDetails[0]);
  if (path === "/ai/manager/api/provider/1/credentials/70000/reveal") {
    return json(res, 200, {
      ...providerDetails[0].provider_credentials[0],
      api_key: revealedProviderKey,
    });
  }
  if (path === "/ai/manager/api/provider/runtime/snapshot") {
    return json(res, 200, {
      items: runtimeItems,
      summary: {
        window: "1h",
        generated_at: now,
        total_provider_count: providers.length,
        enabled_provider_count: providers.length,
        total_channel_api_count: providers.length,
        enabled_channel_api_count: providers.length,
        healthy_count: providers.length - 5,
        degraded_count: 5,
        no_traffic_count: 0,
        runtime_state_backend: runtimeBackendStatus,
      },
    });
  }
  if (path === "/ai/manager/api/model/summary/list") return json(res, 200, models);
  if (path === "/ai/manager/api/logical_model/list") return json(res, 200, logicalModels);
  if (path === "/ai/manager/api/api_key/list") return json(res, 200, apiKeys);
  if (path === "/ai/manager/api/api_key/runtime/list") return json(res, 200, apiKeyRuntimes);
  if (path === "/ai/manager/api/credit-accounts/consumption/query") return json(res, 200, apiKeyConsumption);
  const apiKeyDetailMatch = /^\/ai\/manager\/api\/api_key\/(\d+)$/.exec(path);
  if (apiKeyDetailMatch) {
    const key = apiKeys.find((item) => item.id === Number(apiKeyDetailMatch[1]));
    return json(res, 200, key ? { ...key, acl_rules: [] } : {});
  }
  const apiKeyAccountMatch = /^\/ai\/manager\/api\/credit-accounts\/(\d+)$/.exec(path);
  if (apiKeyAccountMatch) {
    const key = apiKeys.find((item) => item.credit_account.id === Number(apiKeyAccountMatch[1]));
    return json(res, 200, key ? {
      ...key.credit_account,
      api_key_id: key.id,
      replenishment_timezone: "Asia/Shanghai",
      replenishment_plan: null,
      created_at: now,
      updated_at: now,
      closed_at: null,
    } : {});
  }
  if (/^\/ai\/manager\/api\/credit-accounts\/\d+\/transactions$/.test(path)) {
    return json(res, 200, { items: [], next_cursor_created_at: null, next_cursor_id: null });
  }
  if (path === "/ai/manager/api/system/dashboard") return json(res, 200, dashboardResponse);
  if (path === "/ai/manager/api/system/usage_stats") {
    return json(res, 200, [{
      time: now - 3_600_000,
      data: runtimeItems.slice(0, 12).map((item, index) => ({
        provider_id: item.provider_id,
        model_id: models[index].id,
        api_key_id: apiKeys[index].id,
        provider_key: item.provider_key,
        public_name: models[index].public_name,
        upstream_model_name: models[index].upstream_model_name,
        api_key_name: apiKeys[index].name,
        group_key: `provider-${index + 1}`,
        group_label: item.provider_name,
        group_detail: models[index].public_name,
        usage: usageAggregate(),
        request_count: item.request_count,
        success_count: item.success_count,
        error_count: item.error_count,
        success_rate: item.success_rate,
        avg_time_to_first_response_body_ms: item.avg_time_to_first_response_body_ms,
        time_to_first_response_body_sample_count: item.time_to_first_response_body_sample_count,
        avg_ttft_ms: item.avg_ttft_ms,
        ttft_sample_count: item.ttft_sample_count,
        avg_total_latency_ms: item.avg_total_latency_ms,
        total_latency_sample_count: item.total_latency_sample_count,
        is_other: false,
      })),
    }]);
  }
  if (path === "/ai/manager/api/fx-rates/status") {
    return json(res, 200, {
      health: "HEALTHY",
      stale_after_ms: 86_400_000,
      stale_age_ms: 60_000,
      latest_fact_id: fxFacts[0].id,
      latest_observation_id: fxFacts[0].observation_id,
      latest_source: "ecb",
      source_state: {
        automatic_enabled: true,
        revision: 1,
        last_attempt_at: now,
        last_success_at: now,
        last_error_code: null,
        updated_at: now,
      },
    });
  }
  if (path === "/ai/manager/api/fx-rates/current") return json(res, 200, fxCurrentRates);
  if (path === "/ai/manager/api/fx-rates/facts") {
    return json(res, 200, {
      items: fxFacts,
      next_cursor_observed_at: null,
      next_cursor_id: null,
    });
  }
  if (path === "/ai/manager/api/cost-analysis/usd-backfill" && req.method === "GET") {
    return json(res, 200, usdBackfillRun);
  }
  if (path === "/ai/manager/api/cost-analysis/usd-backfill" && req.method === "POST") {
    usdBackfillRun = {
      ...usdBackfillRun,
      status: "RUNNING",
      finished_at: null,
      updated_at: now,
    };
    return json(res, 200, usdBackfillRun);
  }
  if (path === "/ai/manager/api/cost-analysis/query") {
    return json(res, 200, {
      money: { known_cost_micros: 1000 },
      trend: [],
      usage_meters: [],
      usage_details: [],
      top: [],
    });
  }
  if (path === "/ai/manager/api/cost-analysis/rebuild" && req.method === "POST") {
    projectionRebuildRequests += 1;
    projectionMode = "REBUILDING";
    projectionReadyAt = Date.now() + 2_500;
    return json(res, 200, { outcome: "STARTED", projection_epoch: 2 });
  }
  if (path === "/ai/manager/api/cost-analysis/status") {
    projectionStatusChecks += 1;
    const mode = currentProjectionMode();
    return json(res, 200, {
      mode,
      health: mode === "READY" ? "HEALTHY" : "DEGRADED",
      active_epoch: 2,
      freshness: {
        source_watermark_at: null,
        projected_watermark_at: null,
        freshness_lag_ms: 0,
        generated_at: now,
      },
      last_success_at: null,
      last_reconciliation_at: null,
      last_rebuild_started_at: projectionRebuildRequests > 0 ? now : null,
      last_rebuild_completed_at: mode === "READY" ? now : null,
      last_observed_pending: 0,
      last_observed_scanned: 0,
      last_observed_repaired: 0,
      last_observed_failed: 0,
      consecutive_failures: 0,
      last_safe_error_code: mode === "REBUILD_FAILED"
        ? "COST_ANALYSIS_PROJECTION_SCHEMA_UPGRADE_REQUIRED"
        : null,
    });
  }
  if (path === "/ai/manager/api/cost-analysis/period-summary") {
    periodSummaryAttempts += 1;
    if (currentProjectionMode() !== "READY") {
      return json(res, 503, {
        code: 1518,
        msg: "COST_ANALYSIS_PROJECTION_UNAVAILABLE",
      });
    }
    return json(res, 200, periodSummaryResponse);
  }
  if (path === "/ai/manager/api/pricing-adjustment/list") {
    return json(res, 200, {
      page: 1,
      page_size: 20,
      total: pricingAdjustments.length,
      items: pricingAdjustments.slice(0, 20),
    });
  }
  if (path === "/ai/manager/api/request-records") {
    return json(res, 200, {
      items: records,
      next_cursor: null,
      page: 1,
      page_size: records.length,
      total: records.length,
      snapshot_at: now,
    });
  }
  if (path === "/ai/manager/api/request-records/request-2") return json(res, 200, currentRecordDetail);
  if (path === "/ai/manager/api/request-records/request-2/diagnostics") return json(res, 200, currentRecordDiagnostics);
  if (path === "/ai/manager/api/request-records/request-1") return json(res, 200, recordDetail);
  if (path === "/ai/manager/api/request-records/request-1/cost-facts") return json(res, 200, recordCostView);
  if (path === "/ai/manager/api/request-records/request-1/diagnostics") return json(res, 200, recordDiagnostics);
  if (path === "/ai/manager/api/request-records/request-1/artifacts") return json(res, 200, recordArtifacts);
  if (path === "/ai/manager/api/request-records/request-1/artifacts/downstream-request/content") {
    res.writeHead(200, {
      "content-type": "application/json",
      "content-length": Buffer.byteLength(payloadBody),
      "content-disposition": 'attachment; filename="cyder-request-1-downstream-request.json"',
    });
    return res.end(payloadBody);
  }
  if (path === "/ai/manager/api/request-records/request-1/artifacts/upstream-response/content") {
    res.writeHead(200, {
      "content-type": "text/event-stream",
      "content-length": Buffer.byteLength(upstreamSseBody),
      "content-disposition": 'attachment; filename="cyder-request-1-upstream-response.txt"',
    });
    return res.end(upstreamSseBody);
  }
  if (path === "/ai/manager/api/request-records/request-1/artifacts/downstream-response/content") {
    res.writeHead(200, {
      "content-type": "text/event-stream",
      "content-length": Buffer.byteLength(downstreamSseBody),
      "content-disposition": 'attachment; filename="cyder-request-1-downstream-response.txt"',
    });
    return res.end(downstreamSseBody);
  }
  if (path === "/ai/manager/api/provider/list") return json(res, 200, []);
  if (path.startsWith("/ai/manager/api/")) return json(res, 200, []);

  const prefix = "/ai/manager/ui/";
  if (path.startsWith(prefix) && path !== prefix) {
    const candidate = join(distRoot, normalize(path.slice(prefix.length)));
    try {
      if (statSync(candidate).isFile()) {
        res.writeHead(200, {
          "content-type": mime.get(extname(candidate)) ?? "application/octet-stream",
        });
        return res.end(readFileSync(candidate));
      }
    } catch {
      // Fall through to the SPA entry for client-side routes.
    }
  }
  res.writeHead(200, { "content-type": "text/html; charset=utf-8" });
  res.end(readFileSync(join(distRoot, "index.html")));
});

await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
const appPort = server.address().port;
const probe = createServer();
await new Promise((resolve) => probe.listen(0, "127.0.0.1", resolve));
const debugPort = probe.address().port;
await new Promise((resolve) => probe.close(resolve));

const chrome = spawn(
  chromeBinary,
  [
    "--headless=new",
    "--disable-gpu",
    "--disable-dev-shm-usage",
    "--no-first-run",
    "--no-default-browser-check",
    `--remote-debugging-port=${debugPort}`,
    "--remote-debugging-address=127.0.0.1",
    `--user-data-dir=${chromeProfile}`,
    "--lang=en-US",
    "about:blank",
  ],
  { stdio: ["ignore", "ignore", "pipe"] },
);
let chromeStderr = "";
chrome.stderr.on("data", (chunk) => { chromeStderr += chunk.toString(); });

class Cdp {
  constructor(wsUrl) {
    this.ws = new WebSocket(wsUrl);
    this.id = 0;
    this.pending = new Map();
    this.ready = new Promise((resolve, reject) => {
      this.ws.onopen = resolve;
      this.ws.onerror = reject;
    });
    this.ws.onmessage = (event) => {
      const message = JSON.parse(event.data);
      if (!message.id) return;
      const pending = this.pending.get(message.id);
      if (!pending) return;
      this.pending.delete(message.id);
      if (message.error) pending.reject(new Error(message.error.message));
      else pending.resolve(message.result);
    };
  }

  async send(method, params = {}) {
    await this.ready;
    const id = ++this.id;
    const result = new Promise((resolve, reject) => this.pending.set(id, { resolve, reject }));
    this.ws.send(JSON.stringify({ id, method, params }));
    return result;
  }

  close() { this.ws.close(); }
}

const delay = (milliseconds) => new Promise((resolve) => setTimeout(resolve, milliseconds));
async function pollJson(path, init) {
  const deadline = Date.now() + 10_000;
  let lastError;
  while (Date.now() < deadline) {
    try {
      const response = await fetch(`http://127.0.0.1:${debugPort}${path}`, init);
      if (response.ok) return response.json();
      lastError = new Error(`HTTP ${response.status}`);
    } catch (error) {
      lastError = error;
    }
    await delay(100);
  }
  throw lastError ?? new Error(`timed out polling ${path}`);
}

let cdp;
try {
  await pollJson("/json/version");
  const target = await pollJson(`/json/new?${encodeURIComponent(`http://127.0.0.1:${appPort}/ai/manager/ui/login`)}`, { method: "PUT" });
  cdp = new Cdp(target.webSocketDebuggerUrl);
  await cdp.send("Page.enable");
  await cdp.send("Runtime.enable");

  async function evaluate(expression) {
    const result = await cdp.send("Runtime.evaluate", {
      expression,
      awaitPromise: true,
      returnByValue: true,
    });
    if (result.exceptionDetails) throw new Error(result.exceptionDetails.exception?.description ?? result.exceptionDetails.text ?? "browser evaluation failed");
    return result.result.value;
  }

  async function waitFor(expression, label, timeout = 10_000) {
    const deadline = Date.now() + timeout;
    while (Date.now() < deadline) {
      if (await evaluate(expression)) return;
      await delay(100);
    }
    throw new Error(`timed out waiting for ${label}\nURL: ${await evaluate("location.href")}\nBODY:\n${await evaluate("document.body?.innerText ?? ''")}`);
  }

  async function setViewport(width, height, mobile) {
    await cdp.send("Emulation.setDeviceMetricsOverride", {
      width,
      height,
      deviceScaleFactor: 1,
      mobile,
    });
  }

  async function setMode(value) {
    rateCardMode = value;
    await fetch(`http://127.0.0.1:${appPort}/__smoke/mode?value=${value}`);
  }

  async function navigate(path, width, height, mobile) {
    await setViewport(width, height, mobile);
    const previousDocument = `${path}:${Date.now()}`;
    await evaluate(`window.__cyderSmokePreviousDocument = ${JSON.stringify(previousDocument)}`);
    const navigation = await cdp.send("Page.navigate", { url: `http://127.0.0.1:${appPort}/ai/manager/ui/${path}` });
    if (navigation.loaderId) {
      await waitFor(`window.__cyderSmokePreviousDocument !== ${JSON.stringify(previousDocument)} && document.readyState === 'complete'`, "new page document");
    } else {
      await waitFor("document.readyState === 'complete'", "same document navigation");
    }
  }

  async function typeInto(selector, value) {
    await evaluate(`(() => {
      const input = document.querySelector(${JSON.stringify(selector)});
      if (!input) return false;
      input.focus();
      input.select?.();
      return true;
    })()`);
    await cdp.send("Input.insertText", { text: value });
    return evaluate(`document.querySelector(${JSON.stringify(selector)})?.value ?? ''`);
  }

  async function clickSelector(selector) {
    const point = await evaluate(`(() => {
      const rect = document.querySelector(${JSON.stringify(selector)})?.getBoundingClientRect();
      return rect ? { x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 } : null;
    })()`);
    if (!point) return false;
    await cdp.send("Input.dispatchMouseEvent", { type: "mousePressed", x: point.x, y: point.y, button: "left", clickCount: 1 });
    await cdp.send("Input.dispatchMouseEvent", { type: "mouseReleased", x: point.x, y: point.y, button: "left", clickCount: 1 });
    return true;
  }

  async function clickText(selector, text) {
    const point = await evaluate(`(() => {
      const node = [...document.querySelectorAll(${JSON.stringify(selector)})]
        .find((candidate) => candidate.textContent?.includes(${JSON.stringify(text)}));
      const rect = node?.getBoundingClientRect();
      return rect ? { x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 } : null;
    })()`);
    if (!point) return false;
    await cdp.send("Input.dispatchMouseEvent", { type: "mousePressed", x: point.x, y: point.y, button: "left", clickCount: 1 });
    await cdp.send("Input.dispatchMouseEvent", { type: "mouseReleased", x: point.x, y: point.y, button: "left", clickCount: 1 });
    return true;
  }

  async function embeddedTableMetrics() {
    return evaluate(`(() => [...document.querySelectorAll("[data-scroll-owner='table']")]
      .filter((table) => table.getClientRects().length && table.querySelector("tbody tr"))
      .map((table) => {
        const header = table.querySelector('[data-sticky="true"]');
        const headerCell = header?.querySelector("th");
        const bodyCell = table.querySelector("tbody td");
        return {
          rows: table.querySelectorAll("tbody tr").length,
          clientHeight: table.clientHeight,
          scrollHeight: table.scrollHeight,
          clientWidth: table.clientWidth,
          scrollWidth: table.scrollWidth,
          overflowY: getComputedStyle(table).overflowY,
          overflowX: getComputedStyle(table).overflowX,
          headerPosition: header ? getComputedStyle(header).position : null,
          headerLeft: headerCell?.getBoundingClientRect().left ?? null,
          bodyLeft: bodyCell?.getBoundingClientRect().left ?? null,
          parentScrollTop: table.parentElement?.scrollTop ?? null,
          parentScrollLeft: table.parentElement?.scrollLeft ?? null,
        };
      }))()`);
  }

  async function assertEmbeddedTables(path, label, options = {}) {
    await navigate(path, options.width ?? 1440, options.height ?? 900, false);
    await waitFor(
      `document.querySelectorAll("[data-scroll-owner='table'] tbody tr").length >= ${options.minimumRows ?? 1}`,
      `${label} embedded table rows`,
    );
    const initial = await embeddedTableMetrics();
    assert.ok(initial.length >= (options.minimumTables ?? 1), `${label}: expected visible table owners: ${JSON.stringify(initial)}`);
    for (const table of initial) {
      assert.equal(table.overflowY, "auto", `${label}: table owner must own vertical overflow: ${JSON.stringify(table)}`);
      if (options.requireVertical !== false) {
        assert.ok(table.scrollHeight > table.clientHeight, `${label}: long table must be locally constrained: ${JSON.stringify(table)}`);
      }
      if (options.requireSticky !== false) {
        assert.equal(table.headerPosition, "sticky", `${label}: local long table header must be sticky`);
        assert.ok(Math.abs(table.headerLeft - table.bodyLeft) <= 1, `${label}: header/body columns must align`);
      }
      assert.equal(table.parentScrollTop, 0, `${label}: border wrapper must not own vertical scroll`);
      assert.equal(table.parentScrollLeft, 0, `${label}: border wrapper must not own horizontal scroll`);
    }
    return initial;
  }

  async function assertDashboardConsumption() {
    await navigate("dashboard", 1440, 900, false);
    await waitFor(
      "Boolean(document.querySelector('#dashboard-period-range') && document.querySelector('#dashboard-period-provider') && document.querySelector('#dashboard-period-api-key') && document.body?.innerText.includes('Top spend') && document.querySelector('[data-dashboard-period-spend]')?.innerText.includes('CNY 0.987654321012') && document.querySelector('[data-dashboard-period-spend]')?.innerText.includes('EUR 2.5'))",
      "Dashboard period filters and rankings",
    );
    const state = await evaluate(`(() => ({
      range: Boolean(document.querySelector('#dashboard-period-range')),
      provider: Boolean(document.querySelector('#dashboard-period-provider')),
      apiKey: Boolean(document.querySelector('#dashboard-period-api-key')),
      costTop: document.body?.innerText.includes('Top spend') ?? false,
      requestTop: document.body?.innerText.includes('Top requests') ?? false,
      tokenTop: document.body?.innerText.includes('Top tokens') ?? false,
      exactOriginal: document.querySelector('[data-dashboard-period-spend]')?.innerText.includes('CNY 0.987654321012') ?? false,
      secondOriginal: document.querySelector('[data-dashboard-period-spend]')?.innerText.includes('EUR 2.5') ?? false,
      noUsdEquivalent: !(document.querySelector('[data-dashboard-period-spend]')?.innerText.includes('USD') ?? true) && !(document.querySelector('[data-dashboard-period-top="cost"] ol')?.innerText.includes('USD ') ?? true),
      chartCurrencies: document.querySelector('[data-dashboard-period-cost-chart] [data-cost-currencies]')?.getAttribute('data-cost-currencies') ?? null,
      hasCoverageCount: document.querySelector('[data-dashboard-usage-evidence]')?.textContent?.includes('facts') ?? false,
    }))()`);
    assert.equal(state.range, true, "Dashboard should expose a date range selector");
    assert.equal(state.provider, true, "Dashboard should expose a provider selector");
    assert.equal(state.apiKey, true, "Dashboard should expose an API key selector");
    assert.equal(state.costTop && state.requestTop && state.tokenTop, true, `Dashboard should render all rankings: ${JSON.stringify(state)}`);
    assert.equal(state.exactOriginal && state.secondOriginal, true, `Dashboard should keep exact original-currency picos: ${JSON.stringify(state)}`);
    assert.equal(state.noUsdEquivalent, true, `Dashboard should not display USD equivalent values: ${JSON.stringify(state)}`);
    assert.equal(state.chartCurrencies, "CNY,EUR", `Dashboard cost chart should use one series per original currency: ${JSON.stringify(state)}`);
    assert.equal(state.hasCoverageCount, false, "Dashboard should not render evidence coverage counts");
    assert.ok(periodSummaryAttempts >= 2, "Dashboard should retry period summary after projection recovery");
    assert.ok(projectionStatusChecks >= 1, "Dashboard should poll projection status after error 1518");
    return {
      ...state,
      periodSummaryAttempts,
      projectionStatusChecks,
    };
  }

  async function assertManualCostAnalysisRecovery() {
    await waitFor(
      "Boolean(document.querySelector('[data-cost-analysis-recovery-notice]'))",
      "one-time Cost Analysis recovery notice",
    );
    assert.equal(
      await evaluate("document.querySelectorAll('[data-cost-analysis-recovery-notice]').length"),
      1,
      "the console should show one recovery notice",
    );
    assert.equal(projectionRebuildRequests, 0, "the recovery notice must not start a rebuild");
    assert.equal(
      await clickSelector("[data-cost-analysis-recovery-settings]"),
      true,
      "the recovery notice should open Settings",
    );
    await waitFor(
      "location.hash === '#cost-analysis' && Boolean(document.querySelector('#cost-analysis'))",
      "Cost Analysis Settings section",
    );
    await waitFor(
      "document.querySelector('#cost-analysis')?.textContent?.includes('needs one manual rebuild')",
      "manual upgrade rebuild explanation",
    );
    await waitFor(
      "!document.querySelector('[data-cost-analysis-recovery-notice]') && !document.querySelector('[data-slot=\"alert-dialog-overlay\"]')",
      "recovery notice close transition",
    );
    assert.equal(projectionRebuildRequests, 0, "opening Settings must not start a rebuild");
    assert.equal(
      await clickSelector("[data-cost-analysis-rebuild]"),
      true,
      "the Settings rebuild control should open confirmation",
    );
    await waitFor(
      "Boolean(document.querySelector('[data-cost-analysis-rebuild-confirm]'))",
      "Cost Analysis rebuild confirmation",
    );
    assert.equal(
      await clickSelector("[data-cost-analysis-rebuild-confirm]"),
      true,
      "the confirmed Settings action should start the rebuild",
    );
    await waitFor(
      "document.querySelector('#cost-analysis')?.textContent?.includes('Rebuilding')",
      "Cost Analysis rebuilding state",
    );
    assert.equal(projectionRebuildRequests, 1, "manual confirmation should issue one rebuild request");

    await navigate("dashboard", 1440, 900, false);
    await waitFor(
      "document.querySelector('[data-dashboard-period-spend]')?.innerText.includes('CNY 0.987654321012')",
      "Dashboard recovery after the manual rebuild",
      12_000,
    );
    assert.equal(
      await evaluate("document.querySelectorAll('[data-cost-analysis-recovery-notice]').length"),
      0,
      "the recovery notice should not reopen while the manual rebuild is running or complete",
    );
    return {
      noticeCount: 1,
      rebuildRequests: projectionRebuildRequests,
      mode: currentProjectionMode(),
    };
  }

  async function assertApiKeyConsumption() {
    await navigate("api_key", 1440, 900, false);
    await waitFor(
      "Boolean(document.querySelector('[data-scroll-owner=\"table\"] tbody tr') && document.body?.innerText.includes('USD 1.234567890123'))",
      "API key actual consumption list",
    );
    const list = await evaluate(`(() => ({
      exactAmount: document.body?.innerText.includes('USD 1.234567890123') ?? false,
      usesConsumptionEndpoint: document.body?.innerText.includes('API key 1') ?? false,
    }))()`);
    assert.equal(list.exactAmount, true, `API key list should show exact account debit picos: ${JSON.stringify(list)}`);

    await evaluate(`document.querySelector('[data-scroll-owner="table"] tbody tr')?.click()`);
    await waitFor(
      "Boolean(document.querySelector('[data-api-key-consumption]') && document.querySelector('[data-api-key-consumption-trend]') && document.body?.innerText.includes('Account consumption') && document.body?.innerText.includes('Partially settled') && document.body?.innerText.includes('USD 1.234567890123'))",
      "API key consumption detail",
    );
    const detail = await evaluate(`(() => ({
      panel: Boolean(document.querySelector('[data-api-key-consumption]')),
      period: Boolean(document.querySelector('#api-key-consumption-period')),
      trend: Boolean(document.querySelector('[data-api-key-consumption-trend]')),
      coverage: document.body?.innerText.includes('Partially settled') ?? false,
      exactAmount: document.body?.innerText.includes('USD 1.234567890123') ?? false,
    }))()`);
    assert.equal(detail.panel, true, `API key detail should expose consumption: ${JSON.stringify(detail)}`);
    assert.equal(detail.period, true, `API key detail should expose period controls: ${JSON.stringify(detail)}`);
    assert.equal(detail.trend, true, `API key detail should expose the account debit trend: ${JSON.stringify(detail)}`);
    assert.equal(detail.coverage, true, `API key detail should preserve settlement coverage: ${JSON.stringify(detail)}`);
    assert.equal(detail.exactAmount, true, `API key detail should preserve exact account picos: ${JSON.stringify(detail)}`);

    await navigate("api_key", 390, 844, true);
    await waitFor("Boolean(document.querySelector('[data-scroll-owner=\"table\"] tbody tr'))", "API key mobile list");
    await evaluate(`document.querySelector('[data-scroll-owner="table"] tbody tr')?.click()`);
    await waitFor("Boolean(document.querySelector('[data-api-key-consumption]'))", "API key mobile consumption detail");
    const mobile = await evaluate(`({ documentWidth: document.documentElement.scrollWidth, viewportWidth: innerWidth })`);
    assert.ok(mobile.documentWidth <= mobile.viewportWidth + 1, `API key consumption detail should fit mobile: ${JSON.stringify(mobile)}`);
    return { list, detail, mobile };
  }

  async function assertRecordOverview(width, height, mobile) {
    await navigate("record", width, height, mobile);
    await waitFor("Boolean(document.body?.innerText.includes('gpt-4o'))", "Record list fixture");
    await evaluate(`(() => {
      const row = document.querySelector("[data-scroll-owner='table'] tbody tr")
        ?? [...document.querySelectorAll('button')].find((node) => node.textContent?.includes('gpt-4o'));
      row?.click();
      return Boolean(row);
    })()`);
    await waitFor(
      "Boolean(document.querySelector('[data-money-summary]') && document.body?.innerText.includes('15,834 → 1,102'))",
      "Record overview token flow and amount views",
    );
    const state = await evaluate(`(() => ({
      tokenFlow: document.body?.innerText.includes('15,834 → 1,102') ?? false,
      ttft: document.body?.innerText.includes('TTFT') ?? false,
      original: document.querySelector('[data-money-view="original"]')?.textContent?.includes('CNY 2.5') ?? false,
      usd: document.querySelector('[data-money-view="usd"]')?.textContent?.includes('USD 1.234567890123') ?? false,
      account: document.querySelector('[data-money-view="account"]')?.textContent?.includes('CNY 0.75') ?? false,
      documentWidth: document.documentElement.scrollWidth,
      viewportWidth: innerWidth,
    }))()`);
    assert.equal(state.tokenFlow && state.ttft && state.original && state.usd && state.account, true, `Record overview amount views should be explicit: ${JSON.stringify(state)}`);
    assert.ok(state.documentWidth <= state.viewportWidth + 1, `Record overview should fit its viewport: ${JSON.stringify(state)}`);
    return state;
  }

  async function assertRecordDiagnostics() {
    await navigate("record?request_id=request-1&record_tab=diagnostics", 1440, 900, false);
    await waitFor(
      "Boolean(document.querySelector('[data-diagnostic-timeline] [data-diagnostic-event-sequence=\\\"6\\\"]') && document.body?.innerText.includes('Diagnostic timeline'))",
      "Record unified diagnostics timeline",
    );
    const state = await evaluate(`(() => {
      const root = document.querySelector('[data-diagnostic-timeline]');
      const sequences = [...(root?.querySelectorAll('[data-diagnostic-event-sequence]') ?? [])]
        .map((node) => Number(node.getAttribute('data-diagnostic-event-sequence')));
      const text = root?.innerText ?? '';
      return {
        sequences,
        lifecycle: Boolean(root?.querySelector('[data-diagnostic-entry="lifecycle"]')),
        nestedTabs: root?.querySelectorAll('[role="tab"]').length ?? -1,
        topLevelTabs: document.querySelectorAll('[role="tab"]').length,
        patchStage: text.includes('Request Patch evaluated'),
        requestTransform: text.includes('Request') && text.includes('Transform segment summarized'),
        responseTransform: text.includes('Non-stream response'),
        issueCount: (text.match(/Transform issue grouped/g) ?? []).length,
        summaryCount: (text.match(/Transform segment summarized/g) ?? []).length,
        truncationCardCount: root?.querySelectorAll('[data-diagnostic-event-sequence="6"]').length ?? 0,
        separateTruncationWarning: root?.querySelectorAll('[role="status"]').length ?? 0,
      };
    })()`);
    assert.deepEqual(state.sequences, [1, 2, 3, 4, 5, 6], `Diagnostic events should be sorted and deduplicated: ${JSON.stringify(state)}`);
    assert.equal(state.lifecycle, true, `Lifecycle anchors should remain distinct entries: ${JSON.stringify(state)}`);
    assert.equal(state.nestedTabs, 0, "Diagnostics should not render a second-level tab set");
    assert.equal(state.topLevelTabs, 3, "Record workbench should retain Overview, Diagnostics, and Payload tabs");
    assert.equal(state.patchStage, true, `Patch event should remain in its actual stage: ${JSON.stringify(state)}`);
    assert.equal(state.requestTransform, true, `Request transform evidence should remain visible: ${JSON.stringify(state)}`);
    assert.equal(state.responseTransform, true, `Response transform evidence should remain visible: ${JSON.stringify(state)}`);
    assert.equal(state.issueCount, 1, `Transform issue should render once: ${JSON.stringify(state)}`);
    assert.equal(state.summaryCount, 2, `Transform summaries should render once per segment: ${JSON.stringify(state)}`);
    assert.equal(state.truncationCardCount, 1, `Truncation should render one event card: ${JSON.stringify(state)}`);
    assert.equal(state.separateTruncationWarning, 0, "A retained truncation event should suppress the duplicate warning");
    return state;
  }

  async function pressKey(key) {
    const virtualKey = { Enter: 13, Home: 36, ArrowDown: 40, ArrowUp: 38, " ": 32 }[key];
    const event = { key, code: key === " " ? "Space" : key, windowsVirtualKeyCode: virtualKey, nativeVirtualKeyCode: virtualKey };
    await cdp.send("Input.dispatchKeyEvent", { type: "keyDown", ...event, ...(key === "Enter" ? { text: "\r" } : key === " " ? { text: " " } : {}) });
    await cdp.send("Input.dispatchKeyEvent", { type: "keyUp", ...event });
  }

  async function policyClick(selector, mobile, text = null) {
    const point = await evaluate(`(() => {
      const nodes = [...document.querySelectorAll(${JSON.stringify(selector)})];
      const node = ${text === null ? 'nodes[0]' : `nodes.find((node) => node.textContent?.trim() === ${JSON.stringify(text)})`};
      node?.scrollIntoView({ block: 'center', behavior: 'instant' });
      const rect = node?.getBoundingClientRect();
      if (!rect) return null;
      const point = { x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 };
      if (!node.contains(document.elementFromPoint(point.x, point.y))) throw Error('Policy control obscured: ' + node.textContent + ' by ' + document.elementFromPoint(point.x, point.y)?.outerHTML.slice(0, 500));
      return point;
    })()`);
    assert.ok(point, `Missing policy control ${selector} ${text ?? ''}`);
    if (mobile) {
      await cdp.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [point] });
      await cdp.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
    } else {
      await cdp.send("Input.dispatchMouseEvent", { type: "mousePressed", ...point, button: "left", clickCount: 1 });
      await cdp.send("Input.dispatchMouseEvent", { type: "mouseReleased", ...point, button: "left", clickCount: 1 });
    }
  }

  async function assertProviderGenerationPolicy() {
    await navigate("provider/edit/1?tab=basic", 1440, 900, false);
    await waitFor("Boolean(document.querySelector('#channel-type'))", "saved policy form");
    await evaluate("document.querySelector('#channel-type').focus()");
    await pressKey("Enter");
    await waitFor("Boolean(document.querySelector('[role=option]'))", "keyboard channel options");
    await pressKey("Home");
    await waitFor("document.activeElement?.getAttribute('role') === 'option' && document.activeElement?.textContent.trim() === 'OpenAI'", "Home focuses the first channel option");
    await pressKey("Enter");
    await waitFor("!document.querySelector('[role=listbox]')", "channel popup closed");
    await waitFor("Boolean(document.querySelector('#channel-default-api'))", "multi API keyboard selection");
    await policyClick("button", false, "Preview switch");
    await waitFor("document.body.innerText.includes('models preserved')", "policy switch preview");
    await policyClick("#channel-api-chat_completions", false);
    await policyClick("button", false, "Update Provider Base Info");
    await waitFor("document.querySelector('#channel-policy-error')?.textContent.includes('default API must be enabled')", "default disabled field error");
    await policyClick("#channel-api-responses", false);
    await policyClick("button", false, "Update Provider Base Info");
    await waitFor("document.querySelector('#channel-policy-error')?.textContent.includes('at least one generation API')", "all disabled field error");
    assert.equal(providerWrites.length, 0, "invalid policies must not write");
    await evaluate("[...document.querySelectorAll('button')].find((button) => button.textContent.trim() === 'Cancel').focus()");
    await pressKey(" ");
    await waitFor("!document.querySelector('#channel-default-api')", "cancel restores saved single API");
    assert.equal(providerDetails[0].provider.channel_type, "OPENAI_COMPATIBLE");
    assert.equal(providerWrites.length, 0, "cancel must not write a draft");

    await navigate("provider/edit/1?tab=basic", 390, 844, true);
    await waitFor("Boolean(document.querySelector('#channel-type'))", "mobile policy form");
    await policyClick("#channel-type", true);
    await waitFor("Boolean(document.querySelector('[role=option]'))", "touch channel options");
    await policyClick("[role=option]", true, "OpenAI");
    await waitFor("!document.querySelector('[role=listbox]')", "touch channel popup closed");
    await waitFor("Boolean(document.querySelector('#channel-default-api'))", "touch multi API selection");
    await policyClick("button", true, "Preview switch");
    await waitFor("document.body.innerText.includes('models preserved')", "mobile policy preview");
    await evaluate("document.querySelector('#channel-default-api').focus()");
    await pressKey("Enter");
    await waitFor("Boolean(document.querySelector('[role=option]'))", "default API options");
    await pressKey("Home");
    await waitFor("document.activeElement?.getAttribute('role') === 'option' && document.activeElement?.textContent.includes('Responses')", "Home focuses the default API option");
    await pressKey("Enter");
    await waitFor("!document.querySelector('[role=listbox]')", "default API popup closed");
    await policyClick("#channel-api-chat_completions", true);
    const mobile = await evaluate(`({ documentWidth: document.documentElement.scrollWidth, viewportWidth: innerWidth, disabled: document.querySelector('#channel-api-chat_completions')?.getAttribute('aria-checked') })`);
    assert.equal(mobile.disabled, "false");
    assert.ok(mobile.documentWidth <= mobile.viewportWidth + 1, "policy form must fit 390px");
    await policyClick("button", true, "Update Provider Base Info");
    await waitFor("document.body.innerText.includes('Provider base information updated')", "valid policy saved");
    assert.equal(providerWrites.length, 1);
    assert.deepEqual(providerWrites[0].channel_config.config.generation_api_policy, { default_api: "responses", disabled_apis: ["chat_completions"] });
    return { keyboard: true, touch: true, invalidWrites: 0, cancelWrites: 0, validWrites: 1, mobile };
  }

  async function assertCurrentFrozenPolicy() {
    const evidence = [];
    for (const [width, height, mobile] of [[1440, 900, false], [390, 844, true]]) {
      await navigate("record?request_id=request-2&record_tab=diagnostics", width, height, mobile);
      await waitFor("document.querySelector('[data-diagnostic-event-sequence=\"1\"]')?.innerText.includes('Instance default')", "current frozen policy diagnostic");
      const state = await evaluate(`({ text: document.querySelector('[data-diagnostic-event-sequence="1"]')?.innerText, documentWidth: document.documentElement.scrollWidth, viewportWidth: innerWidth })`);
      assert.ok(state.text.includes('DeepSeek') && state.text.includes('Default generation API') && state.text.includes('Disabled generation APIs') && state.text.includes('Chat Completions'), `Frozen policy should render translated values: ${state.text}`);
      assert.ok(!state.text.includes('INSTANCE_DEFAULT') && !state.text.includes('recordPage.'), "policy view must not expose translation keys");
      assert.ok(state.documentWidth <= state.viewportWidth + 1, "historical policy must fit viewport");
      evidence.push(state);
    }
    return evidence;
  }

  async function assertRecordPayload() {
    await navigate(
      "record?request_id=request-1&record_tab=payload&payload_stage=downstream_request&payload_mode=inspect",
      1440,
      900,
      false,
    );
    await waitFor(
      "Boolean(document.querySelector('[data-payload-mode-tabs]') && document.body?.innerText.includes('Evidence stage'))",
      "Record Payload mode workbench",
    );
    const initial = await evaluate(`(() => {
      const panel = document.querySelector('[data-payload-panel]');
      const outer = [...document.querySelectorAll('[data-slot="tabs-content"][data-state="active"]')]
        .find((node) => node.contains(panel));
      const modeTabs = document.querySelectorAll('[data-payload-mode-tabs] [role="tab"]');
      return {
        modeCount: modeTabs.length,
        outerOverflowY: outer ? getComputedStyle(outer).overflowY : null,
        outerScrollTop: outer?.scrollTop ?? null,
        panelScrollTop: panel?.scrollTop ?? null,
        resultOwner: Boolean(document.querySelector('[data-payload-result-scroll]')),
      };
    })()`);
    assert.equal(initial.modeCount, 4, `Payload should expose four analysis modes: ${JSON.stringify(initial)}`);
    assert.equal(initial.outerOverflowY, "hidden", `Payload outer tab content should not own scroll: ${JSON.stringify(initial)}`);
    assert.equal(initial.outerScrollTop, 0, `Payload outer tab content should stay at zero scroll: ${JSON.stringify(initial)}`);
    assert.equal(initial.panelScrollTop, 0, `Payload panel should not own scroll: ${JSON.stringify(initial)}`);
    assert.equal(initial.resultOwner, false, "Result scroll owner should appear only after a result exists");

    const clicked = await evaluate(`(() => {
      const button = [...document.querySelectorAll('[data-payload-workbench] button')]
        .find((node) => node.textContent?.trim().includes('View content'));
      button?.click();
      return Boolean(button);
    })()`);
    assert.equal(clicked, true, "Payload inspect action should remain reachable");
    await waitFor(
      "Boolean(document.querySelector('[data-payload-result-scroll]'))",
      "Payload independent result scroll owner",
    );
    const scrolled = await evaluate(`(() => {
      const result = document.querySelector('[data-payload-result-scroll]');
      const panel = document.querySelector('[data-payload-panel]');
      const outer = [...document.querySelectorAll('[data-slot="tabs-content"][data-state="active"]')]
        .find((node) => node.contains(panel));
      if (!result || !outer) return null;
      result.scrollTop = result.scrollHeight;
      return {
        resultOverflowY: getComputedStyle(result).overflowY,
        resultScrollTop: result.scrollTop,
        resultScrollHeight: result.scrollHeight,
        resultClientHeight: result.clientHeight,
        outerScrollTop: outer.scrollTop,
        panelScrollTop: panel?.scrollTop ?? null,
      };
    })()`);
    assert.ok(scrolled, "Payload result scroll measurements should exist");
    assert.equal(scrolled.resultOverflowY, "auto", `Payload result should own vertical overflow: ${JSON.stringify(scrolled)}`);
    assert.ok(scrolled.resultScrollHeight > scrolled.resultClientHeight, `Payload fixture should produce a long result: ${JSON.stringify(scrolled)}`);
    assert.ok(scrolled.resultScrollTop > 0, `Payload result should scroll independently: ${JSON.stringify(scrolled)}`);
    assert.equal(scrolled.outerScrollTop, 0, `Payload outer content must not scroll with the result: ${JSON.stringify(scrolled)}`);
    assert.equal(scrolled.panelScrollTop, 0, `Payload panel must not scroll with the result: ${JSON.stringify(scrolled)}`);

    await navigate(
      "record?request_id=request-1&record_tab=payload&payload_stage=downstream_request&payload_mode=compare",
      1440,
      900,
      false,
    );
    await waitFor("document.body?.innerText.includes('Comparison path')", "Payload compare path selector");
    await navigate(
      "record?request_id=request-1&record_tab=payload&payload_stage=downstream_request&payload_mode=search",
      1440,
      900,
      false,
    );
    await waitFor("document.body?.innerText.includes('Search stage')", "Payload search stage selector");
    await navigate(
      "record?request_id=request-1&record_tab=payload&payload_stage=upstream_response&payload_mode=events",
      1440,
      900,
      false,
    );
    await waitFor("document.body?.innerText.includes('Response stage') && new URL(location.href).searchParams.get('payload_mode') === 'events'", "Payload events response selector");
    const eventAction = await evaluate(`(() => {
      const button = [...document.querySelectorAll('[data-payload-workbench] button')]
        .find((node) => node.textContent?.trim().includes('Parse events'));
      button?.click();
      return Boolean(button);
    })()`);
    assert.equal(eventAction, true, "Payload events action should remain reachable");
    await waitFor(
      "Boolean(document.querySelector('[data-sse-event-row]'))",
      "Payload SSE event rows",
    );
    const sseInitial = await evaluate(`(() => {
      const rows = [...document.querySelectorAll('[data-sse-event-row]')];
      const noFields = document.querySelector('[data-sse-event-order="3"] [data-sse-event-summary]');
      return {
        rowCount: rows.length,
        hasMore: document.body?.innerText.includes('Show more'),
        hasUndispatched: document.body?.innerText.includes('not dispatched'),
        hasEofTail: document.body?.innerText.includes('Unterminated EOF tail preview'),
        noFieldsSummary: noFields?.textContent ?? null,
        openRows: document.querySelectorAll('[data-sse-event-expanded][data-state="open"]').length,
      };
    })()`);
    assert.ok(sseInitial.rowCount >= 200, `SSE output should retain a bounded visible batch: ${JSON.stringify(sseInitial)}`);
    assert.equal(sseInitial.hasMore, true, `SSE output should expose incremental display: ${JSON.stringify(sseInitial)}`);
    assert.equal(sseInitial.hasUndispatched, true, `SSE output should preserve undispatched records: ${JSON.stringify(sseInitial)}`);
    assert.equal(sseInitial.hasEofTail, true, `SSE output should preserve the EOF tail: ${JSON.stringify(sseInitial)}`);
    assert.ok(sseInitial.noFieldsSummary, "SSE record without event/id should render a summary row");
    assert.equal(sseInitial.noFieldsSummary.includes("event="), false, "Missing event must not render a placeholder field");
    assert.equal(sseInitial.noFieldsSummary.includes("id="), false, "Missing id must not render a placeholder field");
    assert.equal(sseInitial.openRows, 0, "SSE event rows should start collapsed");

    await evaluate(`document.querySelector('[data-sse-event-order="3"] [data-sse-event-summary]')?.click()`);
    await waitFor(
      "Boolean(document.querySelector('[data-sse-event-order=\"3\"] [data-sse-event-expanded][data-state=\"open\"]'))",
      "Payload SSE event expansion",
    );
    const sseExpanded = await evaluate(`(() => {
      const row = document.querySelector('[data-sse-event-order="3"]');
      return {
        expanded: Boolean(row?.querySelector('[data-sse-event-expanded][data-state="open"]')),
        hasCopyData: [...(row?.querySelectorAll('button') ?? [])].some((button) => button.textContent?.includes('Copy data')),
        hasRange: row?.textContent?.includes('bytes ') ?? false,
        containsPlaceholderFields: row?.textContent?.includes('event=/') || row?.textContent?.includes('id=/') || false,
      };
    })()`);
    assert.equal(sseExpanded.expanded, true, `SSE event expansion should be local: ${JSON.stringify(sseExpanded)}`);
    assert.equal(sseExpanded.hasCopyData, true, `Expanded SSE events should expose field copy: ${JSON.stringify(sseExpanded)}`);
    assert.equal(sseExpanded.hasRange, true, `Expanded SSE events should expose the byte range: ${JSON.stringify(sseExpanded)}`);
    assert.equal(sseExpanded.containsPlaceholderFields, false, "Expanded missing event/id must not render slash placeholders");
    await evaluate(`(() => {
      const row = document.querySelector('[data-sse-event-order="3"]');
      const button = [...(row?.querySelectorAll('button') ?? [])].find((node) => node.textContent?.includes('Copy data'));
      button?.click();
      return Boolean(button);
    })()`);
    await waitFor(
      "document.body?.innerText.includes('Copied') || document.body?.innerText.includes('Copy failed')",
      "Payload SSE copy status",
    );
    await evaluate(`document.querySelector('[data-sse-event-order="5"] [data-sse-event-summary]')?.click()`);
    await waitFor(
      "Boolean(document.querySelector('[data-sse-event-order=\"5\"] [data-sse-event-expanded][data-state=\"open\"]'))",
      "Payload long SSE event expansion",
    );
    const longEvent = await evaluate(`(() => {
      const row = document.querySelector('[data-sse-event-order="5"]');
      return {
        hasPreviewWarning: row?.textContent?.includes('Only the retained bounded preview') ?? false,
        hasEvent: row?.textContent?.includes('event') ?? false,
        hasId: row?.textContent?.includes('id') ?? false,
      };
    })()`);
    assert.equal(longEvent.hasPreviewWarning, true, `Long SSE data should remain explicitly bounded: ${JSON.stringify(longEvent)}`);
    assert.equal(longEvent.hasEvent, true, `Expanded long SSE data should preserve event type: ${JSON.stringify(longEvent)}`);
    assert.equal(longEvent.hasId, true, `Expanded long SSE data should preserve id: ${JSON.stringify(longEvent)}`);

    await navigate(
      "record?request_id=request-1&record_tab=payload&payload_stage=upstream_response&payload_mode=events",
      390,
      844,
      true,
    );
    await waitFor(
      "Boolean(document.querySelector('[data-payload-mode-tabs]') && document.body?.innerText.includes('Response stage') && document.body?.innerText.includes('Parse events'))",
      "Record Payload mobile workbench",
    );
    await waitFor(
      "document.querySelector('[data-slot=\"drawer-content\"]')?.getBoundingClientRect().bottom <= innerHeight + 1",
      "Record Payload mobile drawer settle",
    );
    const mobile = await evaluate(`(async () => {
      const panel = document.querySelector('[data-payload-panel]');
      const outer = [...document.querySelectorAll('[data-slot="tabs-content"][data-state="active"]')]
        .find((node) => node.contains(panel));
      const controls = document.querySelector('[data-payload-controls-scroll]');
      const action = [...document.querySelectorAll('[data-payload-workbench] button')]
        .find((node) => node.textContent?.trim().includes('Parse events'));
      if (!controls || !action) return null;
      controls.scrollTop = controls.scrollHeight;
      await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      const controlsRect = controls.getBoundingClientRect();
      const actionRect = action.getBoundingClientRect();
      return {
        documentWidth: document.documentElement.scrollWidth,
        viewportWidth: innerWidth,
        modeCount: document.querySelectorAll('[data-payload-mode-tabs] [role="tab"]').length,
        outerOverflowY: outer ? getComputedStyle(outer).overflowY : null,
        outerScrollTop: outer?.scrollTop ?? null,
        controlsOverflowY: getComputedStyle(controls).overflowY,
        controlsScrollTop: controls.scrollTop,
        controlsScrollHeight: controls.scrollHeight,
        controlsClientHeight: controls.clientHeight,
        controlsRect: { top: controlsRect.top, bottom: controlsRect.bottom },
        actionRect: { top: actionRect.top, bottom: actionRect.bottom },
        actionVisible:
          actionRect.top >= controlsRect.top - 1
          && actionRect.bottom <= controlsRect.bottom + 1
          && actionRect.top >= 0
          && actionRect.bottom <= innerHeight,
      };
    })()`);
    assert.ok(mobile, "Payload mobile controls should expose a scroll region and action");
    assert.ok(mobile.documentWidth <= mobile.viewportWidth + 1, `Payload mobile view should fit its viewport: ${JSON.stringify(mobile)}`);
    assert.equal(mobile.modeCount, 4, `Payload mobile should retain all four modes: ${JSON.stringify(mobile)}`);
    assert.equal(mobile.outerOverflowY, "hidden", `Payload mobile outer content should not scroll: ${JSON.stringify(mobile)}`);
    assert.equal(mobile.outerScrollTop, 0, `Payload mobile outer content should start at zero scroll: ${JSON.stringify(mobile)}`);
    assert.equal(mobile.controlsOverflowY, "auto", `Payload mobile controls should own their overflow: ${JSON.stringify(mobile)}`);
    assert.ok(mobile.controlsScrollHeight > mobile.controlsClientHeight, `Payload mobile controls fixture should overflow: ${JSON.stringify(mobile)}`);
    assert.ok(mobile.controlsScrollTop > 0, `Payload mobile controls should scroll to the action: ${JSON.stringify(mobile)}`);
    assert.equal(mobile.actionVisible, true, `Payload mobile action should be physically reachable: ${JSON.stringify(mobile)}`);
    assert.equal(await clickText('[data-payload-workbench] button', 'Parse events'), true, "Payload mobile Parse events should accept a physical click");
    await waitFor("Boolean(document.querySelector('[data-payload-result-scroll] [data-sse-event-row]'))", "Payload mobile SSE result");
    const mobileResult = await evaluate(`(() => {
      const controls = document.querySelector('[data-payload-controls-scroll]');
      const result = document.querySelector('[data-payload-result-scroll]');
      if (!controls || !result) return null;
      result.scrollTop = result.scrollHeight;
      return {
        controlsOverflowY: getComputedStyle(controls).overflowY,
        resultOverflowY: getComputedStyle(result).overflowY,
        resultScrollTop: result.scrollTop,
        resultScrollHeight: result.scrollHeight,
        resultClientHeight: result.clientHeight,
      };
    })()`);
    assert.ok(mobileResult, "Payload mobile controls and result should have separate scroll regions");
    assert.equal(mobileResult.controlsOverflowY, "auto");
    assert.equal(mobileResult.resultOverflowY, "auto");
    assert.ok(mobileResult.resultScrollHeight > mobileResult.resultClientHeight, `Payload mobile result should remain bounded: ${JSON.stringify(mobileResult)}`);
    assert.ok(mobileResult.resultScrollTop > 0, `Payload mobile result should scroll independently: ${JSON.stringify(mobileResult)}`);
    return { initial, scrolled, sseInitial, sseExpanded, longEvent, mobile, mobileResult };
  }

  async function assertRateCardEmbeddedTables() {
    await navigate("rate-card/edit/1", 900, 900, false);
    await waitFor(
      "Boolean(document.querySelector('[data-rate-card-current]') && document.querySelector('[data-rate-card-current] [data-scroll-owner=\"table\"] tbody tr'))",
      "Rate Card current Version view",
    );
    const viewFirst = await evaluate(`({
      current: Boolean(document.querySelector('[data-rate-card-current]')),
      editor: Boolean(document.querySelector('[data-rate-card-editor]')),
      preview: Boolean(document.querySelector('[data-rate-card-preview]')),
      history: Boolean(document.querySelector('[data-rate-card-history]')),
    })`);
    assert.equal(viewFirst.current, true, "Rate Card edit should show the current Version first");
    assert.equal(viewFirst.editor, false, "Rate Card version editor should be on demand");
    assert.equal(viewFirst.preview, false, "Rate Card pricing preview should be on demand");

    await evaluate(`(() => {
      const button = [...document.querySelectorAll('button')].find((node) => node.textContent?.includes('Create Version'));
      button?.click();
      return Boolean(button);
    })()`);
    await waitFor(
      "Boolean(document.querySelector('[data-rate-card-editor] [data-scroll-owner=\"horizontal-table\"] tbody tr'))",
      "Rate Card version editor rows",
    );
    const editor = await evaluate(`(() => {
      const table = document.querySelector("[data-rate-card-editor] [data-scroll-owner='horizontal-table']");
      return table ? {
        overflowX: getComputedStyle(table).overflowX,
        parentScrollLeft: table.parentElement?.scrollLeft ?? null,
        rows: table.querySelectorAll("tbody tr").length,
      } : null;
    })()`);
    assert.ok(editor, "Rate Card version editor should render its natural-height table");
    assert.equal(editor.overflowX, "auto", "Rate Card version editor table owns horizontal overflow");
    assert.equal(editor.parentScrollLeft, 0, "Rate Card version editor border wrapper must not scroll");

    await evaluate(`(() => {
      const button = [...document.querySelectorAll('button')].find((node) => node.textContent?.includes('Show pricing preview'));
      button?.click();
      return Boolean(button);
    })()`);
    await waitFor(
      "Boolean(document.querySelector('[data-rate-card-preview]'))",
      "Rate Card on-demand pricing preview",
    );
    const preview = await evaluate("({ editor: Boolean(document.querySelector('[data-rate-card-editor]')), preview: Boolean(document.querySelector('[data-rate-card-preview]')) })");
    assert.equal(preview.editor, true, "Rate Card preview should remain inside the explicit editor flow");
    assert.equal(preview.preview, true, "Rate Card pricing preview should open on demand");
    const tables = await embeddedTableMetrics();

    await navigate("rate-card/edit/2", 900, 900, false);
    await waitFor(
      "Boolean(document.querySelector('[data-rate-card-future]') && document.querySelector('[data-rate-card-history]'))",
      "Rate Card future and history sections",
    );
    const lifecycle = await evaluate(`({
      future: Boolean(document.querySelector('[data-rate-card-future]')),
      history: Boolean(document.querySelector('[data-rate-card-history]')),
      historyCollapsed: Boolean(document.querySelector('[data-rate-card-history] [data-slot="collapsible-content"][data-state="closed"]')),
      editor: Boolean(document.querySelector('[data-rate-card-editor]')),
    })`);
    assert.equal(lifecycle.future, true, "Rate Card future Version summary should be visible");
    assert.equal(lifecycle.history, true, "Rate Card history should be available");
    assert.equal(lifecycle.historyCollapsed, true, "Rate Card history should start collapsed");
    assert.equal(lifecycle.editor, false, "Lifecycle view should not open the editor implicitly");

    await navigate("rate-card/edit/3", 900, 900, false);
    await waitFor("Boolean(document.querySelector('[data-rate-card-current]') && document.body?.innerText.includes('no current Version'))", "Rate Card no-current view");
    const empty = await evaluate(`({
      current: Boolean(document.querySelector('[data-rate-card-current]')),
      editor: Boolean(document.querySelector('[data-rate-card-editor]')),
      timelineEmpty: document.body?.innerText.includes('No Versions are available.') ?? false,
    })`);
    assert.equal(empty.current, true, "Rate Card without a current Version should retain the current section");
    assert.equal(empty.editor, false, "Rate Card without a current Version should still keep creation on demand");
    assert.equal(empty.timelineEmpty, true, "Rate Card without Versions should show the timeline empty state");

    await navigate("rate-card/edit/1", 390, 844, true);
    await waitFor(
      "Boolean(document.querySelector('[data-rate-card-current] [data-scroll-owner=\"table\"] tbody tr'))",
      "Rate Card mobile current Version view",
    );
    const mobile = await evaluate(`({
      documentWidth: document.documentElement.scrollWidth,
      viewportWidth: window.innerWidth,
      current: Boolean(document.querySelector('[data-rate-card-current]')),
    })`);
    assert.ok(mobile.documentWidth <= mobile.viewportWidth + 1, `Rate Card mobile edit should fit its viewport: ${JSON.stringify(mobile)}`);
    assert.equal(mobile.current, true, "Rate Card mobile edit should retain the current Version view");
    return { viewFirst, editor, preview, tables, lifecycle, empty, mobile };
  }

  async function assertProviderCredentials() {
    await navigate("provider/edit/1?tab=credentials", 1440, 900, false);
    await waitFor(
      "document.querySelectorAll('tr[data-provider-credential-id]').length === 3",
      "Provider credential table rows",
    );
    const desktop = await evaluate(`(() => {
      const row = document.querySelector('tr[data-provider-credential-id]');
      const buttons = [...(row?.querySelectorAll('button') ?? [])].map((button) => button.textContent?.trim() || button.getAttribute('aria-label') || '');
      return {
        tableOwner: Boolean(document.querySelector('[data-scroll-owner="table"]')),
        buttons,
        hasCheck: buttons.some((label) => label.includes('Check')),
        hasReveal: buttons.some((label) => label.includes('Reveal')),
        hasEdit: buttons.some((label) => label.includes('Edit')),
        hasMore: Boolean(row?.querySelector('button[aria-label="More"]')),
        directDelete: buttons.some((label) => label.includes('Delete')),
        directDisable: buttons.some((label) => label.includes('Disable')),
      };
    })()`);
    assert.equal(desktop.tableOwner, true, `Provider credentials should use the shared table owner: ${JSON.stringify(desktop)}`);
    assert.equal(desktop.hasCheck, true, `Credential check should remain direct: ${JSON.stringify(desktop)}`);
    assert.equal(desktop.hasReveal, true, `Credential reveal should remain direct: ${JSON.stringify(desktop)}`);
    assert.equal(desktop.hasEdit, true, `Credential metadata edit should remain direct: ${JSON.stringify(desktop)}`);
    assert.equal(desktop.hasMore, true, `Credential secondary actions should have a More menu: ${JSON.stringify(desktop)}`);
    assert.equal(desktop.directDelete, false, `Delete should be inside More: ${JSON.stringify(desktop)}`);
    assert.equal(desktop.directDisable, false, `Enable/disable should be inside More: ${JSON.stringify(desktop)}`);

    await evaluate(`document.querySelector('tr[data-provider-credential-id] button[aria-label="More"]')?.click()`);
    await waitFor(
      "Boolean(document.querySelector('[data-slot=\"dropdown-menu-content\"][data-state=\"open\"]'))",
      "Provider credential More menu",
    );
    const menu = await evaluate(`(() => {
      const menu = document.querySelector('[data-slot="dropdown-menu-content"][data-state="open"]');
      return {
        text: menu?.textContent ?? '',
        hasDisable: menu?.textContent?.includes('Disable') ?? false,
        hasDelete: menu?.textContent?.includes('Delete') ?? false,
      };
    })()`);
    assert.equal(menu.hasDisable, true, `More should contain enable/disable: ${JSON.stringify(menu)}`);
    assert.equal(menu.hasDelete, true, `More should contain delete: ${JSON.stringify(menu)}`);

    await navigate("provider/edit/1?tab=credentials", 1440, 900, false);
    await waitFor(
      "document.querySelectorAll('tr[data-provider-credential-id]').length === 3",
      "Provider credential rows before reveal",
    );
    assert.equal(
      await clickText("tr[data-provider-credential-id='70000'] button", "Reveal"),
      true,
      "Provider credential Reveal should accept a physical click",
    );
    await waitFor(
      "Boolean([...document.querySelectorAll(\"[data-modal-layer='base'][role='dialog'] button\")].find((node) => node.textContent.trim() === 'Reveal'))",
      "Provider credential reveal confirmation",
    );
    assert.equal(
      await clickText("[data-modal-layer='base'][role='dialog'] button", "Reveal"),
      true,
      "Provider credential reveal confirmation should submit",
    );
    await waitFor(
      `document.querySelector("[data-modal-layer='base'][role='dialog'] textarea[data-slot=textarea]")?.value === ${JSON.stringify(revealedProviderKey)}`,
      "visible Provider credential plaintext",
    );
    const revealedValue = await evaluate(
      "document.querySelector(\"[data-modal-layer='base'][role='dialog'] textarea[data-slot=textarea]\")?.value ?? null",
    );
    assert.equal(
      revealedValue,
      revealedProviderKey,
      "Provider credential reveal should render the returned plaintext",
    );

    await navigate("provider/edit/1?tab=credentials", 390, 844, true);
    await waitFor(
      "Boolean(document.querySelector('article[data-provider-credential-id]'))",
      "Provider credential mobile cards",
    );
    const mobile = await evaluate(`(() => {
      const card = document.querySelector('article[data-provider-credential-id]');
      const buttons = [...(card?.querySelectorAll('button') ?? [])].map((button) => button.textContent?.trim() || button.getAttribute('aria-label') || '');
      return {
        documentWidth: document.documentElement.scrollWidth,
        viewportWidth: innerWidth,
        hasCheck: buttons.some((label) => label.includes('Check')),
        hasReveal: buttons.some((label) => label.includes('Reveal')),
        hasEdit: buttons.some((label) => label.includes('Edit')),
        hasMore: buttons.some((label) => label.includes('More')),
      };
    })()`);
    assert.ok(mobile.documentWidth <= mobile.viewportWidth + 1, `Credential mobile cards should fit their viewport: ${JSON.stringify(mobile)}`);
    assert.equal(mobile.hasCheck, true, `Mobile check should remain reachable: ${JSON.stringify(mobile)}`);
    assert.equal(mobile.hasReveal, true, `Mobile reveal should remain reachable: ${JSON.stringify(mobile)}`);
    assert.equal(mobile.hasEdit, true, `Mobile edit should remain reachable: ${JSON.stringify(mobile)}`);
    assert.equal(mobile.hasMore, true, `Mobile secondary actions should remain reachable: ${JSON.stringify(mobile)}`);
    return { desktop, menu, revealedValue, mobile };
  }

  async function assertDesktopTableContract(path, label) {
    await navigate(path, 1440, 900, false);
    await waitFor(
      "Boolean(document.querySelector(\"[data-scroll-owner='table'] tbody tr\"))",
      `${label} rows`,
    );
    const initial = await evaluate(`(() => {
      const table = document.querySelector("[data-scroll-owner='table']");
      const region = table?.closest('.app-table-region');
      const header = table?.querySelector('[data-sticky="true"]');
      const firstHeaderCell = header?.querySelector('th');
      const firstBodyCell = table?.querySelector('tbody td');
      const pagination = document.querySelector('[data-table-pagination]');
      const main = document.querySelector('[data-page-scroll-root]');
      const recordRoot = document.querySelector('[data-record-scroll-root]');
      if (!table || !region || !header || !firstHeaderCell || !firstBodyCell) return null;
      return {
        tableClientHeight: table.clientHeight,
        tableScrollHeight: table.scrollHeight,
        tableClientWidth: table.clientWidth,
        tableScrollWidth: table.scrollWidth,
        tableOverflowY: getComputedStyle(table).overflowY,
        regionOverflowX: getComputedStyle(region).overflowX,
        headerPosition: getComputedStyle(header).position,
        firstHeaderLeft: firstHeaderCell.getBoundingClientRect().left,
        firstBodyLeft: firstBodyCell.getBoundingClientRect().left,
        paginationTop: pagination?.getBoundingClientRect().top ?? null,
        mainScrollTop: main?.scrollTop ?? null,
        recordScrollTop: recordRoot?.scrollTop ?? null,
      };
    })()`);
    assert.ok(initial, `${label}: table contract nodes should exist`);
    assert.ok(initial.tableScrollHeight > initial.tableClientHeight, `${label}: table body should be constrained: ${JSON.stringify(initial)}`);
    assert.equal(initial.tableOverflowY, "auto", `${label}: table container owns vertical scroll`);
    assert.notEqual(initial.regionOverflowX, "auto", `${label}: region must not own horizontal scroll`);
    assert.equal(initial.headerPosition, "sticky", `${label}: header should be sticky`);
    assert.ok(Math.abs(initial.firstHeaderLeft - initial.firstBodyLeft) <= 1, `${label}: header and body columns should align: ${JSON.stringify(initial)}`);

    const scrolled = await evaluate(`(() => {
      const table = document.querySelector("[data-scroll-owner='table']");
      const region = table?.closest('.app-table-region');
      const header = table?.querySelector('[data-sticky="true"]');
      const pagination = document.querySelector('[data-table-pagination]');
      if (!table || !region || !header) return null;
      table.scrollTop = table.scrollHeight;
      table.scrollLeft = Math.max(0, table.scrollWidth - table.clientWidth);
      const tableRect = table.getBoundingClientRect();
      const headerRect = header.getBoundingClientRect();
      return {
        scrollTop: table.scrollTop,
        scrollLeft: table.scrollLeft,
        regionScrollTop: region.scrollTop,
        regionScrollLeft: region.scrollLeft,
        headerTop: headerRect.top,
        tableTop: tableRect.top,
        tableBottom: tableRect.bottom,
        headerBottom: headerRect.bottom,
        firstHeaderLeft: header.querySelector('th')?.getBoundingClientRect().left ?? null,
        firstBodyLeft: table.querySelector('tbody td')?.getBoundingClientRect().left ?? null,
        paginationTop: pagination?.getBoundingClientRect().top ?? null,
        mainScrollTop: document.querySelector('[data-page-scroll-root]')?.scrollTop ?? null,
        recordScrollTop: document.querySelector('[data-record-scroll-root]')?.scrollTop ?? null,
      };
    })()`);
    assert.ok(scrolled, `${label}: scroll measurements should exist`);
    assert.ok(scrolled.scrollTop > 0, `${label}: table scrollTop should advance`);
    assert.equal(scrolled.regionScrollTop, 0, `${label}: wrapper must not scroll vertically`);
    assert.equal(scrolled.regionScrollLeft, 0, `${label}: wrapper must not scroll horizontally`);
    assert.ok(scrolled.headerTop >= scrolled.tableTop - 1, `${label}: sticky header must stay in table region`);
    assert.ok(scrolled.headerBottom <= scrolled.tableBottom + 1, `${label}: sticky header must stay visible`);
    assert.ok(Math.abs(scrolled.firstHeaderLeft - scrolled.firstBodyLeft) <= 1, `${label}: scrolled header and body columns should align: ${JSON.stringify(scrolled)}`);
    if (initial.paginationTop !== null && scrolled.paginationTop !== null) {
      assert.ok(Math.abs(scrolled.paginationTop - initial.paginationTop) <= 1, `${label}: pagination must stay outside table scrolling: ${JSON.stringify({ initial, scrolled })}`);
    }
    return { initial, scrolled };
  }

  async function assertRateCardStates() {
    await setMode("delay");
    await navigate("rate-card", 1440, 900, false);
    await waitFor(
      "Boolean(document.querySelector('[aria-label=\"Rate Card filters\"]')) && document.body.innerText.includes('Loading')",
      "Rate Card loading toolbar",
      4_000,
    );
    await setMode("error");
    await navigate("rate-card", 1440, 900, false);
    await waitFor(
      "Boolean(document.querySelector('[aria-label=\"Rate Card filters\"]')) && document.body.innerText.includes('Retry')",
      "Rate Card error toolbar",
    );
    await setMode("empty");
    await navigate("rate-card", 1440, 900, false);
    await waitFor(
      "Boolean(document.querySelector('[aria-label=\"Rate Card filters\"]')) && document.body.innerText.includes('No Rate Cards')",
      "Rate Card empty toolbar",
    );
    await setMode("ready");
  }

  async function assertRateCardFilters() {
    await setMode("ready");
    await navigate("rate-card", 1280, 720, false);
    await waitFor(
      "Boolean(document.querySelector('[aria-label=\"Rate Card filters\"]') && document.querySelector('[data-scroll-owner=\"table\"] tbody tr'))",
      "Rate Card filter controls",
    );
    const initial = await evaluate(`(() => ({
      sectionHeight: document.querySelector('[aria-label="Rate Card filters"]')?.getBoundingClientRect().height ?? 0,
      advanced: Boolean(document.querySelector('[data-rate-card-advanced]')),
      apply: Boolean(document.querySelector('[data-rate-card-apply]')),
      advancedInputsInitiallyHidden: !document.querySelector('#rate-card-model-id'),
    }))()`);
    assert.ok(initial.sectionHeight > 0, `Rate Card filter toolbar should be measurable: ${JSON.stringify(initial)}`);
    assert.equal(initial.advanced, true, `Rate Card should expose secondary filters: ${JSON.stringify(initial)}`);
    assert.equal(initial.apply, true, `Rate Card should expose explicit draft apply: ${JSON.stringify(initial)}`);

    const beforeDraft = rateCardQueries.length;
    const textDraft = await typeInto('#rate-card-search', 'draft card');
    assert.equal(textDraft, "draft card", `text draft should be editable: ${JSON.stringify(textDraft)}`);
    await delay(350);
    assert.equal(rateCardQueries.length, beforeDraft, "typing a text filter must not submit before Apply");
    await evaluate("document.querySelector('[data-rate-card-apply]')?.click()");
    const queryDeadline = Date.now() + 2_000;
    while (Date.now() < queryDeadline && !rateCardQueries.slice(beforeDraft).some((query) => new URLSearchParams(query).get("name") === "draft card")) {
      await delay(50);
    }
    assert.ok(rateCardQueries.slice(beforeDraft).some((query) => new URLSearchParams(query).get("name") === "draft card"), "Apply should submit the text draft");

    await evaluate("document.querySelector('[data-rate-card-advanced] [data-slot=\"collapsible-trigger\"]')?.click()");
    await waitFor("Boolean(document.querySelector('#rate-card-model-id'))", "Rate Card advanced filters");
    const beforeFeature = rateCardQueries.length;
    await evaluate("document.querySelector('#rate-card-feature-HAS_FUTURE')?.scrollIntoView({ block: 'center' })");
    await waitFor(`(() => {
      const node = document.querySelector('#rate-card-feature-HAS_FUTURE');
      const rect = node?.getBoundingClientRect();
      if (!node || !rect) return false;
      return document.elementFromPoint(rect.left + rect.width / 2, rect.top + rect.height / 2)
        ?.closest('[role="checkbox"]') === node;
    })()`, "Rate Card version feature hit target");
    const featureBefore = await evaluate(`(() => {
      const node = document.querySelector('#rate-card-feature-HAS_FUTURE');
      const rect = node?.getBoundingClientRect();
      const hit = rect ? document.elementFromPoint(rect.left + rect.width / 2, rect.top + rect.height / 2) : null;
      return {
        state: node?.getAttribute('data-state') ?? null,
        tag: node?.tagName ?? null,
        pointerEvents: node ? getComputedStyle(node).pointerEvents : null,
        disabled: node?.hasAttribute('disabled') ?? null,
        html: node?.outerHTML.slice(0, 500) ?? null,
        rect: rect ? { left: rect.left, top: rect.top, width: rect.width, height: rect.height } : null,
        hitId: hit?.id ?? null,
        hitRole: hit?.getAttribute('role') ?? null,
        hitTag: hit?.tagName ?? null,
        hitClass: hit?.getAttribute('class') ?? null,
        hitCheckboxId: hit?.closest('[role="checkbox"]')?.id ?? null,
      };
    })()`);
    assert.equal(
      await clickSelector("#rate-card-feature-HAS_FUTURE"),
      true,
      "version feature checkbox should accept a physical click",
    );
    const featureDeadline = Date.now() + 2_000;
    while (
      Date.now() < featureDeadline
      && !rateCardQueries.slice(beforeFeature).some((query) =>
        new URLSearchParams(query).getAll("version_feature").includes("HAS_FUTURE"))
    ) {
      await delay(50);
    }
    const featureQuery = rateCardQueries.slice(beforeFeature).find((query) =>
      new URLSearchParams(query).getAll("version_feature").includes("HAS_FUTURE"));
    const featureAfter = await evaluate(`({
      state: document.querySelector('#rate-card-feature-HAS_FUTURE')?.getAttribute('data-state') ?? null,
      href: location.href,
    })`);
    assert.ok(featureQuery, `version feature checkbox should apply immediately: ${JSON.stringify({ featureBefore, featureAfter, queries: rateCardQueries.slice(beforeFeature) })}`);
    assert.equal(
      await evaluate("document.querySelector('#rate-card-feature-HAS_FUTURE')?.getAttribute('data-state')"),
      "checked",
      "route-backed version feature checkbox should remain controlled",
    );
    const numericDraft = await typeInto('#rate-card-model-id', '42');
    assert.equal(numericDraft, "42", `numeric draft should be editable: ${JSON.stringify(numericDraft)}`);
    await delay(100);
    const beforeModelId = rateCardQueries.length;
    await evaluate("document.querySelector('[data-rate-card-apply]')?.click()");
    const afterClick = await evaluate(`({
      value: document.querySelector('#rate-card-model-id')?.value ?? '',
      alert: document.querySelector('[role="alert"]')?.textContent ?? '',
      href: location.href,
    })`);
    const modelDeadline = Date.now() + 2_000;
    while (Date.now() < modelDeadline && !rateCardQueries.slice(beforeModelId).some((query) => new URLSearchParams(query).get("model_id") === "42")) {
      await delay(50);
    }
    const modelQuery = rateCardQueries.slice(beforeModelId).find((query) => new URLSearchParams(query).get("model_id") === "42");
    assert.ok(modelQuery, `Apply should submit the numeric draft: ${JSON.stringify({ afterClick, queries: rateCardQueries.slice(beforeModelId) })}`);
    const afterModel = await evaluate(`(() => ({
      name: document.querySelector('#rate-card-search')?.value ?? '',
      modelId: document.querySelector('#rate-card-model-id')?.value ?? '',
    }))()`);
    assert.equal(afterModel.name, "draft card", "enum and numeric changes must preserve the text draft");
    assert.equal(afterModel.modelId, "42", "the numeric draft must remain visible after reload");

    assert.equal(await clickSelector('#rate-card-model-kind-filter'), true, "model kind trigger should be clickable");
    await waitFor("[...document.querySelectorAll('[data-slot=\"select-item\"]')].some((node) => node.textContent?.includes('Embedding'))", "Rate Card model kind options");
    assert.equal(await clickText('[data-slot="select-item"]', 'Embedding'), true, "model kind option should be clickable");
    const enumDeadline = Date.now() + 2_000;
    while (Date.now() < enumDeadline && !rateCardQueries.slice(beforeModelId).some((query) => new URLSearchParams(query).get("model_kind") === "EMBEDDING")) {
      await delay(50);
    }
    const enumQuery = rateCardQueries.slice(beforeModelId).find((query) => new URLSearchParams(query).get("model_kind") === "EMBEDDING");
    const enumState = await evaluate("({ href: location.href, trigger: document.querySelector('#rate-card-model-kind-filter')?.textContent ?? '', items: [...document.querySelectorAll('[data-slot=\"select-item\"]')].map((node) => node.textContent?.trim()).filter(Boolean) })");
    assert.ok(enumQuery, `enum filters should apply immediately: ${JSON.stringify({ enumState, queries: rateCardQueries.slice(beforeModelId) })}`);

    await navigate("rate-card", 390, 844, true);
    await waitFor("Boolean(document.querySelector('[aria-label=\"Rate Card filters\"]'))", "Rate Card mobile filter toolbar");
    const mobile = await evaluate(`({
      documentWidth: document.documentElement.scrollWidth,
      viewportWidth: innerWidth,
      applyWidth: document.querySelector('[data-rate-card-apply]')?.getBoundingClientRect().width ?? 0,
    })`);
    assert.ok(mobile.documentWidth <= mobile.viewportWidth + 1, `Rate Card filters must fit mobile: ${JSON.stringify(mobile)}`);
    return { initial, afterModel, mobile, submitted: { text: true, numeric: true, enum: true, versionFeature: true } };
  }

  async function assertMobileActions(path, label, bodyText, tailText = null) {
    await navigate(path, 390, 844, true);
    await waitFor(`document.body?.innerText.includes(${JSON.stringify(bodyText)})`, `${label} mobile content`);
    const state = await evaluate(`(() => ({
      documentWidth: document.documentElement.scrollWidth,
      viewportWidth: innerWidth,
      visibleButtons: [...document.querySelectorAll('button')].filter((node) => {
        const rect = node.getBoundingClientRect();
        const style = getComputedStyle(node);
        return style.display !== 'none' && style.visibility !== 'hidden' && rect.width > 0 && rect.height > 0;
      }).length,
      pageScrollTop: document.querySelector('[data-page-scroll-root]')?.scrollTop ?? null,
    }))()`);
    assert.ok(state.documentWidth <= state.viewportWidth + 1, `${label}: mobile page must not overflow horizontally: ${JSON.stringify(state)}`);
    assert.ok(state.visibleButtons > 0, `${label}: mobile actions must remain reachable`);
    assert.equal(state.pageScrollTop, 0, `${label}: initial mobile page scroll should be stable`);
    if (tailText !== null) {
      await waitFor(
        `[...document.querySelectorAll('h2,h3')].some((node) => node.textContent?.trim() === ${JSON.stringify(tailText)})`,
        `${label} mobile tail card`,
      );
      const scrolled = await evaluate(`(async () => {
        const root = document.querySelector('[data-page-scroll-root]');
        if (!root) return null;
        root.scrollTop = root.scrollHeight;
        await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
        const cards = [...document.querySelectorAll('.app-section article')]
          .filter((node) => getComputedStyle(node).display !== 'none');
        const tail = cards.at(-1);
        const rootRect = root.getBoundingClientRect();
        const tailRect = tail?.getBoundingClientRect();
        return {
          scrollTop: root.scrollTop,
          scrollHeight: root.scrollHeight,
          clientHeight: root.clientHeight,
          tailTop: tailRect?.top ?? null,
          tailBottom: tailRect?.bottom ?? null,
          tailText: tail?.textContent?.trim().slice(0, 80) ?? null,
          rootTop: rootRect.top,
          rootBottom: rootRect.bottom,
        };
      })()`);
      assert.ok(scrolled, `${label}: mobile scroll root should exist`);
      assert.ok(scrolled.scrollHeight > scrolled.clientHeight, `${label}: card list should extend beyond the mobile viewport: ${JSON.stringify(scrolled)}`);
      assert.ok(scrolled.scrollTop > 0, `${label}: mobile page scroll should reach later cards: ${JSON.stringify(scrolled)}`);
      assert.ok(
        scrolled.tailTop !== null
          && scrolled.tailBottom !== null
          && scrolled.tailTop >= scrolled.rootTop - 1
          && scrolled.tailBottom <= scrolled.rootBottom + 1,
        `${label}: final mobile card should become visible after scrolling: ${JSON.stringify(scrolled)}`,
      );
      state.scrolled = scrolled;
    }
    return state;
  }

  await navigate("login", 1440, 900, false);
  await waitFor("Boolean(document.querySelector('[autocomplete=\"current-password\"]'))", "TOTP login password stage");
  await typeInto('[autocomplete="current-password"]', "fixture-password");
  await evaluate("document.querySelector('form button[type=submit]')?.click()");
  await waitFor("Boolean(document.querySelector('input[name=totp]'))", "TOTP login challenge");
  const pastedTotp = await evaluate(`(() => {
    const input = document.querySelector('input[name="totp"]');
    if (!input) return false;
    input.focus();
    const data = new DataTransfer();
    data.setData('text/plain', '123456');
    input.dispatchEvent(new ClipboardEvent('paste', { bubbles: true, cancelable: true, clipboardData: data }));
    return true;
  })()`);
  assert.equal(pastedTotp, true, "TOTP input should accept a browser paste event");
  await waitFor("[...document.querySelectorAll('input')].map((input) => input.value).filter((value) => /^\\d$/.test(value)).join('') === '123456'", "TOTP paste fill");
  assert.equal(
    await evaluate(`(() => {
      const inputs = [...document.querySelectorAll('input[aria-label^="pin input"]')];
      inputs[2]?.focus();
      return inputs.length;
    })()`),
    6,
    "TOTP should render six editable slots",
  );
  await cdp.send("Input.dispatchKeyEvent", { type: "keyDown", key: "Backspace", code: "Backspace" });
  await cdp.send("Input.dispatchKeyEvent", { type: "keyUp", key: "Backspace", code: "Backspace" });
  await cdp.send("Input.insertText", { text: "9" });
  await waitFor(
    "[...document.querySelectorAll('input[aria-label^=\"pin input\"]')].map((input) => input.value).join('') === '129456'",
    "TOTP middle-slot keyboard edit",
  );
  const otpEditEvidence = await evaluate(`({
    slots: [...document.querySelectorAll('input[aria-label^="pin input"]')].map((input) => input.value).join(''),
    counter: document.body?.innerText.includes('6/6') ?? false,
  })`);
  assert.deepEqual(
    otpEditEvidence,
    { slots: "129456", counter: true },
    `TOTP middle-slot edit must preserve following digits: ${JSON.stringify(otpEditEvidence)}`,
  );
  await evaluate(`(() => {
    const input = document.querySelector('input[name="totp"]');
    if (!input) return false;
    input.focus();
    const data = new DataTransfer();
    data.setData('text/plain', '123456');
    input.dispatchEvent(new ClipboardEvent('paste', { bubbles: true, cancelable: true, clipboardData: data }));
    return true;
  })()`);
  await waitFor("[...document.querySelectorAll('input[aria-label^=\"pin input\"]')].map((input) => input.value).join('') === '123456'", "TOTP reset paste fill");
  const otpEvidence = await evaluate(`({
    valueLength: [...document.querySelectorAll('input')].map((input) => input.value).filter((value) => /^\\d$/.test(value)).join('').length,
    counter: document.body?.innerText.includes('6/6') ?? false,
  })`);
  assert.equal(otpEvidence.valueLength, 6, `TOTP paste should fill six digits: ${JSON.stringify(otpEvidence)}`);
  await evaluate("document.querySelector('form button[type=submit]')?.click()");
  await waitFor("document.body?.innerText.includes('Top spend')", "TOTP login completion");

  if (process.argv.includes("--r103-only")) {
    projectionMode = "READY";
    projectionReadyAt = null;
    console.log(JSON.stringify({ providerGenerationPolicy: await assertProviderGenerationPolicy(), currentFrozenPolicy: await assertCurrentFrozenPolicy() }, null, 2));
  } else {
  const costAnalysisRecoveryEvidence = await assertManualCostAnalysisRecovery();

  await setMode("ready");
  const mainListMatrix = [
    { path: "provider", label: "Provider", bodyText: "Provider 1", tailText: "Provider 44" },
    { path: "model", label: "Model", bodyText: "Model 1", tailText: "Model 44" },
    { path: "logical-model", label: "Logical Model", bodyText: "Logical Model 1", tailText: "Logical Model 44" },
    { path: "api_key", label: "API KEY", bodyText: "API key 1" },
    { path: "record", label: "Record", bodyText: "gpt-4o" },
    { path: "rate-card", label: "Rate Card", bodyText: "Operational rate card", tailText: "Operational rate card 20" },
    { path: "pricing-adjustment", label: "Pricing Adjustment", bodyText: "Adjustment 1", tailText: "Adjustment 20" },
  ];
  const desktopEvidence = {};
  for (const entry of mainListMatrix) {
    desktopEvidence[entry.label] = await assertDesktopTableContract(entry.path, entry.label);
  }
  await assertRateCardStates();
  const rateCardFilters = await assertRateCardFilters();
  for (const entry of mainListMatrix) {
    await assertMobileActions(entry.path, entry.label, entry.bodyText, entry.tailText);
  }

  const embeddedEvidence = {
    dashboard: await assertEmbeddedTables("dashboard", "Dashboard", { minimumTables: 1, minimumRows: 12 }),
    dashboardConsumption: await assertDashboardConsumption(),
    apiKeyConsumption: await assertApiKeyConsumption(),
    dashboardMobile: await assertMobileActions("dashboard", "Dashboard", "Top spend"),
    recordOverview: await assertRecordOverview(1440, 900, false),
    recordOverviewMobile: await assertRecordOverview(390, 844, true),
    recordDiagnostics: await assertRecordDiagnostics(),
    recordPayload: await assertRecordPayload(),
    fx: await (async () => {
      await navigate("settings#fx-rate", 1440, 900, false);
      await waitFor("Boolean(document.querySelector('#fx-rate button'))", "FX settings entry");
      await evaluate("document.querySelector('#fx-rate button')?.click()");
      await waitFor("Boolean(document.querySelector(\"[data-scroll-owner='table'] tbody tr\"))", "FX facts rows");
      await waitFor("Boolean(document.querySelector('[data-fx-current-rates] [data-fx-pair=\"CNY\"] [data-fx-current-decimal]'))", "FX current rates");
      const current = await evaluate(`(() => ({
        pairCount: document.querySelectorAll('[data-fx-current-rates] [data-fx-pair]').length,
        historyClosed: document.querySelector('[data-fx-history-trigger="CNY"]')?.closest('[data-slot="collapsible"]')?.querySelector('[data-slot="collapsible-content"]')?.getAttribute('data-state') === 'closed',
        backfill: Boolean(document.querySelector('[data-fx-usd-backfill] [data-fx-backfill-scanned]')),
        backfillStatus: document.querySelector('[data-fx-usd-backfill] [data-slot="badge"]')?.textContent?.trim() ?? '',
        dialogWidth: document.querySelector('[data-slot="dialog-content"]')?.getBoundingClientRect().width ?? 0,
      }))()`);
      assert.equal(current.pairCount, 4, `FX current panel should show all four pairs: ${JSON.stringify(current)}`);
      assert.equal(current.historyClosed, true, `FX history should start collapsed per pair: ${JSON.stringify(current)}`);
      assert.equal(current.backfill, true, `FX page should show the backfill status: ${JSON.stringify(current)}`);
      assert.equal(current.backfillStatus, "Completed", `FX backfill fixture should show its terminal status: ${JSON.stringify(current)}`);
      assert.ok(current.dialogWidth > 700, `FX settings dialog should use the wide desktop breakpoint: ${JSON.stringify(current)}`);

      await clickSelector('[data-fx-history-trigger="CNY"]');
      await waitFor("Boolean(document.querySelector('[data-fx-pair=\"CNY\"] [data-slot=\"collapsible-content\"][data-state=\"open\"] li'))", "FX current history");
      const exact = await clickSelector('[data-fx-pair="CNY"] [data-fx-current-decimal]');
      assert.equal(exact, true, "FX current value should be an interactive exact-ratio trigger");
      await waitFor("Boolean(document.querySelector('[data-slot=\"popover-content\"]'))", "FX exact ratio popover");
      const details = await evaluate(`({
        ratio: document.querySelector('[data-slot="popover-content"]')?.textContent?.includes('700000 / 100000') ?? false,
        factHref: [...document.querySelectorAll('[data-fx-fact-link]')].map((node) => node.getAttribute('href')).find((href) => href?.includes('fact_id=70000')) ?? null,
        historyRows: document.querySelectorAll('[data-fx-pair="CNY"] [data-slot="collapsible-content"][data-state="open"] li').length,
      })`);
      assert.equal(details.ratio, true, `FX exact ratio should remain lossless: ${JSON.stringify(details)}`);
      assert.match(details.factHref ?? "", /fact_id=70000/, `FX current value should deep-link its fact: ${JSON.stringify(details)}`);
      assert.equal(details.historyRows, 5, `FX pair should expose five recent facts: ${JSON.stringify(details)}`);

      await clickSelector('[data-fx-pair="CNY"] [data-fx-current-decimal]');
      const backfillClicked = await evaluate(`(() => {
        const button = [...document.querySelectorAll('[data-fx-usd-backfill] button')]
          .find((node) => node.textContent?.includes('Run again'));
        button?.click();
        return Boolean(button);
      })()`);
      assert.equal(backfillClicked, true, "FX backfill should expose a retryable run action");
      await waitFor("document.querySelector('[data-fx-usd-backfill]')?.innerText.includes('Tracking run')", "FX backfill running state");
      const afterStart = await evaluate(`({
        running: document.querySelector('[data-fx-usd-backfill]')?.innerText.includes('Running') ?? false,
        documentWidth: document.documentElement.scrollWidth,
        viewportWidth: innerWidth,
      })`);
      assert.equal(afterStart.running, true, `FX backfill should show the running state after start: ${JSON.stringify(afterStart)}`);
      assert.ok(afterStart.documentWidth <= afterStart.viewportWidth + 1, `FX desktop dialog should not overflow: ${JSON.stringify(afterStart)}`);
      const fxTable = await embeddedTableMetrics();

      await navigate("settings#fx-rate", 390, 844, true);
      await waitFor("Boolean(document.querySelector('#fx-rate button'))", "FX mobile settings entry");
      await evaluate("document.querySelector('#fx-rate button')?.click()");
      await waitFor("Boolean(document.querySelector('[data-fx-current-rates] [data-fx-pair=\"CNY\"]'))", "FX mobile current rates");
      const mobile = await evaluate(`({
        documentWidth: document.documentElement.scrollWidth,
        viewportWidth: innerWidth,
        current: Boolean(document.querySelector('[data-fx-current-rates] [data-fx-pair="CNY"]')),
      })`);
      assert.ok(mobile.documentWidth <= mobile.viewportWidth + 1, `FX mobile dialog should fit its viewport: ${JSON.stringify(mobile)}`);
      assert.equal(mobile.current, true, "FX mobile dialog should retain current rates");
      return { table: fxTable, current, details, afterStart, mobile };
    })(),
    providerChannel: await (async () => {
      const inspect = async (width, height, mobile) => {
        await navigate("provider/edit/1?tab=basic", width, height, mobile);
        await waitFor(
          "document.body?.innerText.includes('Channel connection') && document.body?.innerText.includes('Chat Completions')",
          `Provider Channel ${mobile ? "mobile" : "desktop"} content`,
        );
        return evaluate(`({
          documentWidth: document.documentElement.scrollWidth,
          viewportWidth: innerWidth,
          channel: document.body?.innerText.includes('OpenAI-compatible') ?? false,
          api: document.body?.innerText.includes('Chat Completions') ?? false,
          legacyTab: [...document.querySelectorAll('[role="tab"]')].some((node) => node.textContent?.trim() === 'Sources'),
        })`);
      };
      const desktop = await inspect(1440, 900, false);
      const mobile = await inspect(390, 844, true);
      assert.equal(desktop.channel && desktop.api && mobile.channel && mobile.api, true, `Provider Channel configuration should be visible: ${JSON.stringify({ desktop, mobile })}`);
      assert.equal(desktop.legacyTab || mobile.legacyTab, false, "Provider edit must not expose the retired Sources tab");
      assert.ok(mobile.documentWidth <= mobile.viewportWidth + 1, `Provider Channel mobile form must fit: ${JSON.stringify(mobile)}`);
      return { desktop, mobile };
    })(),
    providerGenerationPolicy: await assertProviderGenerationPolicy(),
    currentFrozenPolicy: await assertCurrentFrozenPolicy(),
    providerModels: await assertEmbeddedTables("provider/edit/1?tab=models", "Provider Model", { minimumRows: 44 }),
    providerCredentials: await assertProviderCredentials(),
    rateCard: await assertRateCardEmbeddedTables(),
    rateCardFilters,
  };

  await navigate("dashboard", 1440, 900, false);
  await evaluate(`localStorage.setItem("lang", "zh")`);
  await cdp.send("Page.navigate", { url: `http://127.0.0.1:${appPort}/ai/manager/ui/dashboard` });
  await waitFor("document.title.includes('仪表盘') && document.body?.innerText.includes('仪表盘')", "Chinese dashboard locale");
  const localeEvidence = await evaluate(`({
    title: document.title,
    dashboardLabel: document.body?.innerText.includes('仪表盘') ?? false,
    documentWidth: document.documentElement.scrollWidth,
    viewportWidth: innerWidth,
  })`);
  assert.equal(localeEvidence.dashboardLabel, true, `Chinese locale should render translated navigation: ${JSON.stringify(localeEvidence)}`);
  assert.ok(localeEvidence.documentWidth <= localeEvidence.viewportWidth + 1, `Chinese locale should not overflow the desktop viewport: ${JSON.stringify(localeEvidence)}`);

  console.log(JSON.stringify({
    passed: true,
    checks: [
      "all seven main lists own vertical and horizontal scrolling in the table container",
      "sticky table headers remain inside the same table scroll container",
      "headers and first body columns remain aligned while all main lists scroll",
      "pagination stays outside table scrolling on pages that have pagination",
      "Rate Card loading, error, and empty states retain the filter toolbar",
      "Rate Card keeps text and numeric drafts behind explicit Apply, applies enum and version-feature filters immediately, and keeps secondary filters compact and mobile-safe",
      "all seven main lists fit the mobile viewport, and every mobile card list can scroll to its final card",
      "Dashboard, FX, Provider edit, and Rate Card embedded table regions own their local scroll",
      "Provider credentials keep check/reveal/edit direct, render revealed plaintext, and move enable/disable/delete into More on desktop and mobile",
      "Cost Analysis upgrade recovery prompts once, starts only from Settings confirmation, and restores Dashboard summaries",
      "Dashboard monetary totals, chart series, and Cost Top 5 show original currencies while USD remains an ordering key",
      "API key list and detail show exact account-currency COST_DEBIT consumption with presets, trend, and settlement coverage",
      "Dashboard usage evidence remains visible without quantity or coverage badges",
      "Record overview keeps input/output, TTFT, original/USD/account amount views, and mobile drawer fit",
      "embedded long-table headers remain sticky and border wrappers remain non-scrolling",
      "Rate Card edit shows the current Version first, opens editor and preview on demand, collapses history, and fits the mobile viewport",
      "Payload controls and results remain independently scrollable on mobile",
      "TOTP login accepts a six-digit paste, preserves middle-slot keyboard edits, and completes the challenge",
      "English and Chinese locales render the Dashboard without desktop overflow",
    ],
    evidence: desktopEvidence,
    embeddedEvidence,
    costAnalysisRecoveryEvidence,
    otpEvidence,
    localeEvidence,
  }, null, 2));
  }
} catch (error) {
  console.error(error);
  console.error("Provider fixture requests", JSON.stringify({ writes: providerWrites, previews: providerPreviews }));
  if (chromeStderr) console.error(chromeStderr.slice(-4_000));
  process.exitCode = 1;
} finally {
  cdp?.close();
  chrome.kill("SIGTERM");
  await new Promise((resolve) => server.close(resolve));
  rmSync(temporaryRoot, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
}
