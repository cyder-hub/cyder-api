import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { createServer } from "node:http";
import {
  mkdtempSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, extname, join, normalize } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const distRoot = join(here, "..", "..", "dist");
const chromeBinary = process.env.CHROME_BIN || "/usr/bin/google-chrome";
const chromeProfile = mkdtempSync(join(tmpdir(), "cyder-r52-chrome-"));
const ownedScreenshotRoot = process.env.CYDER_R52_SCREENSHOT_ROOT
  ? null
  : mkdtempSync(join(tmpdir(), "cyder-r52-screenshots-"));
const screenshotRoot =
  process.env.CYDER_R52_SCREENSHOT_ROOT || ownedScreenshotRoot;
const screenshots = {
  desktopDirect: join(screenshotRoot, "cyder-r52-ui-desktop-direct.png"),
  desktopImpact: join(screenshotRoot, "cyder-r52-ui-desktop-impact.png"),
  desktopCommitted: join(screenshotRoot, "cyder-r52-ui-desktop-committed.png"),
  mobileQuick: join(screenshotRoot, "cyder-r52-ui-mobile-quick.png"),
  mobileImpact: join(screenshotRoot, "cyder-r52-ui-mobile-impact.png"),
  mobileZh: join(screenshotRoot, "cyder-r52-ui-mobile-zh.png"),
  desktopAvailability: join(screenshotRoot, "cyder-r54-availability-desktop.png"),
  desktopRecordDeleted: join(screenshotRoot, "cyder-r54-record-deleted-desktop.png"),
  desktopCostRebuild: join(screenshotRoot, "cyder-r54-cost-rebuild-desktop.png"),
  mobileAvailability: join(screenshotRoot, "cyder-r54-availability-mobile.png"),
  mobileCostDeleted: join(screenshotRoot, "cyder-r54-cost-deleted-mobile.png"),
};

const now = 1_788_000_000_000;
const channelType = "OPENAI";
const channelConfig = {
  channel_type: channelType,
  config: { base_url_override: null, use_proxy: false },
};
const channelSummary = (providerId, modelKind, modelEnabled, directAccessEnabled) => ({
  provider_id: providerId,
  channel_type: channelType,
  provider_enabled: providerId === 7,
  model_enabled: modelEnabled,
  direct_access_enabled: directAccessEnabled,
  model_kind: modelKind,
  operation: "GENERATION",
  executable: providerId === 7 && modelEnabled,
  failure: providerId === 7 && modelEnabled ? null : "DISABLED",
  candidate_apis: [
    {
      api_id: "chat_completions",
      request_contract: "CHAT_COMPLETIONS",
      supports_streaming: true,
    },
  ],
});
const providers = [
  {
    id: 7,
    provider_key: "openai-main",
    name: "OpenAI Main",
    is_enabled: true,
    channel_type: channelType,
    balance_query_available: false,
  },
  {
    id: 8,
    provider_key: "standby",
    name: "Standby Provider",
    is_enabled: false,
    channel_type: channelType,
    balance_query_available: false,
  },
];
const models = [
  {
    id: 11,
    provider_id: 7,
    provider_key: "openai-main",
    provider_name: "OpenAI Main",
    revision: 1,
    current_version_id: 111,
    public_name: "gpt-4o",
    upstream_model_name: "gpt-4o-2024-11-20",
    model_kind: "CHAT",
    billing_mode: "FREE",
    billing_readiness: "FREE",
    channel: channelSummary(7, "CHAT", true, true),
    rate_card: null,
    is_enabled: true,
    direct_access_enabled: true,
  },
  {
    id: 12,
    provider_id: 8,
    provider_key: "standby",
    provider_name: "Standby Provider",
    revision: 1,
    current_version_id: 112,
    public_name: "gpt-4o-next",
    upstream_model_name: "gpt-4o-next",
    model_kind: "CHAT",
    billing_mode: "FREE",
    billing_readiness: "FREE",
    channel: channelSummary(8, "CHAT", false, false),
    rate_card: null,
    is_enabled: false,
    direct_access_enabled: false,
  },
];

function modelDetail(model) {
  return {
    model: {
      id: model.id,
      provider_id: model.provider_id,
      revision: model.revision,
      current_version_id: model.current_version_id,
      public_name: model.public_name,
      upstream_model_name: model.upstream_model_name,
      model_kind: model.model_kind,
      billing_mode: model.billing_mode,
      deleted_at: null,
      is_enabled: model.is_enabled,
      direct_access_enabled: model.direct_access_enabled,
      created_at: now,
      updated_at: now,
    },
    request_patch_variants: [],
    channel: model.channel,
    rate_card: null,
    billing_readiness: model.billing_readiness,
  };
}

function providerDetail(provider) {
  return {
    provider: {
      id: provider.id,
      provider_key: provider.provider_key,
      name: provider.name,
      is_enabled: provider.is_enabled,
      deleted_at: null,
      created_at: now,
      updated_at: now,
      credential_selection_mode: "RANDOM",
      channel_type: channelType,
      config_structure_version: 1,
      channel_config: channelConfig,
    },
    models: models
      .filter((model) => model.provider_id === provider.id)
      .map(modelDetail),
    provider_credentials: [],
    request_patch_variants: [],
  };
}

function logicalDetail() {
  const target = models.find((model) => model.id === state.logicalTargetId) ?? models[0];
  const provider = providers.find((item) => item.id === target.provider_id);
  return {
    logical_model: {
      id: 41,
      current_version_id: 141,
      public_name: "stable-chat",
      description: "Stable public chat name",
      model_kind: "CHAT",
      target_model_id: target.id,
      is_enabled: true,
      revision: state.logicalRevision,
      deleted_at: null,
      created_at: now,
      updated_at: now,
    },
    target: {
      id: target.id,
      provider_id: target.provider_id,
      public_name: target.public_name,
      upstream_model_name: target.upstream_model_name,
      model_kind: target.model_kind,
      is_enabled: target.is_enabled,
      provider: {
        id: provider.id,
        provider_key: provider.provider_key,
        name: provider.name,
        is_enabled: provider.is_enabled,
      },
    },
  };
}

const creditAccount = {
  id: 191,
  currency_code: "USD",
  status: "OPEN",
  revision: 1,
  balance_revision: 0,
  available_amount_micros: 1_000_000,
  available_sub_micro_nonzero: false,
  consumed_amount_micros: 0,
  consumed_sub_micro_nonzero: false,
  is_negative: false,
  unknown_exposure_count: 0,
  in_flight_count: 0,
  replenishment_plan_revision: null,
  next_replenishment_at: null,
};
const apiKey = {
  id: 91,
  current_version_id: 191,
  credential_id: 291,
  revision: 1,
  can_reveal: false,
  key_prefix: "cyder",
  key_last4: "r52k",
  name: "ops-key",
  description: "Lifecycle impact fixture",
  default_action: "ALLOW",
  is_enabled: true,
  expires_at: null,
  rate_limit_rpm: null,
  max_concurrent_requests: null,
  quota_daily_requests: null,
  quota_daily_tokens: null,
  quota_monthly_tokens: null,
  credit_account: creditAccount,
  created_at: now,
  updated_at: now,
};
const runtime = {
  api_key_id: apiKey.id,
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
};

const state = {
  requests: [],
  browserErrors: [],
  logicalRevision: 3,
  logicalTargetId: 11,
  quickMode: "CREATED",
  targetApplyMode: "STALE_ONCE",
  providerApplyMode: "COMMITTED",
  availabilityMode: "SUCCESS",
  costMode: "READY",
};

const freshness = () => ({
  source_watermark_at: now - 1_000,
  projected_watermark_at: now - 1_000,
  freshness_lag_ms: 0,
  generated_at: now,
});

function availabilityData(apiKeyId) {
  const target = models.find((model) => model.id === state.logicalTargetId) ?? models[0];
  const provider = providers.find((item) => item.id === target.provider_id);
  const keyed = apiKeyId === apiKey.id;
  return {
    evaluated_at: now,
    logical_model: {
      id: 41,
      name: "stable-chat",
      model_kind: "CHAT",
      target_model_id: target.id,
      is_enabled: true,
      revision: state.logicalRevision,
    },
    target: {
      target_model_id: target.id,
      provider: {
        id: provider.id,
        provider_key: provider.provider_key,
        name: provider.name,
        is_enabled: provider.is_enabled,
      },
      model: {
        id: target.id,
        provider_id: target.provider_id,
        public_name: target.public_name,
        upstream_model_name: target.upstream_model_name,
        model_kind: target.model_kind,
        is_enabled: target.is_enabled,
        direct_access_enabled: target.direct_access_enabled,
      },
    },
    api_key: keyed
      ? {
          id: apiKey.id,
          name: apiKey.name,
          state: "ACTIVE",
          is_enabled: true,
          expires_at: null,
          acl: {
            effect: "ALLOW",
            origin: "RULE",
            matched_rule: { id: 501, scope: "LOGICAL_MODEL" },
          },
        }
      : null,
    public_names: [
      {
        public_name: "stable-chat",
        base_name: "stable-chat",
        suffix: null,
        cells: [
          {
            key: { downstream_protocol: "OPENAI", operation: "GENERATION" },
            conclusion: "EXECUTABLE",
            trace: [
              { stage: "LOGICAL_MODEL_STATE", status: "PASSED", reason_code: "LOGICAL_MODEL_ENABLED" },
              { stage: "API_KEY_STATE", status: keyed ? "PASSED" : "NOT_EVALUATED", reason_code: keyed ? "API_KEY_ACTIVE" : "API_KEY_NOT_SELECTED" },
              { stage: "LOGICAL_ACL", status: keyed ? "PASSED" : "NOT_EVALUATED", reason_code: keyed ? "LOGICAL_ACL_ALLOWED_BY_RULE" : "LOGICAL_ACL_NOT_EVALUATED" },
              { stage: "TARGET_RESOLUTION", status: "PASSED", reason_code: "TARGET_RESOLVED" },
              { stage: "OPERATION_CAPABILITY", status: "PASSED", reason_code: "OPERATION_SUPPORTED" },
              { stage: "CHANNEL_API_AVAILABILITY", status: "PASSED", reason_code: "CHANNEL_API_AVAILABLE" },
              { stage: "REQUEST_PATCH", status: "PASSED", reason_code: "PATCH_PLAN_EXECUTABLE" },
            ],
            primary_blocker: null,
            plan_executable: true,
            directory_visible: true,
            request_usable: keyed ? true : null,
            request_directory_visible: keyed ? true : null,
            candidate_apis: [{
              identity: { channel_type: "OPENAI", api_id: "responses" },
              request_contract: "RESPONSES",
              patch_applicability: null,
              patch_executable: null,
            }],
          },
        ],
      },
    ],
  };
}

