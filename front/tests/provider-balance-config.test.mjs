import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  buildProviderUpdatePayload,
  createEmptyEditingProviderData,
  createProviderBootstrapFormState,
  isProviderRevisionConflict,
  providerUpdateErrorMessage,
  providerCommittedReceipt,
} from "../src/pages/provider-edit/composables/providerEditState.ts";

const ROOT = new URL("../", import.meta.url);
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

test("Provider revision conflicts remain typed and expose the safe manager message", () => {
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

test("Provider update contains only current root/config fields and the actual revision", () => {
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
  assert.equal(Object.hasOwn(buildProviderUpdatePayload(editingData, base, CHANNEL_DEFINITION), "balance_query_config"), false);
});

test("retired balance configuration has no form, DTO, drafts, options request or translations", async () => {
  const [state, baseForm, services, types, store, zh, en] = await Promise.all([
    readFile(new URL("src/pages/provider-edit/composables/providerEditState.ts", ROOT), "utf8"),
    readFile(new URL("src/pages/provider-edit/components/ProviderBaseInfoForm.vue", ROOT), "utf8"),
    readFile(new URL("src/services/providers.ts", ROOT), "utf8"),
    readFile(new URL("src/services/types/providers.ts", ROOT), "utf8"),
    readFile(new URL("src/store/providerStore.ts", ROOT), "utf8"),
    readFile(new URL("src/i18n/locales/zh/messages.json", ROOT), "utf8"),
    readFile(new URL("src/i18n/locales/en/messages.json", ROOT), "utf8"),
  ]);
  const { access } = await import("node:fs/promises");
  await assert.rejects(access(new URL("src/pages/provider-edit/components/ProviderBalanceQueryForm.vue", ROOT)), { code: "ENOENT" });
  assert.doesNotMatch(state + types, /ProviderBalanceQueryConfig|ProviderBalanceQueryOptions|ProviderBalanceQueryFormState|ProviderBalanceAuthType/);
  assert.doesNotMatch(services, /provider\/balance-query\/options/);
  assert.doesNotMatch(baseForm, /balance_query_config|ProviderBalanceQueryForm|rebaseProviderBalanceQueryFormState/);
  assert.match(services, /queryProviderBalances/);
  assert.match(types, /balance_query_available: boolean/);
  assert.match(baseForm, /notifyBalanceConfigurationChanged/);
  assert.match(baseForm, /isProviderRevisionConflict/);
  assert.match(baseForm, /providerUpdateErrorMessage/);
  assert.match(store, /balanceConfigurationEpoch/);
  for (const messages of [zh, en]) assert.equal(Object.hasOwn(JSON.parse(messages).providerEditPage, "balanceQuery"), false);
});
