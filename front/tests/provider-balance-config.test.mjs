import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  buildProviderBalanceQueryMutation,
  buildProviderUpdatePayload,
  createEmptyEditingProviderData,
  createProviderBootstrapFormState,
  createProviderBalanceQueryFormState,
  getProviderBalanceCurrencyOptions,
  isProviderRevisionConflict,
  providerUpdateErrorMessage,
  providerCommittedReceipt,
  rebaseProviderBalanceQueryFormState,
  resetProviderBalanceQueryFormState,
  setProviderBalanceQueryEnabled,
  validateProviderBalanceQueryFormState,
} from "../src/pages/provider-edit/composables/providerEditState.ts";

const ROOT = new URL("../", import.meta.url);
const OPTIONS = {
  auth_types: [
    "BEARER_API_KEY",
    "ANTHROPIC_API_KEY",
    "GEMINI_API_KEY",
    "VERTEX_OAUTH",
  ],
  currency_registry: {
    published_at: "2026-08-28",
    snapshot_at: "2026-08-28",
    active_codes: ["AUD", "CNY", "EUR", "USD"],
  },
};

const CONFIG = {
  url: "https://balance.example.com/v1?account=main",
  auth_type: "ANTHROPIC_API_KEY",
  currency: "USD",
  use_proxy: true,
  expression: 'num("/data/credits") - num("/data/usage")',
};

const CHANNEL_DEFINITION = {
  config_structure_version: 2,
  channel_type: "OPENAI",
  rules_version: 2,
  credential_form: "API_KEY",
  config_shape: "KNOWN_API_ROOT",
  default_base_url: "https://api.openai.com/v1",
  allows_base_url_override: true,
  apis: [{ id: "responses", operations: ["CONVERSATION"], request_contract: "RESPONSES", is_default_generation: true, supports_streaming: true }],
};

test("committed Provider receipts are closed and retained independently of readback", () => {
  const receipt = { resource_kind: "provider", resource_id: 123, revision: 0 };
  const error = { response: { status: 503, data: { code: 1202, symbol: "RUNTIME_SYNC_FAILED", committed: true, resource: { type: "PROVIDER", receipt } } } };
  assert.deepEqual(providerCommittedReceipt(error), receipt);
  const credential = structuredClone(error);
  credential.response.data.resource.receipt = { resource_kind: "provider_credential", resource_id: 124, revision: null };
  assert.deepEqual(providerCommittedReceipt(credential), credential.response.data.resource.receipt);
  for (const mutate of [
    (x) => { x.response.status = 500; },
    (x) => { x.response.data.committed = false; },
    (x) => { x.response.data.symbol = "other"; },
    (x) => { x.response.data.resource.type = "MODEL"; },
    (x) => { x.response.data.resource.receipt.resource_kind = "user"; },
    (x) => { x.response.data.resource.receipt.resource_id = -1; },
    (x) => { x.response.data.resource.receipt.resource_id = Number.MAX_SAFE_INTEGER + 1; },
    (x) => { x.response.data.resource.receipt.revision = -1; },
    (x) => { delete x.response.data.resource.receipt.revision; },
  ]) { const invalid = structuredClone(error); mutate(invalid); assert.equal(providerCommittedReceipt(invalid), null); }
  assert.equal(providerCommittedReceipt(null), null);
  assert.equal(providerCommittedReceipt(new Error("network outcome unknown")), null);
});

test("balance form defaults are source-free Bearer and direct HTTP", () => {
  const state = createProviderBalanceQueryFormState(null);
  assert.deepEqual(state, {
    enabled: false,
    url: "",
    auth_type: "BEARER_API_KEY",
    currency: "",
    use_proxy: false,
    expression: "",
    baseline: null,
  });
  assert.equal(buildProviderBalanceQueryMutation(state), undefined);

  setProviderBalanceQueryEnabled(state, true);
  assert.equal(state.auth_type, "BEARER_API_KEY");
  assert.equal(state.use_proxy, false);
  assert.deepEqual(validateProviderBalanceQueryFormState(state, null), {
    field: "options",
    code: "OPTIONS_UNAVAILABLE",
  });
});

test("existing configuration hydrates, cancels, clears, and replaces with exact three-state payloads", () => {
  const state = createProviderBalanceQueryFormState(CONFIG);
  assert.equal(state.enabled, true);
  assert.deepEqual(state.baseline, CONFIG);
  assert.equal(buildProviderBalanceQueryMutation(state), undefined);

  state.expression = ' num("/balance") ';
  assert.deepEqual(buildProviderBalanceQueryMutation(state), {
    ...CONFIG,
    expression: 'num("/balance")',
  });

  resetProviderBalanceQueryFormState(state);
  assert.equal(state.expression, CONFIG.expression);
  assert.equal(buildProviderBalanceQueryMutation(state), undefined);

  setProviderBalanceQueryEnabled(state, false);
  assert.equal(buildProviderBalanceQueryMutation(state), null);
  resetProviderBalanceQueryFormState(state, null);
  assert.equal(state.enabled, false);
  assert.equal(state.auth_type, "BEARER_API_KEY");
  assert.equal(state.use_proxy, false);
});