const recordIdentities = [
  {
    requestId: "req-current",
    fullName: "stable-chat",
    logical: { id: 41, version_id: 141, version_no: 3, public_name: "stable-chat", exists: true },
  },
  {
    requestId: "req-deleted",
    fullName: "stable-deleted",
    logical: { id: 42, version_id: 142, version_no: 7, public_name: "stable-deleted", exists: false },
  },
  { requestId: "req-unresolved", fullName: "missing-logical", logical: null },
];

function recordTarget(detail = false) {
  return {
    provider: {
      id: 7,
      version_id: 107,
      version_no: 1,
      provider_key: "openai-main",
      name: "OpenAI Main",
    },
    model: {
      id: 11,
      version_id: 111,
      version_no: 1,
      public_name: "gpt-4o",
      upstream_model_name: "gpt-4o-2024-11-20",
      model_kind: "CHAT",
    },
    channel_api: {
      identity: {
        provider_id: 7,
        provider_version_id: 107,
        model_id: 11,
        model_version_id: 111,
        api: { channel_type: channelType, api_id: "chat_completions" },
        request_contract: "CHAT_COMPLETIONS",
        rules_version: 1,
      },
      selection_reason: "PROTOCOL_MATCH",
      ...(detail
        ? {
            provider_credential: {
              id: 31,
              credential_form: "API_KEY",
              key_prefix: "sk-provider",
              key_last4: "r52p",
            },
            request_patch: null,
            actual_upstream_method: "POST",
            actual_upstream_url: "https://api.openai.com/v1/chat/completions",
            actual_upstream_url_truncated: false,
            actual_upstream_url_original_bytes: 42,
          }
        : {}),
    },
  };
}

function recordListItem(identity, index) {
  return {
    identity: {
      request_id: identity.requestId,
      client_request_id: null,
    },
    api_key: {
      id: 91,
      version_id: 191,
      version_no: 1,
      name: "ops-key",
      credential: { id: 291, key_prefix: "cyder", key_last4: "r52k" },
    },
    request: { operation: "GENERATION", downstream_protocol: "OPENAI", stream_mode: "NON_STREAMING" },
    requested_model: {
      namespace: "LOGICAL",
      variant: "BASE",
      full_name: identity.fullName,
      base_name: identity.fullName,
      suffix: null,
    },
    logical_model: identity.logical,
    target: recordTarget(false),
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
    timing: { received_at: now - index * 1_000, completed_at: now - index * 1_000 + 125, total_duration_ms: 125 },
    usage: {
      fact_present: false,
      billability: null,
      completeness: null,
      finality: null,
      observed_total_tokens: null,
      known_token_lower_bound: null,
      token_usage_gap: false,
    },
  };
}

function recordDetail(identity, index) {
  const item = recordListItem(identity, index);
  return {
    ...item,
    identity: { ...item.identity, client_ip: "127.0.0.1" },
    request: {
      ...item.request,
      method: "POST",
      route_id: "openai.chat.completions",
    },
    target: recordTarget(true),
    upstream: {
      protocol: "OPENAI",
      outcome: "SUCCEEDED",
      request_target: {
        value: "https://api.openai.example/v1/chat/completions",
        truncated: false,
        original_bytes: 46,
      },
      http_status: 200,
    },
    outcome: {
      ...item.outcome,
      timeout_phase: null,
      retry_after_seconds: null,
      error_summary: null,
      error_summary_truncated: null,
      error_summary_original_bytes: null,
    },
    timing: {
      ...item.timing,
      persisted_at: item.timing.completed_at + 4,
      upstream_request_sent_at: item.timing.received_at + 12,
      upstream_request_sent_after_ms: 12,
      upstream_response_headers_after_ms: 80,
      upstream_first_body_chunk_after_ms: 90,
      first_response_body_after_ms: 95,
      first_token_after_ms: 96,
      max_upstream_response_idle_ms: 10,
    },
    evidence: { schema_version: 13 },
    usage_fact: null,
  };
}

function normalizedCostScope(body) {
  const scope = body?.scope ?? { range: { start_time: now - 86_400_000, end_time: now } };
  const filters = scope.filters ?? {};
  return {
    range: scope.range,
    effective_timezone: scope.timezone ?? "UTC",
    filters,
    currency_scope: filters.currency_code ? "SINGLE_CURRENCY" : "OVERALL_COVERAGE",
  };
}

function costRequest(identity, index) {
  return {
    request_record_id: 1_001 + index,
    request_id: identity.requestId,
    cost_event_at: now - index * 1_000,
    received_at: now - index * 1_000,
    completed_at: now - index * 1_000 + 125,
    api_key_id: 91,
    api_key_name: "ops-key",
    api_key_prefix: "cyder",
    api_key_last4: "r52k",
    requested_model: {
      namespace: "LOGICAL",
      variant: "BASE",
      full_name: identity.fullName,
      base_name: identity.fullName,
      suffix: null,
    },
    logical_model: identity.logical,
    provider_id: 7,
    provider_name: "OpenAI Main",
    provider_exists: true,
    model_id: 11,
    model_public_name: "gpt-4o",
    model_exists: true,
    channel_type: channelType,
    api_id: "chat_completions",
    downstream_protocol: "OPENAI",
    upstream_protocol: "OPENAI",
    model_kind: "CHAT",
    request_status: "SUCCESS",
    usage_billability: "BILLABLE",
    usage_completeness: "COMPLETE",
    usage_finality: "FINAL",
    usage_meters: [],
    usage_details: [],
    local_cost: {
      rating_status: "RATED",
      context_state: "RESOLVED",
      currency_code: "USD",
      calculated_amount_picos: 25_000_000,
      known_subtotal_amount_picos: 25_000_000,
      rate_card_id: null,
      rate_card_exists: false,
      rate_card_version_id: null,
      selected_price_profile: null,
      pricing_adjustment_id: null,
    },
    usd_cost: { coverage: "COMPLETE", amount_picos: "25000000", capture_source: "REALTIME" },
    gaps: [],
  };
}

function costStatus() {
  const rebuilding = state.costMode === "REBUILDING";
  const failed = state.costMode === "REBUILD_FAILED";
  return {
    mode: state.costMode,
    health: failed || rebuilding ? "DEGRADED" : "HEALTHY",
    active_epoch: rebuilding ? 3 : 2,
    last_success_at: failed ? null : now,
    last_reconciliation_at: now,
    last_rebuild_started_at: rebuilding ? now : null,
    last_rebuild_completed_at: null,
    last_observed_pending: 0,
    last_observed_scanned: 3,
    last_observed_repaired: 0,
    last_observed_failed: failed ? 1 : 0,
    consecutive_failures: failed ? 1 : 0,
    last_safe_error_code: failed ? "SCHEMA_UPGRADE_REBUILD_REQUIRED" : null,
    freshness: freshness(),
  };
}

function lifecycleProvider(provider) {
  return {
    id: provider.id,
    provider_key: provider.provider_key,
    provider_name: provider.name,
    is_enabled: provider.is_enabled,
    updated_at: now,
    deleted_at: null,
  };
}

function lifecycleModel(model) {
  return {
    id: model.id,
    provider_id: model.provider_id,
    model_name: model.public_name,
    model_kind: model.model_kind,
    is_enabled: model.is_enabled,
    direct_access_enabled: model.direct_access_enabled,
    updated_at: now,
    deleted_at: null,
  };
}

function lifecycleLogical() {
  const detail = logicalDetail().logical_model;
  return {
    id: detail.id,
    name: detail.public_name,
    model_kind: detail.model_kind,
    target_model_id: detail.target_model_id,
    is_enabled: detail.is_enabled,
    revision: detail.revision,
    updated_at: now,
    deleted_at: null,
  };
}

function preview(operation, root, { expanded = true, transition = null } = {}) {
  const publicEntry = {
    public_name: "stable-chat",
    logical_model_id: 41,
    base_name: "stable-chat",
    suffix: null,
    provenance: [],
  };
  const publicFamily = {
    logical_model_id: 41,
    base_name: "stable-chat",
    provider_id: 7,
    declared_request_contracts: ["CHAT_COMPLETIONS"],
    entries: [publicEntry],
  };
  const deleting = operation.startsWith("DELETE");
  const impactOperation = {
    DELETE_LOGICAL_MODEL: "LOGICAL_DELETE",
    DELETE_MODEL: "MODEL_DELETE",
    DELETE_PROVIDER: "PROVIDER_DELETE",
    TARGET_SWITCH: "TARGET_SWITCH",
  }[operation];
  return {
    projection: {
      contract_version: 3,
      operation,
      root,
      target_transition: transition,
      providers: providers.map(lifecycleProvider),
      physical_models: models.map(lifecycleModel),
      logical_models: [lifecycleLogical()],
      api_keys: [
        {
          id: apiKey.id,
          name: apiKey.name,
          is_enabled: true,
          updated_at: now,
          deleted_at: null,
        },
      ],
      acl_rules: [
        {
          id: 501,
          api_key_id: apiKey.id,
          logical_model_id: 41,
          is_enabled: true,
          updated_at: now,
          deleted_at: null,
        },
      ],
      dependents: [
        {
          kind: "MODEL_RATE_CARD_REFERENCE",
          id: 601,
          owner_id: 11,
          related_id: null,
          revision: 1,
          is_enabled: true,
          updated_at: now,
          deleted_at: null,
        },
      ],
      public_name_impact: {
        contract_version: 2,
        operation: impactOperation,
        root: {
          kind: root.kind,
          id: root.id,
          affected_logical_model_ids: [41],
          affected_provider_ids: [7],
          affected_variant_ids: [],
        },
        preconditions: [],
        before_families: [publicFamily],
        after_families: deleting ? [] : [publicFamily],
        added_entries: [],
        removed_entries: deleting ? [publicEntry] : [],
        retained_entries: deleting ? [] : [publicEntry],
        diagnostics_before: [],
        diagnostics_after: [],
      },
    },
    state_fingerprint: state.logicalRevision % 2 === 0 ? "b".repeat(64) : "a".repeat(64),
    requires_expanded_confirmation: expanded,
  };
}

