import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import { buildProviderBootstrapPayload } from "../src/pages/provider-edit/composables/providerEditState.ts";
import {
  applySourceProfileDefaults,
  buildSourceCreatePayload,
  buildSourceUpdatePayload,
  createProviderSourceDraft,
  normalizeSourceReportedCostProfile,
  sourceSupportsReportedCostProfile,
} from "../src/pages/provider-edit/composables/sourceProfileContract.ts";

const ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");

test("OpenRouter producer round-trips through Source create and update payloads", () => {
  const draft = createProviderSourceDraft();
  applySourceProfileDefaults(draft, "OPENAI_COMPATIBLE");
  draft.base_url = "https://relay.example/v1";
  draft.reported_cost_profile = "OPENROUTER_USAGE_COST_USD";

  assert.equal(sourceSupportsReportedCostProfile(draft.profile_type), true);
  assert.equal(
    buildSourceCreatePayload(draft).reported_cost_profile,
    "OPENROUTER_USAGE_COST_USD",
  );
  assert.equal(
    buildSourceUpdatePayload(draft).reported_cost_profile,
    "OPENROUTER_USAGE_COST_USD",
  );
});

test("reported-cost selection is explicit, defaults to NONE, and normalizes on profile change", () => {
  const draft = createProviderSourceDraft();
  assert.equal(draft.reported_cost_profile, "NONE");

  applySourceProfileDefaults(draft, "OPENAI_COMPATIBLE");
  draft.base_url = "https://openrouter.ai/api/v1";
  assert.equal(buildSourceCreatePayload(draft).reported_cost_profile, "NONE");

  draft.reported_cost_profile = "OPENROUTER_USAGE_COST_USD";
  draft.profile_type = "RESPONSES";
  normalizeSourceReportedCostProfile(draft);
  assert.equal(draft.reported_cost_profile, "NONE");
  assert.equal(buildSourceUpdatePayload(draft).reported_cost_profile, "NONE");
});

test("provider bootstrap uses the same explicit producer contract", () => {
  const form = {
    ...createProviderSourceDraft(),
    api_key: "secret",
    public_name: "model",
    api_key_description: "",
    provider_name: "Relay",
    provider_key: "relay",
    model_kind: "CHAT",
  };
  applySourceProfileDefaults(form, "OPENAI_COMPATIBLE");
  form.base_url = "https://relay.example/v1";
  form.reported_cost_profile = "OPENROUTER_USAGE_COST_USD";

  assert.equal(
    buildProviderBootstrapPayload(form).initial_source.reported_cost_profile,
    "OPENROUTER_USAGE_COST_USD",
  );
});

test("Source producer control is responsive, accessible, localized, and keeps server errors in the drawer", async () => {
  const [sourceList, baseForm, sourceState, en, zh] = await Promise.all([
    readSource("src/pages/provider-edit/components/ProviderSourceList.vue"),
    readSource("src/pages/provider-edit/components/ProviderBaseInfoForm.vue"),
    readSource("src/pages/provider-edit/composables/useProviderSources.ts"),
    readSource("src/i18n/locales/en/messages.json"),
    readSource("src/i18n/locales/zh/messages.json"),
  ]);

  for (const component of [sourceList, baseForm]) {
    assert.match(component, /sourceSupportsReportedCostProfile/);
    assert.match(component, /reportedCostProfiles/);
    assert.match(component, /reported_cost_profile/);
    assert.match(component, /providerEditPage\.sources\.reportedCost\.help/);
  }
  assert.match(sourceList, /reportedCostProfileLabel\(source\.reported_cost_profile\)/);
  assert.match(sourceList, /md:hidden/);
  assert.match(sourceList, /role="alert"/);
  assert.match(sourceList, /saveErrorElement\.value\?\.focus/);
  assert.match(sourceState, /saveError\.value = t\("providerEditPage\.sources\.saveFailed"/);
  assert.match(sourceState, /normalizeSourceReportedCostProfile\(draft\)/);
  assert.doesNotMatch(sourceState, /openrouter\.ai|base_url.*OPENROUTER/i);

  for (const messages of [en, zh]) {
    assert.match(messages, /"OPENROUTER_USAGE_COST_USD"/);
    assert.match(messages, /"compatibleOnly"/);
  }
});
