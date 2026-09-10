import test from "node:test";
import assert from "node:assert/strict";

import {
  buildApiKeySummaryCards,
  buildRuntimeRejectionView,
  emptyRuntimeSnapshot,
  getApiKeyLifecycle,
  hasApiKeyGovernanceLimits,
  maskedApiKey,
} from "../src/pages/api-key/composables/apiKeyViewModel.ts";

const t = (key) => key;

function apiKey(overrides = {}) {
  return {
    id: 1,
    current_version_id: 10,
    credential_id: 100,
    revision: 0,
    can_reveal: false,
    key_prefix: "ck_live",
    key_last4: "1234",
    name: "ops",
    description: null,
    default_action: "ALLOW",
    is_enabled: true,
    expires_at: null,
    rate_limit_rpm: null,
    max_concurrent_requests: null,
    quota_daily_requests: null,
    quota_daily_tokens: null,
    quota_monthly_tokens: null,
    created_at: 0,
    updated_at: 0,
    ...overrides,
  };
}

test("api key lifecycle and summary cards reflect governance state", () => {
  const now = Date.UTC(2026, 4, 8);
  const expiring = apiKey({
    id: 2,
    expires_at: now + 3 * 24 * 60 * 60 * 1000,
    rate_limit_rpm: 120,
  });
  const disabled = apiKey({ id: 3, is_enabled: false });

  assert.equal(getApiKeyLifecycle(expiring, now), "expiringSoon");
  assert.equal(getApiKeyLifecycle(disabled, now), "disabled");
  assert.equal(hasApiKeyGovernanceLimits(expiring), true);
  assert.equal(maskedApiKey(expiring), "ck_live...1234");

  const summary = buildApiKeySummaryCards(
    [apiKey(), expiring, disabled],
    [
      { ...emptyRuntimeSnapshot(1), current_concurrency: 2 },
      { ...emptyRuntimeSnapshot(2), current_concurrency: 3 },
    ],
    t,
    now,
  );

  assert.deepEqual(
    summary.map((item) => [item.key, item.value]),
    [
      ["total", 3],
      ["enabled", 2],
      ["governed", 1],
      ["concurrency", 5],
      ["expiring", 1],
    ],
  );
});

test("runtime rejection view reports the first active governance limit", () => {
  const key = apiKey({
    max_concurrent_requests: 2,
    rate_limit_rpm: 10,
  });
  const runtime = {
    ...emptyRuntimeSnapshot(key.id),
    current_concurrency: 2,
    current_minute_request_count: 10,
  };

  assert.deepEqual(buildRuntimeRejectionView(key, runtime, t), {
    reason: "concurrency",
    label: "apiKeyPage.runtimeRejection.concurrency",
    tone: "warning",
  });

  assert.equal(
    buildRuntimeRejectionView(apiKey({ is_enabled: false }), runtime, t).reason,
    "disabled",
  );
});

test("token governance uses known lower bounds while preserving visible gap counts", () => {
  const runtime = {
    ...emptyRuntimeSnapshot(7),
    daily_known_token_lower_bound: 100,
    daily_token_usage_gap_count: 2,
    monthly_known_token_lower_bound: 200,
    monthly_token_usage_gap_count: 3,
  };

  assert.equal(
    buildRuntimeRejectionView(apiKey({ quota_daily_tokens: 100 }), runtime, t)
      .reason,
    "dailyTokens",
  );
  assert.equal(
    buildRuntimeRejectionView(apiKey({ quota_monthly_tokens: 200 }), runtime, t)
      .reason,
    "monthlyTokens",
  );
  assert.deepEqual(emptyRuntimeSnapshot(7), {
    api_key_id: 7,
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
  });
});