function receipt(operation, root) {
  return {
    operation,
    root,
    affected_provider_ids: [7],
    affected_model_ids: [11],
    affected_logical_model_ids: [41],
    affected_acl_rule_ids: [501],
    affected_api_key_ids: [91],
    resulting_logical_revision: state.logicalRevision,
    committed_at: now,
  };
}

function applied(operation, root) {
  return {
    receipt: receipt(operation, root),
    changed: true,
    logical_model: operation === "TARGET_SWITCH" ? logicalDetail().logical_model : null,
  };
}

const mime = new Map([
  [".html", "text/html; charset=utf-8"],
  [".js", "text/javascript; charset=utf-8"],
  [".css", "text/css; charset=utf-8"],
  [".json", "application/json; charset=utf-8"],
  [".svg", "image/svg+xml"],
  [".png", "image/png"],
  [".woff2", "font/woff2"],
]);

function json(res, status, value) {
  res.writeHead(status, {
    "content-type": "application/json; charset=utf-8",
    "cache-control": "no-store",
  });
  res.end(JSON.stringify(value));
}

async function requestBody(req) {
  const chunks = [];
  for await (const chunk of req) chunks.push(chunk);
  return chunks.length ? JSON.parse(Buffer.concat(chunks).toString("utf8")) : {};
}