test("balance validation accepts DeepSeek and exposes only CNY and USD", () => {
  const state = createProviderBalanceQueryFormState(CONFIG);
  assert.equal(validateProviderBalanceQueryFormState(state, OPTIONS), null);
  assert.deepEqual(getProviderBalanceCurrencyOptions(OPTIONS), ["CNY", "USD"]);

  state.url = "https://api.deepseek.com/user/balance";
  state.currency = "CNY";
  state.expression = 'num("/balance_infos/0/total_balance")';
  assert.equal(validateProviderBalanceQueryFormState(state, OPTIONS), null);

  state.url = "https://user:secret@example.com/balance";
  assert.deepEqual(validateProviderBalanceQueryFormState(state, OPTIONS), {
    field: "url",
    code: "URL_INVALID",
  });
  state.url = "https://example.com/balance#fragment";
  assert.equal(
    validateProviderBalanceQueryFormState(state, OPTIONS)?.code,
    "URL_INVALID",
  );
  state.url = "https://example.com/balance";
  state.currency = "EUR";
  assert.deepEqual(validateProviderBalanceQueryFormState(state, OPTIONS), {
    field: "currency",
    code: "CURRENCY_INVALID",
  });
  state.currency = "USD";
  state.expression = " ";
  assert.deepEqual(validateProviderBalanceQueryFormState(state, OPTIONS), {
    field: "expression",
    code: "EXPRESSION_REQUIRED",
  });

  state.enabled = false;
  assert.equal(validateProviderBalanceQueryFormState(state, null), null);
});

test("revision conflicts are typed, preserve the draft, and expose the safe manager message", () => {
  const state = createProviderBalanceQueryFormState(CONFIG);
  state.expression = 'num("/balance_infos/0/total_balance")';
  const latest = { ...CONFIG, expression: 'num("/server/value")' };
  rebaseProviderBalanceQueryFormState(state, latest);
  assert.equal(state.expression, 'num("/balance_infos/0/total_balance")');
  assert.deepEqual(state.baseline, latest);

  const conflict = {
    response: {
      status: 409,
      data: {
        code: 1216,
        symbol: "PROVIDER_REVISION_CONFLICT",
        msg: "Provider revision is stale",
      },
    },
  };
  assert.equal(isProviderRevisionConflict(conflict), true);
  assert.equal(
    providerUpdateErrorMessage(conflict, "fallback"),
    "Provider revision is stale",
  );
  assert.equal(
    isProviderRevisionConflict({
      response: { status: 400, data: { code: 1001 } },
    }),
    false,
  );
});

test("provider update preserves omission and emits explicit null or complete replacement", () => {
  const editingData = createEmptyEditingProviderData(CHANNEL_DEFINITION);
  editingData.id = 7;
  editingData.revision = 9;
  editingData.name = "Provider";
  const base = createProviderBootstrapFormState(CHANNEL_DEFINITION, editingData);
  base.provider_name = "Provider";

  assert.deepEqual(buildProviderUpdatePayload(editingData, base, CHANNEL_DEFINITION), {
    expected_revision: 9,
    name: "Provider",
    is_enabled: true,
    credential_selection_mode: "QUEUE",
    channel_type: "OPENAI",
    channel_config: {
      channel_type: "OPENAI",
      config: { base_url_override: null, use_proxy: false, generation_api_policy: { default_api: "responses", disabled_apis: [] } },
    },
  });
  assert.equal(
    buildProviderUpdatePayload(editingData, base, CHANNEL_DEFINITION, null)
      .balance_query_config,
    null,
  );
  assert.deepEqual(
    buildProviderUpdatePayload(editingData, base, CHANNEL_DEFINITION, CONFIG)
      .balance_query_config,
    CONFIG,
  );
});

test("balance UI uses shared controls, server options, inline errors, and no Source or secret inputs", async () => {
  const [component, baseForm, services, types, store, zh, en] = await Promise.all([
    readFile(
      new URL(
        "src/pages/provider-edit/components/ProviderBalanceQueryForm.vue",
        ROOT,
      ),
      "utf8",
    ),
    readFile(
      new URL("src/pages/provider-edit/components/ProviderBaseInfoForm.vue", ROOT),
      "utf8",
    ),
    readFile(new URL("src/services/providers.ts", ROOT), "utf8"),
    readFile(new URL("src/services/types/providers.ts", ROOT), "utf8"),
    readFile(new URL("src/store/providerStore.ts", ROOT), "utf8"),
    readFile(new URL("src/i18n/locales/zh/messages.json", ROOT), "utf8"),
    readFile(new URL("src/i18n/locales/en/messages.json", ROOT), "utf8"),
  ]);

  assert.match(component, /@\/components\/ui\/switch/);
  assert.match(component, /@\/components\/ui\/select/);
  assert.match(component, /@\/components\/ui\/input/);
  assert.match(component, /@\/components\/ui\/textarea/);
  assert.match(component, /getProviderBalanceCurrencyOptions/);
  assert.match(component, /v-for="currency in currencyOptions"/);
  assert.match(component, /aria-invalid/);
  assert.match(component, /role="alert"/);
  assert.doesNotMatch(component, /<input(?:\s|>)|<select(?:\s|>)|type="password"/);
  assert.doesNotMatch(component, /upstream_sources|source_id|api_key\s*:/i);

  assert.match(services, /provider\/balance-query\/options/);
  assert.match(types, /active_codes: string\[\]/);
  assert.match(baseForm, /balance_query_config/);
  assert.match(baseForm, /notifyBalanceConfigurationChanged/);
  assert.match(baseForm, /isProviderRevisionConflict/);
  assert.match(baseForm, /rebaseProviderBalanceQueryFormState/);
  assert.match(baseForm, /providerUpdateErrorMessage/);
  assert.match(store, /balanceConfigurationEpoch/);
  assert.doesNotMatch(baseForm, /balance.*check|check.*balance/i);

  const zhMessages = JSON.parse(zh);
  const enMessages = JSON.parse(en);
  assert.equal(zhMessages.providerEditPage.balanceQuery.title, "余额查询");
  assert.equal(enMessages.providerEditPage.balanceQuery.title, "Balance Query");
  assert.deepEqual(
    Object.keys(zhMessages.providerEditPage.balanceQuery.validation).sort(),
    Object.keys(enMessages.providerEditPage.balanceQuery.validation).sort(),
  );
});