const server = createServer(async (req, res) => {
  const url = new URL(req.url ?? "/", "http://127.0.0.1");
  const body = req.method === "GET" || req.method === "HEAD" ? null : await requestBody(req);
  state.requests.push({ method: req.method, path: url.pathname, search: url.search, body });

  if (url.pathname === "/ai/manager/api/auth/bootstrap/status") {
    return json(res, 200, { data: { state: "ready" } });
  }
  if (url.pathname === "/ai/manager/api/auth/access") {
    return json(res, 200, {
      data: { access_token: "r52-browser-smoke", totp_state: "disabled", reauth: null },
    });
  }
  if (url.pathname === "/ai/manager/api/provider/summary/list") {
    return json(res, 200, { data: providers });
  }
  if (url.pathname === "/ai/manager/api/model/summary/list") {
    return json(res, 200, { data: models });
  }
  if (url.pathname === "/ai/manager/api/logical_model/list") {
    return json(res, 200, { data: [logicalDetail()] });
  }
  if (url.pathname === "/ai/manager/api/logical_model/public-name-registry") {
    const entry = {
      public_name: "stable-chat",
      logical_model_id: 41,
      base_name: "stable-chat",
      suffix: null,
      provenance: [],
    };
    return json(res, 200, {
      data: {
        families: [
          {
            logical_model_id: 41,
            base_name: "stable-chat",
            provider_id: 7,
            declared_request_contracts: ["CHAT_COMPLETIONS"],
            entries: [entry],
          },
        ],
        entries: [entry],
        diagnostics: [],
      },
    });
  }
  if (url.pathname === "/ai/manager/api/api_key/list") {
    return json(res, 200, { data: [apiKey] });
  }
  if (url.pathname === "/ai/manager/api/api_key/runtime/list") {
    return json(res, 200, { data: [runtime] });
  }
  if (url.pathname === `/ai/manager/api/api_key/${apiKey.id}`) {
    return json(res, 200, {
      data: {
        ...apiKey,
        acl_rules: [
          {
            rule_order: 1,
            effect: "ALLOW",
            target_kind: "LOGICAL_MODEL",
            provider_id: null,
            model_id: null,
            logical_model_id: 41,
            is_enabled: true,
            note: null,
          },
        ],
      },
    });
  }
  if (url.pathname === `/ai/manager/api/credit-accounts/${creditAccount.id}`) {
    return json(res, 200, {
      data: {
        ...creditAccount,
        api_key_id: apiKey.id,
        replenishment_timezone: "UTC",
        replenishment_plan: null,
        created_at: now,
        updated_at: now,
        closed_at: null,
      },
    });
  }
  if (url.pathname === `/ai/manager/api/credit-accounts/${creditAccount.id}/transactions`) {
    return json(res, 200, {
      data: {
        items: [],
        next_cursor_created_at: null,
        next_cursor_id: null,
      },
    });
  }
  if (url.pathname === "/ai/manager/api/provider/runtime/snapshot") {
    return json(res, 200, {
      data: {
        items: [],
        summary: {
          total_provider_count: providers.length,
          enabled_provider_count: 1,
          total_channel_api_count: 2,
          enabled_channel_api_count: 1,
          healthy_count: 0,
          degraded_count: 0,
          no_traffic_count: 0,
          window: "1h",
          generated_at: now,
          runtime_state_backend: { configured: "MEMORY", effective: "MEMORY", degraded: false, error: null },
        },
      },
    });
  }
  if (url.pathname === "/ai/manager/api/rate-card/list") {
    return json(res, 200, { data: { page: 1, page_size: 20, total: 0, items: [] } });
  }

  const providerDetailMatch = url.pathname.match(/^\/ai\/manager\/api\/provider\/(\d+)\/detail$/);
  if (providerDetailMatch) {
    const provider = providers.find((item) => item.id === Number(providerDetailMatch[1]));
    return provider
      ? json(res, 200, { data: providerDetail(provider) })
      : json(res, 404, { code: 1204, msg: "provider not found" });
  }
  const modelDetailMatch = url.pathname.match(/^\/ai\/manager\/api\/model\/(\d+)\/detail$/);
  if (modelDetailMatch) {
    const model = models.find((item) => item.id === Number(modelDetailMatch[1]));
    return model
      ? json(res, 200, { data: modelDetail(model) })
      : json(res, 404, { code: 1204, msg: "model not found" });
  }
  const modelUpdateMatch = url.pathname.match(/^\/ai\/manager\/api\/model\/(\d+)$/);
  if (modelUpdateMatch && req.method === "PUT") {
    const model = models.find((item) => item.id === Number(modelUpdateMatch[1]));
    Object.assign(model, body);
    return json(res, 200, { data: null });
  }
  const logicalDetailMatch = url.pathname.match(/^\/ai\/manager\/api\/logical_model\/(\d+)$/);
  if (logicalDetailMatch && req.method === "GET") {
    return json(res, 200, { data: logicalDetail() });
  }
  const availabilityMatch = url.pathname.match(/^\/ai\/manager\/api\/logical_model\/(\d+)\/availability$/);
  if (availabilityMatch && req.method === "GET") {
    if (state.availabilityMode === "FAIL_NEXT") {
      state.availabilityMode = "SUCCESS";
      return json(res, 503, { code: 1100, msg: "fixture availability temporarily unavailable" });
    }
    const requestedApiKey = url.searchParams.get("api_key_id");
    return json(res, 200, {
      data: availabilityData(requestedApiKey ? Number(requestedApiKey) : null),
    });
  }

  const quickMatch = url.pathname.match(/^\/ai\/manager\/api\/model\/(\d+)\/logical-model\/quick-publish$/);
  if (quickMatch && req.method === "POST") {
    if (state.quickMode === "INVALID") {
      return json(res, 400, { code: 1215, msg: "Logical name must use the canonical public format." });
    }
    const logical = logicalDetail().logical_model;
    if (state.quickMode === "CREATED") {
      return json(res, 200, { data: { outcome: "CREATED", logical_model: logical } });
    }
    if (state.quickMode === "UNCHANGED") {
      return json(res, 200, { data: { outcome: "UNCHANGED", logical_model: logical } });
    }
    return json(res, 200, {
      data: {
        outcome: "SWITCH_REQUIRES_CONFIRMATION",
        logical_model: logical,
        preview: preview("TARGET_SWITCH", { kind: "LOGICAL_MODEL", id: 41 }, {
          transition: {
            logical_model_id: 41,
            current_target_model_id: state.logicalTargetId,
            requested_target_model_id: Number(quickMatch[1]),
            expected_revision: state.logicalRevision,
          },
        }),
      },
    });
  }

  const switchPreviewMatch = url.pathname.match(/^\/ai\/manager\/api\/logical_model\/(\d+)\/target-switch\/preview$/);
  if (switchPreviewMatch && req.method === "POST") {
    return json(res, 200, {
      data: preview("TARGET_SWITCH", { kind: "LOGICAL_MODEL", id: 41 }, {
        transition: {
          logical_model_id: 41,
          current_target_model_id: state.logicalTargetId,
          requested_target_model_id: body.target_model_id,
          expected_revision: body.expected_revision,
        },
      }),
    });
  }
  const switchApplyMatch = url.pathname.match(/^\/ai\/manager\/api\/logical_model\/(\d+)\/target-switch\/apply$/);
  if (switchApplyMatch && req.method === "POST") {
    if (state.targetApplyMode === "STALE_ONCE") {
      state.targetApplyMode = "SUCCESS";
      return json(res, 409, {
        code: 1213,
        symbol: "LIFECYCLE_STATE_CONFLICT",
        msg: "lifecycle state changed after preview",
        reason: "STATE_CHANGED",
        operation: "TARGET_SWITCH",
        root: { type: "LOGICAL_MODEL", id: 41 },
      });
    }
    state.logicalTargetId = body.target_model_id;
    state.logicalRevision += 1;
    return json(res, 200, {
      data: applied("TARGET_SWITCH", { kind: "LOGICAL_MODEL", id: 41 }),
    });
  }

  const logicalDeletePreview = url.pathname.match(/^\/ai\/manager\/api\/logical_model\/(\d+)\/deletion\/preview$/);
  if (logicalDeletePreview && req.method === "POST") {
    return json(res, 200, {
      data: preview("DELETE_LOGICAL_MODEL", { kind: "LOGICAL_MODEL", id: 41 }, { expanded: false }),
    });
  }
  const logicalDeleteApply = url.pathname.match(/^\/ai\/manager\/api\/logical_model\/(\d+)\/deletion\/apply$/);
  if (logicalDeleteApply && req.method === "POST") {
    return json(res, 200, {
      data: applied("DELETE_LOGICAL_MODEL", { kind: "LOGICAL_MODEL", id: 41 }),
    });
  }
  const modelDeletePreview = url.pathname.match(/^\/ai\/manager\/api\/model\/(\d+)\/deletion\/preview$/);
  if (modelDeletePreview && req.method === "POST") {
    await new Promise((resolve) => setTimeout(resolve, 250));
    return json(res, 200, {
      data: preview("DELETE_MODEL", { kind: "MODEL", id: Number(modelDeletePreview[1]) }),
    });
  }
  const modelDeleteApply = url.pathname.match(/^\/ai\/manager\/api\/model\/(\d+)\/deletion\/apply$/);
  if (modelDeleteApply && req.method === "POST") {
    return json(res, 200, {
      data: applied("DELETE_MODEL", { kind: "MODEL", id: Number(modelDeleteApply[1]) }),
    });
  }
  const providerDeletePreview = url.pathname.match(/^\/ai\/manager\/api\/provider\/(\d+)\/deletion\/preview$/);
  if (providerDeletePreview && req.method === "POST") {
    return json(res, 200, {
      data: preview("DELETE_PROVIDER", { kind: "PROVIDER", id: Number(providerDeletePreview[1]) }),
    });
  }
  const providerDeleteApply = url.pathname.match(/^\/ai\/manager\/api\/provider\/(\d+)\/deletion\/apply$/);
  if (providerDeleteApply && req.method === "POST") {
    if (state.providerApplyMode === "COMMITTED") {
      state.providerApplyMode = "SUCCESS";
      return json(res, 503, {
        code: 1202,
        msg: "database mutation committed, but runtime is fail-closed",
        committed: true,
        resource: {
          type: "LIFECYCLE",
          receipt: {
            kind: "LIFECYCLE",
            ...receipt("DELETE_PROVIDER", { kind: "PROVIDER", id: Number(providerDeleteApply[1]) }),
          },
          failures: [{ component: "MODELS_CATALOG", stage: "PUBLISH" }],
        },
      });
    }
    return json(res, 200, {
      data: applied("DELETE_PROVIDER", { kind: "PROVIDER", id: Number(providerDeleteApply[1]) }),
    });
  }

  if (url.pathname === "/ai/manager/api/request-records" && req.method === "GET") {
    return json(res, 200, {
      data: {
        items: recordIdentities.map(recordListItem),
        next_cursor: null,
      },
    });
  }
  const requestRecordMatch = url.pathname.match(/^\/ai\/manager\/api\/request-records\/([^/]+)$/);
  if (requestRecordMatch && req.method === "GET") {
    const requestId = decodeURIComponent(requestRecordMatch[1]);
    const index = recordIdentities.findIndex((item) => item.requestId === requestId);
    return index >= 0
      ? json(res, 200, { data: recordDetail(recordIdentities[index], index) })
      : json(res, 404, { code: 1204, msg: "request record not found" });
  }
  if (/^\/ai\/manager\/api\/request-records\/[^/]+\/cost-facts$/.test(url.pathname) && req.method === "GET") {
    return json(res, 200, {
      data: {
        request_id: decodeURIComponent(url.pathname.split("/").at(-2)),
        local: null,
        settlement: null,
        usd: {
          status: "MISSING",
          fact: null,
          initial: null,
        },
      },
    });
  }

  if (url.pathname === "/ai/manager/api/cost-analysis/status" && req.method === "GET") {
    return json(res, 200, { data: costStatus() });
  }
  if (url.pathname === "/ai/manager/api/cost-analysis/facets" && req.method === "POST") {
    return json(res, 200, {
      data: {
        scope: normalizedCostScope(body),
        scan_count: 3,
        freshness: freshness(),
        facets: {
          api_keys: [{ id: 91, snapshot_label: "ops-key", request_count: 3 }],
          providers: [{ id: 7, snapshot_label: "OpenAI Main", request_count: 3 }],
          models: [{ id: 11, snapshot_label: "gpt-4o", request_count: 3 }],
          channel_apis: [{ provider_id: 7, channel_type: channelType, api_id: "chat_completions", snapshot_label: "OpenAI Main / chat_completions", request_count: 3 }],
          logical_models: [
            { id: 41, snapshot_label: "stable-chat", request_count: 1, exists: true },
            { id: 42, snapshot_label: "stable-deleted", request_count: 1, exists: false },
          ],
          direct_request_count: 0,
          unresolved_logical_request_count: 1,
          unknown_namespace_request_count: 0,
          currencies: [{ currency_code: "USD", request_count: 3 }],
          unassigned_currency_request_count: 0,
        },
      },
    });
  }
  if (url.pathname === "/ai/manager/api/cost-analysis/query" && req.method === "POST") {
    return json(res, 200, {
      data: {
        scope: normalizedCostScope(body),
        scan_count: 3,
        freshness: freshness(),
        request_coverage: {
          total_request_count: 3,
          dispatched_billable_request_count: 3,
          non_billable_request_count: 0,
          not_dispatched_request_count: 0,
          assigned_currency_request_count: 3,
          unassigned_currency_request_count: 0,
        },
        rating_coverage: {
          rated_request_count: 3,
          partially_rated_request_count: 0,
          unrated_request_count: 0,
          rating_failed_request_count: 0,
          rating_evidence_missing_request_count: 0,
        },
        by_currency: [{ currency_code: "USD", request_count: 3, rated_request_count: 3, known_cost_micros: 75 }],
        money: null,
        usage_meters: [],
        usage_details: [],
        trend: [],
        top: [
          {
            dimension: "LOGICAL_MODEL",
            bucket: { kind: "LOGICAL_MODEL", logical_model_id: 41, snapshot_label: "stable-chat", exists: true },
            request_count: 1,
            rated_request_count: 1,
            known_cost_micros: 25,
          },
          {
            dimension: "LOGICAL_MODEL",
            bucket: { kind: "UNRESOLVED_LOGICAL" },
            request_count: 1,
            rated_request_count: 1,
            known_cost_micros: 25,
          },
        ],
        gaps: [],
      },
    });
  }
  if (url.pathname === "/ai/manager/api/cost-analysis/requests" && req.method === "POST") {
    return json(res, 200, {
      data: {
        scope: normalizedCostScope(body),
        freshness: freshness(),
        items: recordIdentities.map(costRequest),
        next_cursor: null,
      },
    });
  }
  if (url.pathname === "/ai/manager/api/cost-analysis/reconciliation/preview" && req.method === "POST") {
    return json(res, 200, {
      data: {
        range: body.range,
        limit: body.limit,
        dry_run: true,
        counts: {
          scanned: 3,
          pending: 0,
          repaired: 0,
          failed: 0,
          missing_projection: 0,
          fingerprint_conflict: 0,
          corrupt_child: 0,
          invalid_reference: 0,
        },
      },
    });
  }
  if (url.pathname === "/ai/manager/api/cost-analysis/rebuild" && req.method === "POST") {
    state.costMode = "REBUILDING";
    return json(res, 200, { data: { outcome: "STARTED", projection_epoch: 3 } });
  }

  if (url.pathname.startsWith("/ai/manager/api/") && req.method === "GET") {
    return json(res, 200, { data: [] });
  }
  if (url.pathname.startsWith("/ai/manager/api/")) {
    return json(res, 404, { code: 1404, msg: `unmocked API ${url.pathname}` });
  }

  const prefix = "/ai/manager/ui/";
  if (url.pathname.startsWith(prefix) && url.pathname !== prefix) {
    const relative = normalize(url.pathname.slice(prefix.length));
    const candidate = join(distRoot, relative);
    try {
      if (statSync(candidate).isFile()) {
        res.writeHead(200, {
          "content-type": mime.get(extname(candidate)) ?? "application/octet-stream",
        });
        return res.end(readFileSync(candidate));
      }
    } catch {}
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
const chromeExit = new Promise((resolve) => chrome.once("exit", resolve));
let chromeStderr = "";
chrome.stderr.on("data", (chunk) => {
  chromeStderr += chunk.toString();
});

async function pollJson(path, init) {
  const deadline = Date.now() + 15_000;
  let lastError;
  while (Date.now() < deadline) {
    try {
      const response = await fetch(`http://127.0.0.1:${debugPort}${path}`, init);
      if (response.ok) return response.json();
      lastError = new Error(`HTTP ${response.status}`);
    } catch (error) {
      lastError = error;
    }
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  throw lastError ?? new Error(`timed out polling ${path}`);
}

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
      if (!message.id) {
        if (message.method === "Runtime.exceptionThrown") {
          state.browserErrors.push({
            type: "page",
            text: message.params?.exceptionDetails?.text ?? "uncaught browser exception",
          });
        }
        if (
          message.method === "Runtime.consoleAPICalled" &&
          message.params?.type === "error"
        ) {
          state.browserErrors.push({
            type: "console",
            text: (message.params.args ?? [])
              .map((argument) => argument.value ?? argument.description ?? "")
              .join(" "),
          });
        }
        return;
      }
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
    const result = new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
    });
    this.ws.send(JSON.stringify({ id, method, params }));
    return result;
  }

  close() {
    this.ws.close();
  }
}

let cdp;
try {
  await pollJson("/json/version");
  const target = await pollJson(
    `/json/new?${encodeURIComponent(`http://127.0.0.1:${appPort}/ai/manager/ui/model/edit/11`)}`,
    { method: "PUT" },
  );
  cdp = new Cdp(target.webSocketDebuggerUrl);
  await cdp.send("Page.enable");
  await cdp.send("Runtime.enable");

  async function evaluate(expression) {
    const result = await cdp.send("Runtime.evaluate", {
      expression,
      awaitPromise: true,
      returnByValue: true,
    });
    if (result.exceptionDetails) {
      throw new Error(result.exceptionDetails.text ?? "browser evaluation failed");
    }
    return result.result.value;
  }

  async function waitFor(expression, label, timeout = 12_000) {
    const deadline = Date.now() + timeout;
    while (Date.now() < deadline) {
      if (await evaluate(expression)) return;
      await new Promise((resolve) => setTimeout(resolve, 100));
    }
    const body = await evaluate("document.body?.innerText ?? ''");
    throw new Error(`timed out waiting for ${label}\nBODY:\n${body}`);
  }

  async function waitForRequest(predicate, label, timeout = 6_000) {
    const deadline = Date.now() + timeout;
    while (Date.now() < deadline) {
      const match = state.requests.find(predicate);
      if (match) return match;
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    throw new Error(
      `timed out waiting for request ${label}\nREQUESTS:\n${JSON.stringify(state.requests.slice(-30), null, 2)}`,
    );
  }

  async function screenshot(path) {
    const result = await cdp.send("Page.captureScreenshot", {
      format: "png",
      captureBeyondViewport: false,
    });
    writeFileSync(path, Buffer.from(result.data, "base64"));
  }

  async function navigate(path, expectedText) {
    await cdp.send("Page.navigate", {
      url: `http://127.0.0.1:${appPort}/ai/manager/ui${path}`,
    });
    await waitFor(`document.body?.innerText.includes(${JSON.stringify(expectedText)})`, path);
  }

  async function clickButton(text, scopeText = null) {
    const clicked = await evaluate(`(() => {
      const visible = (element) => {
        const rect = element.getBoundingClientRect();
        const style = getComputedStyle(element);
        return rect.width > 0 && rect.height > 0 && style.visibility !== 'hidden' && style.display !== 'none';
      };
      const scopes = ${JSON.stringify(scopeText)}
        ? [...document.querySelectorAll('tr, article, section, [role=dialog]')].filter((node) => visible(node) && node.textContent.includes(${JSON.stringify(scopeText)}))
        : [document];
      const actionableScopes = scopes.filter((node) =>
        [...node.querySelectorAll('button')].some((candidate) =>
          visible(candidate) && candidate.textContent.trim().includes(${JSON.stringify(text)})
        )
      );
      const scope = actionableScopes.sort((left, right) => left.textContent.length - right.textContent.length)[0] ?? document;
      const button = [...scope.querySelectorAll('button')].find((candidate) =>
        visible(candidate) && candidate.textContent.trim().includes(${JSON.stringify(text)})
      );
      if (!button) return false;
      button.click();
      return true;
    })()`);
    assert.equal(clicked, true, `button ${text} should be clickable`);
  }

  async function clickAria(label, scopeText = null) {
    const point = await evaluate(`(() => {
      const visible = (candidate) => {
        const rect = candidate.getBoundingClientRect();
        return rect.width > 0 && rect.height > 0;
      };
      const scopes = ${JSON.stringify(scopeText)}
        ? [...document.querySelectorAll('tr, article, section, [role=dialog]')]
            .filter((node) => visible(node) && node.textContent.includes(${JSON.stringify(scopeText)}))
        : [document];
      const scope = scopes.sort((left, right) => left.textContent.length - right.textContent.length)[0] ?? document;
      const elements = [...scope.querySelectorAll('[aria-label=${JSON.stringify(label)}]')];
      const element = elements.find((candidate) => {
        return visible(candidate);
      });
      if (!element) return null;
      const rect = element.getBoundingClientRect();
      return { x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 };
    })()`);
    assert.ok(point, `${label} should be reachable`);
    await cdp.send("Input.dispatchMouseEvent", { type: "mousePressed", ...point, button: "left", clickCount: 1 });
    await cdp.send("Input.dispatchMouseEvent", { type: "mouseReleased", ...point, button: "left", clickCount: 1 });
  }

  async function clickSelector(selector) {
    const point = await evaluate(`(() => {
      const element = document.querySelector(${JSON.stringify(selector)});
      if (!element) return null;
      const rect = element.getBoundingClientRect();
      return { x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 };
    })()`);
    assert.ok(point, `${selector} should be reachable`);
    await cdp.send("Input.dispatchMouseEvent", { type: "mousePressed", ...point, button: "left", clickCount: 1 });
    await cdp.send("Input.dispatchMouseEvent", { type: "mouseReleased", ...point, button: "left", clickCount: 1 });
  }

  async function clickAriaDom(label, scopeText = null) {
    const clicked = await evaluate(`(() => {
      const visible = (candidate) => {
        const rect = candidate.getBoundingClientRect();
        return rect.width > 0 && rect.height > 0;
      };
      const scopes = ${JSON.stringify(scopeText)}
        ? [...document.querySelectorAll('tr, article, section')]
            .filter((node) => visible(node) && node.textContent.includes(${JSON.stringify(scopeText)}))
        : [document];
      const scope = scopes.sort((left, right) => left.textContent.length - right.textContent.length)[0] ?? document;
      const element = [...scope.querySelectorAll('[aria-label=${JSON.stringify(label)}]')]
        .find((candidate) => visible(candidate));
      if (!element) return false;
      element.click();
      return true;
    })()`);
    assert.equal(clicked, true, `${label} should be DOM-clickable`);
  }

  async function clickTextLink(text, scopeText = null) {
    const clicked = await evaluate(`(() => {
      const visible = (element) => {
        const rect = element.getBoundingClientRect();
        const style = getComputedStyle(element);
        return rect.width > 0 && rect.height > 0 && style.visibility !== 'hidden' && style.display !== 'none';
      };
      const scopes = ${JSON.stringify(scopeText)}
        ? [...document.querySelectorAll('tr, article, section, [role=dialog]')]
            .filter((node) => visible(node) && node.textContent.includes(${JSON.stringify(scopeText)}))
        : [document];
      const scope = scopes.sort((left, right) => left.textContent.length - right.textContent.length)[0] ?? document;
      const link = [...scope.querySelectorAll('a')].find((candidate) =>
        visible(candidate) && candidate.textContent.trim().includes(${JSON.stringify(text)})
      );
      if (!link) return false;
      link.click();
      return true;
    })()`);
    assert.equal(clicked, true, `link ${text} should be clickable`);
  }

  async function clickTrash(scopeText) {
    const clicked = await evaluate(`(() => {
      const visible = (node) => {
        const rect = node.getBoundingClientRect();
        return rect.width > 0 && rect.height > 0;
      };
      const scopes = [...document.querySelectorAll('tr, article, section')]
        .filter((node) => visible(node) && (
          node.textContent.includes(${JSON.stringify(scopeText)}) ||
          [...node.querySelectorAll('input')].some((input) => input.value === 'gpt-4o')
        ))
        .filter((node) => [...node.querySelectorAll('button')].some(visible))
        .sort((left, right) => {
          const leftHasModelInput = [...left.querySelectorAll('input')].some((input) => input.value === 'gpt-4o');
          const rightHasModelInput = [...right.querySelectorAll('input')].some((input) => input.value === 'gpt-4o');
          if (leftHasModelInput !== rightHasModelInput) return leftHasModelInput ? -1 : 1;
          return left.textContent.length - right.textContent.length;
        });
      const buttons = [...(scopes[0]?.querySelectorAll('button') ?? [])].filter(visible);
      const button = buttons.find((candidate) =>
        [...candidate.querySelectorAll('svg')].some((svg) =>
          String(svg.getAttribute('class') ?? '').toLowerCase().includes('trash')
        ) || String(candidate.getAttribute('class') ?? '').includes('text-red')
      ) ?? buttons.at(-1);
      if (!button || !visible(button)) return false;
      button.click();
      return true;
    })()`);
    assert.equal(clicked, true, `delete action for ${scopeText} should be reachable`);
  }

  async function setInput(selector, value) {
    const updated = await evaluate(`(() => {
      const element = document.querySelector(${JSON.stringify(selector)});
      if (!element) return false;
      const prototype = element instanceof HTMLTextAreaElement
        ? HTMLTextAreaElement.prototype
        : HTMLInputElement.prototype;
      Object.getOwnPropertyDescriptor(prototype, 'value').set.call(element, ${JSON.stringify(value)});
      element.dispatchEvent(new InputEvent('input', { bubbles: true, inputType: 'insertText', data: ${JSON.stringify(value)} }));
      element.dispatchEvent(new Event('change', { bubbles: true }));
      return true;
    })()`);
    assert.equal(updated, true, `${selector} should accept input`);
  }

  async function chooseVisibleOption(optionText) {
    await waitFor("document.querySelector('[role=option]')", `${optionText} option`);
    const point = await evaluate(`(() => {
      const option = [...document.querySelectorAll('[role=option]')].find((node) => {
        const rect = node.getBoundingClientRect();
        return rect.width > 0 && rect.height > 0 && node.textContent.includes(${JSON.stringify(optionText)});
      });
      if (!option) return null;
      const rect = option.getBoundingClientRect();
      return { x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 };
    })()`);
    assert.ok(point, `${optionText} option should be selectable`);
    await cdp.send("Input.dispatchMouseEvent", { type: "mousePressed", ...point, button: "left", clickCount: 1 });
    await cdp.send("Input.dispatchMouseEvent", { type: "mouseReleased", ...point, button: "left", clickCount: 1 });
  }

  async function setViewport(width, height, mobile) {
    await cdp.send("Emulation.setDeviceMetricsOverride", {
      width,
      height,
      deviceScaleFactor: 1,
      mobile,
    });
  }

  const requestCount = (path) => state.requests.filter((request) => request.path === path).length;
  const waitForRequestCount = async (path, expected, label, timeout = 6_000) => {
    const deadline = Date.now() + timeout;
    while (Date.now() < deadline) {
      if (requestCount(path) >= expected) return;
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    throw new Error(`timed out waiting for ${label}: ${path} count ${requestCount(path)} < ${expected}`);
  };
  const assertNoHorizontalOverflow = async (label) => {
    const geometry = await evaluate(`({
      innerWidth,
      documentWidth: document.documentElement.scrollWidth,
      bodyWidth: document.body.scrollWidth,
    })`);
    assert.ok(
      geometry.documentWidth <= geometry.innerWidth + 1 && geometry.bodyWidth <= geometry.innerWidth + 1,
      `${label} should not overflow horizontally: ${JSON.stringify(geometry)}`,
    );
  };
  const dialogGeometry = async (containingText) =>
    evaluate(`(() => {
      const dialog = [...document.querySelectorAll('[role=dialog]')].find((node) =>
        node.textContent.includes(${JSON.stringify(containingText)})
      );
      if (!dialog) return null;
      const rect = dialog.getBoundingClientRect();
      return {
        left: rect.left,
        right: rect.right,
        top: rect.top,
        bottom: rect.bottom,
        width: rect.width,
        height: rect.height,
        direction: dialog.getAttribute('data-vaul-drawer-direction'),
        activeInside: dialog.contains(document.activeElement),
      };
    })()`);
  const settleBrowserAnimations = () =>
    evaluate("document.getAnimations().forEach((animation) => { try { animation.finish(); } catch {} }); true");

  await setViewport(1440, 900, false);
  await navigate("/model/edit/11", "Allow direct physical access");
  await waitFor("document.body?.innerText.includes('Logical Model execution that targets this Model is not affected.')", "direct semantics help");
  await clickSelector("#is_direct_access_enabled");
  const savedModel = await evaluate(`(() => {
    const candidates = [...document.querySelectorAll('button')].filter((button) => {
      const rect = button.getBoundingClientRect();
      return rect.width > 0 && rect.height > 0 && button.textContent.trim() === 'Save Changes';
    });
    const button = candidates.at(-1);
    if (!button) return false;
    button.click();
    return true;
  })()`);
  assert.equal(savedModel, true, "Model page save action should be reachable");
  const directUpdate = await waitForRequest(
    (request) => request.method === "PUT" && request.path === "/ai/manager/api/model/11",
    "direct access update",
  );
  assert.equal(directUpdate.body.direct_access_enabled, false);
  await waitFor("document.body?.innerText.includes('Model updated successfully.')", "direct access saved feedback");
  await assertNoHorizontalOverflow("desktop Model edit");
  await screenshot(screenshots.desktopDirect);

  await navigate("/provider/edit/7?tab=models", "Models");
  await waitFor(
    "[...document.querySelectorAll('input')].some((input) => input.value === 'gpt-4o') && document.querySelector('[aria-label=\"Quick publish\"]')",
    "Provider saved Model row",
  );

  state.quickMode = "CREATED";
  await clickAria("Quick publish");
  await waitFor("document.body?.innerText.includes('Quick publish Logical Model')", "quick publish created dialog");
  await clickButton("Publish", "Quick publish Logical Model");
  await waitFor("document.body?.innerText.includes('was created.')", "quick publish created feedback");
  await waitFor("[...document.querySelectorAll('[aria-label=\"Quick publish\"]')].some((button) => !button.disabled)", "quick publish ready after created refresh");

  state.quickMode = "UNCHANGED";
  await clickAria("Quick publish");
  await waitFor("document.body?.innerText.includes('Quick publish Logical Model')", "quick publish unchanged dialog");
  await clickButton("Publish", "Quick publish Logical Model");
  await waitFor("document.body?.innerText.includes('already targets this Model; nothing changed.')", "quick publish unchanged feedback");
  await waitFor("[...document.querySelectorAll('[aria-label=\"Quick publish\"]')].some((button) => !button.disabled)", "quick publish ready after unchanged refresh");

  state.quickMode = "INVALID";
  await clickAria("Quick publish");
  await waitFor("document.body?.innerText.includes('Quick publish Logical Model')", "quick publish invalid dialog");
  await setInput("#quick-publish-name", "Invalid Name!");
  await clickButton("Publish", "Quick publish Logical Model");
  await waitFor("document.body?.innerText.includes('Logical name must use the canonical public format.')", "invalid quick publish feedback");
  await clickButton("Cancel", "Quick publish Logical Model");

  state.quickMode = "SWITCH_REQUIRES_CONFIRMATION";
  await clickAria("Quick publish");
  await waitFor("document.body?.innerText.includes('Quick publish Logical Model')", "quick publish switch dialog");
  await setInput("#quick-publish-name", "stable-chat");
  await clickButton("Publish", "Quick publish Logical Model");
  await waitFor("document.body?.innerText.includes('Switch target for stable-chat')", "quick publish switch impact");
  await waitFor("document.body?.innerText.includes('Current target') && document.body?.innerText.includes('Requested target')", "quick switch transition facts");
  const quickSwitchApplyCount = requestCount("/ai/manager/api/logical_model/41/target-switch/apply");
  await clickButton("Cancel", "Switch target for stable-chat");
  assert.equal(requestCount("/ai/manager/api/logical_model/41/target-switch/apply"), quickSwitchApplyCount, "quick switch cancel must issue zero apply");

  await clickTrash("Models");
  await waitFor("document.body?.innerText.includes('Delete Model gpt-4o?')", "expanded Model deletion");
  await waitFor("document.body?.innerText.includes('ACL and API Key impact') && document.body?.innerText.includes('ops-key')", "expanded Model impact facts");
  await screenshot(screenshots.desktopImpact);
  await clickButton("Delete Model", "Delete Model gpt-4o?");
  await waitForRequest(
    (request) => request.method === "POST" && request.path === "/ai/manager/api/model/11/deletion/apply",
    "Model deletion apply",
  );

  await navigate("/logical-model", "stable-chat");
  await clickButton("Switch target", "stable-chat");
  await waitFor("document.body?.innerText.includes('Choose a new physical target')", "target picker");
  const targetTrigger = await evaluate(`(() => {
    const dialog = [...document.querySelectorAll('[role=dialog]')].find((node) => node.textContent.includes('Choose a new physical target'));
    const button = [...(dialog?.querySelectorAll('button') ?? [])].find((node) => node.getAttribute('role') === 'combobox');
    if (!button) return null;
    const rect = button.getBoundingClientRect();
    return { x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 };
  })()`);
  assert.ok(targetTrigger, "target Select trigger should be reachable");
  await cdp.send("Input.dispatchMouseEvent", { type: "mousePressed", ...targetTrigger, button: "left", clickCount: 1 });
  await cdp.send("Input.dispatchMouseEvent", { type: "mouseReleased", ...targetTrigger, button: "left", clickCount: 1 });
  await chooseVisibleOption("standby/gpt-4o-next");
  await waitFor("document.body?.innerText.includes('A disabled Provider or Model can be bound')", "disabled binding fact");
  await clickButton("Review switch", "Choose a new physical target");
  await waitFor("document.body?.innerText.includes('Switch target for stable-chat')", "switch preview");
  await waitFor("[...document.querySelectorAll('[role=dialog] button')].some((button) => button.textContent.includes('Switch target') && !button.disabled)", "switch preview ready");
  await clickButton("Switch target", "Switch target for stable-chat");
  await waitFor("document.body?.innerText.includes('The preview is stale')", "1213 stale state");
  await clickButton("Load fresh preview", "The preview is stale");
  await waitFor(`(() => {
    const dialog = [...document.querySelectorAll('[role=dialog]')].find((node) => node.textContent.includes('Switch target for stable-chat'));
    return [...(dialog?.querySelectorAll('button') ?? [])].some((button) => button.textContent.includes('Switch target') && !button.disabled);
  })()`, "fresh preview ready");
  const targetApplyPath = "/ai/manager/api/logical_model/41/target-switch/apply";
  const targetApplyCount = requestCount(targetApplyPath);
  await clickButton("Switch target", "Switch target for stable-chat");
  await waitForRequestCount(targetApplyPath, targetApplyCount + 1, "successful target switch apply");
  assert.equal(state.logicalTargetId, 12);
  await waitFor("[...document.querySelectorAll('tr')].some((row) => row.textContent.includes('stable-chat') && row.textContent.includes('gpt-4o-next'))", "target switch refreshed list");

  await clickTrash("stable-chat");
  await waitFor("document.body?.innerText.includes('A standard confirmation is sufficient.')", "light Logical deletion");
  const logicalApplyCount = requestCount("/ai/manager/api/logical_model/41/deletion/apply");
  await clickButton("Cancel", "Delete Logical Model stable-chat?");
  assert.equal(requestCount("/ai/manager/api/logical_model/41/deletion/apply"), logicalApplyCount, "light delete cancel must issue zero apply");

  await navigate("/provider", "OpenAI Main");
  await clickTrash("OpenAI Main");
  await waitFor("document.body?.innerText.includes('Delete Provider OpenAI Main?')", "expanded Provider deletion");
  await waitFor("document.body?.innerText.includes('ops-key') && document.body?.innerText.includes('Dependent configuration')", "Provider impact facts");
  const apiLink = await evaluate(`(() => {
    const link = [...document.querySelectorAll('a')].find((node) => node.textContent.includes('ops-key'));
    if (!link) return null;
    const href = link.getAttribute('href');
    link.click();
    return href;
  })()`);
  assert.match(apiLink ?? "", /\/api_key\?api_key_id=91$/, "affected API Key should use the canonical stable-ID link");
  await waitFor("document.body?.innerText.includes('API Key Management') && document.body?.innerText.includes('ops-key')", "linked API Key page");
  await waitFor("location.pathname.endsWith('/api_key')", "canonical API Key route");
  await waitForRequest(
    (request) => request.path === "/ai/manager/api/api_key/91",
    "linked API Key detail",
  );

  await navigate("/provider", "OpenAI Main");
  await clickTrash("OpenAI Main");
  const providerApplyPath = "/ai/manager/api/provider/7/deletion/apply";
  const providerApplyCount = requestCount(providerApplyPath);
  await waitFor(`(() => {
    const dialog = [...document.querySelectorAll('[role=dialog]')].find((node) => node.textContent.includes('Delete Provider OpenAI Main?'));
    return [...(dialog?.querySelectorAll('button') ?? [])].some((button) => button.textContent.includes('Delete Provider') && !button.disabled);
  })()`, "Provider deletion preview ready");
  await clickButton("Delete Provider", "Delete Provider OpenAI Main?");
  await waitFor("document.body?.innerText.includes('Database committed; runtime is fail-closed')", "1202 committed state");
  assert.equal(requestCount(providerApplyPath), providerApplyCount + 1, "committed Provider deletion must not replay");
  await new Promise((resolve) => setTimeout(resolve, 350));
  assert.equal(requestCount(providerApplyPath), providerApplyCount + 1, "committed Provider deletion remains single-shot");
  await screenshot(screenshots.desktopCommitted);
  await clickButton("Close", "Database committed; runtime is fail-closed");

  await setViewport(375, 812, true);
  await navigate("/provider/edit/7?tab=models", "Models");
  await waitFor("[...document.querySelectorAll('input')].some((input) => input.value === 'gpt-4o')", "mobile Provider saved Model row");
  await assertNoHorizontalOverflow("mobile Provider Models");
  state.quickMode = "UNCHANGED";
  await clickButton("Quick publish", "gpt-4o");
  await waitFor("document.body?.innerText.includes('Quick publish Logical Model')", "mobile quick dialog");
  await new Promise((resolve) => setTimeout(resolve, 350));
  const quickDialogGeometry = await evaluate(`(() => {
    const dialog = [...document.querySelectorAll('[role=dialog]')].find((node) => node.textContent.includes('Quick publish Logical Model'));
    if (!dialog) return null;
    const rect = dialog.getBoundingClientRect();
    return { left: rect.left, right: rect.right, top: rect.top, bottom: rect.bottom, width: rect.width };
  })()`);
  assert.ok(quickDialogGeometry, "mobile quick dialog should be measurable");
  assert.ok(quickDialogGeometry.left >= -1 && quickDialogGeometry.right <= 376, `mobile quick dialog should fit: ${JSON.stringify(quickDialogGeometry)}`);
  await screenshot(screenshots.mobileQuick);
  await clickButton("Cancel", "Quick publish Logical Model");

  await clickTrash("Models");
  await waitFor("document.body?.innerText.includes('Delete Model gpt-4o?')", "mobile expanded impact");
  const previewConfirmDisabled = await evaluate(`(() => {
    const dialog = [...document.querySelectorAll('[role=dialog]')].find((node) => node.textContent.includes('Delete Model gpt-4o?'));
    return [...(dialog?.querySelectorAll('button') ?? [])].find((button) => button.textContent.includes('Delete Model'))?.disabled ?? null;
  })()`);
  assert.equal(previewConfirmDisabled, true, "impact confirmation must be disabled while preview is loading");
  await waitFor(`(() => {
    const dialog = [...document.querySelectorAll('[role=dialog]')].find((node) => node.textContent.includes('Delete Model gpt-4o?'));
    return [...(dialog?.querySelectorAll('button') ?? [])].some((button) => button.textContent.includes('Delete Model') && !button.disabled);
  })()`, "mobile impact preview ready");
  const impactA11y = await evaluate(`(() => {
    const dialog = [...document.querySelectorAll('[role=dialog]')].find((node) => node.textContent.includes('Delete Model gpt-4o?'));
    if (!dialog) return null;
    const rect = dialog.getBoundingClientRect();
    return {
      left: rect.left,
      right: rect.right,
      width: rect.width,
      labelled: Boolean(dialog.getAttribute('aria-labelledby')),
      described: Boolean(dialog.getAttribute('aria-describedby')),
      activeInside: dialog.contains(document.activeElement),
      confirmDisabled: [...dialog.querySelectorAll('button')].find((button) => button.textContent.includes('Delete Model'))?.disabled,
    };
  })()`);
  assert.ok(impactA11y, "mobile impact dialog should be measurable");
  assert.ok(impactA11y.left >= -1 && impactA11y.right <= 376, `mobile impact dialog should fit: ${JSON.stringify(impactA11y)}`);
  assert.equal(impactA11y.labelled, true, "impact dialog must have an accessible title");
  assert.equal(impactA11y.described, true, "impact dialog must have an accessible description");
  assert.equal(impactA11y.activeInside, true, "impact dialog must capture focus");
  assert.equal(impactA11y.confirmDisabled, false, "ready impact confirmation must be enabled");
  await cdp.send("Input.dispatchKeyEvent", { type: "keyDown", key: "Tab", code: "Tab" });
  await cdp.send("Input.dispatchKeyEvent", { type: "keyUp", key: "Tab", code: "Tab" });
  await waitFor(`(() => {
    const dialog = [...document.querySelectorAll('[role=dialog]')].find((node) => node.textContent.includes('Delete Model gpt-4o?'));
    return Boolean(dialog?.contains(document.activeElement));
  })()`, "focus remains trapped after Tab");
  await assertNoHorizontalOverflow("mobile expanded impact");
  await screenshot(screenshots.mobileImpact);
  await clickButton("Cancel", "Delete Model gpt-4o?");

  await evaluate("localStorage.setItem('lang', 'zh')");
  await cdp.send("Page.reload", { ignoreCache: true });
  await waitFor("document.body?.innerText.includes('快捷发布')", "Chinese lifecycle copy");
  await assertNoHorizontalOverflow("mobile Chinese lifecycle UI");
  await screenshot(screenshots.mobileZh);

  state.logicalTargetId = 11;
  await evaluate("localStorage.setItem('lang', 'en')");
  await setViewport(1440, 900, false);
  await navigate("/logical-model?logical_model_id=41", "Availability explain");
  await waitFor("document.body?.innerText.includes('No API Key — configuration only')", "configuration-only Availability");
  const initialAvailability = state.requests.findLast(
    (request) => request.path === "/ai/manager/api/logical_model/41/availability",
  );
  assert.equal(initialAvailability?.search, "", "Logical deep link should initially omit API Key context");
  await settleBrowserAnimations();
  let availabilityGeometry = await dialogGeometry("Availability explain");
  assert.ok(availabilityGeometry, "desktop Availability drawer should be measurable");
  assert.equal(availabilityGeometry.direction, "right", "desktop Availability must use a right drawer");
  assert.ok(availabilityGeometry.right <= 1441 && availabilityGeometry.left >= -1, `desktop Availability should fit: ${JSON.stringify(availabilityGeometry)}`);
  assert.equal(availabilityGeometry.activeInside, true, "desktop Availability should capture focus");
  await assertNoHorizontalOverflow("desktop Availability");

  const reloadAvailabilityCount = requestCount("/ai/manager/api/logical_model/41/availability");
  await cdp.send("Page.reload", { ignoreCache: true });
  await waitFor("document.body?.innerText.includes('Availability explain')", "Availability reload restoration");
  await settleBrowserAnimations();
  await waitForRequestCount(
    "/ai/manager/api/logical_model/41/availability",
    reloadAvailabilityCount + 1,
    "Availability reload",
  );

  state.availabilityMode = "FAIL_NEXT";
  await clickSelector("#availability-api-key");
  await chooseVisibleOption("ops-key · #91");
  await waitFor(
    "document.body?.innerText.includes('The previous explanation is shown because the refresh failed.')",
    "Availability stale error",
  );
  assert.equal(
    await evaluate("new URLSearchParams(location.search).get('api_key_id')"),
    "91",
    "API Key switch should be URL-backed",
  );

  await clickSelector("#availability-api-key");
  await chooseVisibleOption("No API Key — configuration only");
  await waitFor(
    "!new URLSearchParams(location.search).has('api_key_id') && !document.body?.innerText.includes('The previous explanation is shown because the refresh failed.')",
    "Availability stale recovery",
  );
  await clickSelector("#availability-api-key");
  await chooseVisibleOption("ops-key · #91");
  await waitFor("document.body?.innerText.includes('ACTIVE') && document.body?.innerText.includes('LOGICAL_MODEL · #501')", "keyed Availability");
  const keyedAvailability = state.requests.findLast(
    (request) => request.path === "/ai/manager/api/logical_model/41/availability",
  );
  assert.equal(keyedAvailability?.search, "?api_key_id=91", "Availability request must carry the selected API Key ID exactly");

  await evaluate("history.back(); true");
  await waitFor("!new URLSearchParams(location.search).has('api_key_id')", "Availability browser back");
  await evaluate("history.forward(); true");
  await waitFor("new URLSearchParams(location.search).get('api_key_id') === '91' && document.body?.innerText.includes('ACTIVE')", "Availability browser forward");
  await cdp.send("Input.dispatchKeyEvent", { type: "keyDown", key: "Tab", code: "Tab" });
  await cdp.send("Input.dispatchKeyEvent", { type: "keyUp", key: "Tab", code: "Tab" });
  await waitFor(
    "[...document.querySelectorAll('[role=dialog]')].some((dialog) => dialog.textContent.includes('Availability explain') && dialog.contains(document.activeElement))",
    "Availability focus trap",
  );
  await screenshot(screenshots.desktopAvailability);

  await clickButton("Close", "Availability explain");
  await waitFor("!document.body?.innerText.includes('Availability explain')", "Availability close");
  await clickAria("View Records");
  await waitFor("location.pathname.endsWith('/record') && new URLSearchParams(location.search).get('logical_model_id') === '41'", "Logical to Record navigation");
  await waitFor("document.body?.innerText.includes('req-current')", "Record list from Logical context");
  const recordListRequest = state.requests.findLast(
    (request) => request.path === "/ai/manager/api/request-records",
  );
  assert.equal(new URLSearchParams(recordListRequest?.search).get("logical_model_id"), "41");

  await clickButton("View", "stable-chat");
  await waitFor("document.body?.innerText.includes('Current Logical Model context')", "current Record Logical context");
  await clickTextLink("Open current Logical Model", "Current Logical Model context");
  await waitFor("location.pathname.endsWith('/logical-model') && document.body?.innerText.includes('Availability explain')", "Record current identity navigation");
  await evaluate("history.back(); true");
  await waitFor(
    "location.pathname.endsWith('/record') && new URLSearchParams(location.search).get('logical_model_id') === '41' && document.body?.innerText.includes('req-current')",
    "Record filter back restoration",
  );

  await clickButton("View", "stable-deleted");
  await waitFor("document.body?.innerText.includes('This request keeps a read-only Logical snapshot.')", "deleted Record identity");
  assert.equal(
    await evaluate("document.querySelector('[data-record-logical-context] a') === null"),
    true,
    "deleted Record identity must not expose a current-object link",
  );
  await screenshot(screenshots.desktopRecordDeleted);
  await clickButton("Close");
  await clickButton("View", "missing-logical");
  await waitFor("document.body?.innerText.includes('This Logical request did not form a valid Logical snapshot.')", "unresolved Record identity");
  assert.equal(await evaluate("document.querySelector('[data-record-logical-context] a') === null"), true);
  await clickButton("Close");

  await navigate("/logical-model", "stable-chat");
  await clickAria("View costs");
  await waitFor("location.pathname.endsWith('/cost') && new URLSearchParams(location.search).get('logical_model_id') === '41'", "Logical to Cost navigation");
  await waitFor("document.body?.innerText.includes('req-current')", "Cost requests from Logical context");
  const costRequestCall = state.requests.findLast(
    (request) => request.path === "/ai/manager/api/cost-analysis/requests",
  );
  assert.equal(costRequestCall?.body.scope.filters.logical_model_id, 41, "Cost request scope must carry the Logical ID");

  await clickAriaDom("Inspect cost evidence", "stable-chat");
  await waitFor("document.body?.innerText.includes('Open current Logical Model')", "current Cost Logical context");
  await clickTextLink("Open current Logical Model", "Open the current Logical Model");
  await waitFor("location.pathname.endsWith('/logical-model') && document.body?.innerText.includes('Availability explain')", "Cost current identity navigation");
  await evaluate("history.back(); true");
  await waitFor("document.body?.innerText.includes('req-current') && !document.body?.innerText.includes('Availability explain')", "Cost browser back restoration");
  await clickAriaDom("Inspect cost evidence", "stable-deleted");
  await waitFor("document.body?.innerText.includes('This historical snapshot stays read-only')", "deleted Cost identity");
  assert.equal(await evaluate("document.querySelector('[data-cost-logical-context] a') === null"), true);
  await clickButton("Close");
  await clickAriaDom("Inspect cost evidence", "missing-logical");
  await waitFor("document.body?.innerText.includes('No valid Logical snapshot was formed')", "unresolved Cost identity");
  assert.equal(await evaluate("document.querySelector('[data-cost-logical-context] a') === null"), true);
  await clickButton("Close");

  await navigate("/api_key?api_key_id=91", "API Key Management");
  await waitFor("document.body?.innerText.includes('Explain this Logical ACL')", "API Key Logical ACL action");
  await clickTextLink("Explain this Logical ACL", "stable-chat");
  await waitFor(
    "location.pathname.endsWith('/logical-model') && new URLSearchParams(location.search).get('logical_model_id') === '41' && new URLSearchParams(location.search).get('api_key_id') === '91'",
    "API Key to keyed Availability navigation",
  );
  await waitFor("document.body?.innerText.includes('LOGICAL_MODEL · #501')", "keyed ACL explanation");

  await clickButton("Close", "Availability explain");
  await navigate("/provider/edit/7?tab=models", "Associated Logical Models");
  await waitFor("document.querySelector('[aria-label=\"Open Availability for stable-chat\"]') && document.querySelector('[aria-label=\"Quick publish\"]')", "Provider Model Logical and quick-publish actions");
  await clickAria("Open Availability for stable-chat");
  await waitFor("location.pathname.endsWith('/logical-model') && new URLSearchParams(location.search).get('logical_model_id') === '41'", "Provider Model to Availability navigation");

  await setViewport(375, 812, true);
  await navigate("/logical-model?logical_model_id=41&api_key_id=91", "Availability explain");
  await settleBrowserAnimations();
  availabilityGeometry = await dialogGeometry("Availability explain");
  assert.ok(availabilityGeometry, "mobile Availability drawer should be measurable");
  assert.equal(availabilityGeometry.direction, "bottom", "mobile Availability must use a bottom drawer");
  assert.ok(
    availabilityGeometry.left >= -1 && availabilityGeometry.right <= 376 && availabilityGeometry.bottom <= 813,
    `mobile Availability should fit: ${JSON.stringify(availabilityGeometry)}`,
  );
  assert.equal(availabilityGeometry.activeInside, true, "mobile Availability should capture focus");
  await assertNoHorizontalOverflow("mobile Availability");
  await screenshot(screenshots.mobileAvailability);
  await evaluate("localStorage.setItem('lang', 'zh')");
  await cdp.send("Page.reload", { ignoreCache: true });
  await waitFor("document.body?.innerText.includes('可用性解释')", "Chinese Availability restoration");
  await assertNoHorizontalOverflow("mobile Chinese Availability");
  await evaluate("localStorage.setItem('lang', 'en')");

  state.costMode = "READY";
  await navigate("/cost?logical_model_id=41", "Cost Explorer");
  await waitFor("document.body?.innerText.includes('stable-deleted')", "mobile Cost requests");
  await clickButton("Inspect cost evidence", "stable-deleted");
  await waitFor("document.body?.innerText.includes('This historical snapshot stays read-only')", "mobile deleted Cost identity");
  const mobileCostGeometry = await dialogGeometry("req-deleted");
  assert.ok(mobileCostGeometry, "mobile Cost drawer should be measurable");
  assert.equal(mobileCostGeometry.direction, "bottom", "mobile Cost evidence must use a bottom drawer");
  assert.ok(mobileCostGeometry.left >= -1 && mobileCostGeometry.right <= 376, `mobile Cost drawer should fit: ${JSON.stringify(mobileCostGeometry)}`);
  assert.equal(await evaluate("document.querySelector('[data-cost-logical-context] a') === null"), true);
  await assertNoHorizontalOverflow("mobile deleted Cost drawer");
  await screenshot(screenshots.mobileCostDeleted);
  await clickButton("Close");

  await setViewport(1440, 900, false);
  state.costMode = "REBUILD_FAILED";
  const rebuildPath = "/ai/manager/api/cost-analysis/rebuild";
  const rebuildCount = requestCount(rebuildPath);
  await cdp.send("Page.reload", { ignoreCache: true });
  await waitFor("document.body?.innerText.includes('The projection schema changed')", "Cost rebuild-required state");
  assert.equal(requestCount(rebuildPath), rebuildCount, "rebuild-required state must not auto-rebuild");
  await clickButton("Recovery");
  await waitFor("document.body?.innerText.includes('Projection recovery') && document.body?.innerText.includes('RequestRecord, UsageFact, CostFact, Evidence, and Artifact history remain unchanged.')", "Cost recovery boundary");
  assert.equal(requestCount(rebuildPath), rebuildCount, "opening recovery must not rebuild");
  await waitFor(`(() => {
    const dialog = [...document.querySelectorAll('[role=dialog]')].find((node) => node.textContent.includes('Projection recovery'));
    return [...(dialog?.querySelectorAll('button') ?? [])].some((button) => button.textContent.includes('Start full rebuild') && !button.disabled);
  })()`, "explicit Cost rebuild action ready");
  await clickButton("Start full rebuild", "Projection recovery");
  await waitForRequestCount(rebuildPath, rebuildCount + 1, "explicit Cost rebuild");
  await waitFor("document.body?.innerText.includes('Rebuilding')", "Cost rebuilding state");
  await assertNoHorizontalOverflow("desktop Cost rebuilding");
  await screenshot(screenshots.desktopCostRebuild);

  const lifecycleMutations = state.requests.filter(
    (request) => request.method === "POST" && /quick-publish|target-switch|deletion/.test(request.path),
  );
  assert.ok(lifecycleMutations.length >= 13, `expected at least 13 lifecycle interactions, got ${lifecycleMutations.length}`);
  assert.deepEqual(
    state.browserErrors,
    [],
    `browser smoke must have no console errors or uncaught page errors: ${JSON.stringify(state.browserErrors)}`,
  );

  console.log(JSON.stringify({
    result: "passed",
    chrome: await evaluate("navigator.userAgent"),
    viewports: ["1440x900", "375x812"],
    interactions: {
      lifecycleRequests: lifecycleMutations.length,
      totalManagerRequests: state.requests.filter((request) => request.path.startsWith("/ai/manager/api/")).length,
      availabilityRequests: requestCount("/ai/manager/api/logical_model/41/availability"),
      recordListRequests: requestCount("/ai/manager/api/request-records"),
      costRequestQueries: requestCount("/ai/manager/api/cost-analysis/requests"),
      explicitCostRebuilds: requestCount("/ai/manager/api/cost-analysis/rebuild"),
      covered: [
        "direct toggle save/reload",
        "quick CREATED/UNCHANGED/invalid/SWITCH_REQUIRES_CONFIRMATION",
        "Model expanded delete",
        "Logical target switch cancel/1213/repreview/apply",
        "Logical light delete cancel",
        "Provider expanded delete/API Key link/1202 no replay",
        "mobile quick/impact/focus/overflow",
        "Chinese lifecycle copy",
        "Logical Availability reload/back-forward/API Key stale recovery/focus",
        "Logical to Record and Cost exact filters",
        "Record and Cost current/deleted/unresolved Logical identities",
        "API Key and Provider Model to keyed/current Availability",
        "mobile Availability and Cost evidence drawers",
        "Cost schema-upgrade recovery with explicit-only rebuild",
      ],
    },
    screenshots,
  }, null, 2));
} catch (error) {
  console.error(error);
  if (chromeStderr) console.error(chromeStderr.slice(-4000));
  process.exitCode = 1;
} finally {
  cdp?.close();
  chrome.kill("SIGTERM");
  await new Promise((resolve) => server.close(resolve));
  await Promise.race([
    chromeExit,
    new Promise((resolve) => setTimeout(resolve, 2_000)),
  ]);
  rmSync(chromeProfile, {
    recursive: true,
    force: true,
    maxRetries: 5,
    retryDelay: 100,
  });
  if (ownedScreenshotRoot) {
    rmSync(ownedScreenshotRoot, {
      recursive: true,
      force: true,
      maxRetries: 5,
      retryDelay: 100,
    });
  }
}
