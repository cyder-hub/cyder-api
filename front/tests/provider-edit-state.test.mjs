import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

const ROOT = new URL("../", import.meta.url);

import {
  buildProviderUpdatePayload,
  buildProviderBootstrapPayload,
  buildProviderBootstrapPreview,
  createProviderBootstrapFormState,
  createEmptyEditingProviderData,
  hydrateEditingProviderDataFromBootstrap,
  normalizeBootstrapCheckResult,
  syncProviderBootstrapFormState,
} from "../src/pages/provider-edit/composables/providerEditState.ts";
import { useProviderCredentialSecretState } from "../src/pages/provider-edit/composables/useProviderCredentialSecretState.ts";
import {
  applySourceProfileDefaults,
  buildSourceCreatePayload,
  buildSourceUpdatePayload,
  createProviderSourceDraft,
  normalizeSourceReportedCostProfile,
  providerProfileTypes,
  reportedCostProfiles,
  sourceBaseUrlMayBeEmpty,
  sourceSupportsOperation,
  sourceSupportsReportedCostProfile,
} from "../src/pages/provider-edit/composables/sourceProfileContract.ts";

test("Source profile contract exposes the seven supported profiles and profile-specific fields", () => {
  assert.deepEqual(providerProfileTypes, [
    "OPENAI",
    "OPENAI_COMPATIBLE",
    "GEMINI_OPENAI",
    "GEMINI",
    "VERTEX",
    "ANTHROPIC",
    "RESPONSES",
  ]);
  assert.equal(sourceBaseUrlMayBeEmpty("OPENAI"), true);
  assert.equal(sourceBaseUrlMayBeEmpty("GEMINI_OPENAI"), true);
  assert.equal(sourceBaseUrlMayBeEmpty("OPENAI_COMPATIBLE"), false);
  assert.equal(sourceSupportsOperation("OPENAI", "rerank"), false);
  assert.equal(sourceSupportsOperation("OPENAI_COMPATIBLE", "rerank"), true);
  assert.equal(sourceSupportsOperation("ANTHROPIC", "chat_completions"), false);
  assert.deepEqual(reportedCostProfiles, ["NONE", "OPENROUTER_USAGE_COST_USD"]);
  assert.equal(sourceSupportsReportedCostProfile("OPENAI_COMPATIBLE"), true);
  assert.equal(sourceSupportsReportedCostProfile("OPENAI"), false);
});

test("Source payloads preserve official defaults and operation overrides", () => {
  const official = createProviderSourceDraft();
  assert.deepEqual(buildSourceCreatePayload(official), {
    profile_type: "OPENAI",
    reported_cost_profile: "NONE",
    use_proxy: false,
    is_enabled: true,
    is_default: false,
    chat_completions_enabled: true,
    embeddings_enabled: true,
  });

  applySourceProfileDefaults(official, "OPENAI_COMPATIBLE");
  official.base_url = " https://relay.example.com/v1/ ";
  official.reported_cost_profile = "OPENROUTER_USAGE_COST_USD";
  official.rerank_enabled = true;
  official.rerank_path_override = " /rerank ";
  assert.deepEqual(buildSourceUpdatePayload(official), {
    reported_cost_profile: "OPENROUTER_USAGE_COST_USD",
    base_url: "https://relay.example.com/v1/",
    use_proxy: false,
    is_enabled: true,
    chat_completions_enabled: true,
    chat_completions_path_override: null,
    embeddings_enabled: false,
    embeddings_path_override: null,
    rerank_enabled: true,
    rerank_path_override: "/rerank",
  });
});

test("reported-cost producer round-trips explicitly without URL inference", () => {
  const draft = createProviderSourceDraft();
  applySourceProfileDefaults(draft, "OPENAI_COMPATIBLE");
  draft.base_url = "https://not-openrouter.example/v1";
  draft.reported_cost_profile = "OPENROUTER_USAGE_COST_USD";

  assert.equal(
    buildSourceCreatePayload(draft).reported_cost_profile,
    "OPENROUTER_USAGE_COST_USD",
  );

  draft.base_url = "https://openrouter.ai/api/v1";
  draft.reported_cost_profile = "NONE";
  assert.equal(buildSourceCreatePayload(draft).reported_cost_profile, "NONE");

  const hydrated = createProviderSourceDraft({
    profile_type: "OPENAI_COMPATIBLE",
    reported_cost_profile: "OPENROUTER_USAGE_COST_USD",
  });
  assert.equal(hydrated.reported_cost_profile, "OPENROUTER_USAGE_COST_USD");

  hydrated.profile_type = "ANTHROPIC";
  normalizeSourceReportedCostProfile(hydrated);
  assert.equal(hydrated.reported_cost_profile, "NONE");
  assert.equal(buildSourceUpdatePayload(hydrated).reported_cost_profile, "NONE");
});

test("buildProviderBootstrapPayload trims values and keeps bootstrap flags", () => {
  const payload = buildProviderBootstrapPayload(
    {
      profile_type: "  VERTEX  ",
      reported_cost_profile: "OPENROUTER_USAGE_COST_USD",
      base_url: "  https://api.example.com/v1  ",
      api_key: "  secret-key  ",
      public_name: "  gemini-1.5-pro  ",
      api_key_description: "  first key  ",
      use_proxy: true,
      provider_name: "  Example Cloud  ",
      provider_key: "  example-cloud  ",
      upstream_model_name: "  gemini-1.5-pro-latest  ",
      model_kind: "CHAT",
      billing_mode: "FREE",
    },
    true,
  );

  assert.deepEqual(payload, {
    initial_source: {
      profile_type: "VERTEX",
      reported_cost_profile: "NONE",
      base_url: "https://api.example.com/v1",
      use_proxy: true,
      is_enabled: true,
      is_default: true,
    },
    credential_secret: "secret-key",
    public_name: "gemini-1.5-pro",
    model_kind: "CHAT",
    billing_mode: "FREE",
    name: "Example Cloud",
    key: "example-cloud",
    upstream_model_name: "gemini-1.5-pro-latest",
    save_and_test: true,
    credential_description: "first key",
  });
});

test("buildProviderBootstrapPreview requires explicit provider key", () => {
  const preview = buildProviderBootstrapPreview({
    profile_type: "openai",
    reported_cost_profile: "NONE",
    base_url: "https://api.example.com/v1",
    api_key: "",
    public_name: "gpt-4o",
    api_key_description: "",
    use_proxy: false,
    provider_name: "",
    provider_key: "",
  });

  assert.deepEqual(preview, {
    provider_name: "Openai",
    provider_key: "",
  });
});

test("hydrateEditingProviderDataFromBootstrap merges bootstrap response and preserves model enablement", () => {
  const editingData = createEmptyEditingProviderData();
  editingData.name = "Old Provider";
  editingData.provider_key = "old-provider";
  editingData.upstream_sources.push({
    id: 98,
    provider_id: 99,
    profile_type: "OPENAI",
    base_url: "https://old.example.com",
    base_url_is_default: false,
    use_proxy: false,
    chat_completions_enabled: true,
    chat_completions_path_override: null,
    embeddings_enabled: true,
    embeddings_path_override: null,
    rerank_enabled: null,
    rerank_path_override: null,
    is_enabled: true,
    is_default: true,
    deleted_at: null,
    created_at: 1,
    updated_at: 1,
  });
  editingData.models.push({
    id: 1,
    public_name: "legacy-model",
    upstream_model_name: "legacy-real",
    is_enabled: true,
    isEditing: false,
    checkStatus: "unchecked",
  });
  editingData.provider_credentials.push({
    id: 11,
    provider_id: 99,
    description: "legacy",
    key_prefix: "old-",
    key_last4: "-key",
    is_enabled: true,
    created_at: 1,
    updated_at: 1,
    checkStatus: "unchecked",
  });

  const hydrated = hydrateEditingProviderDataFromBootstrap(editingData, {
    provider: {
      id: 99,
      name: "Bootstrapped Provider",
      provider_key: "boot-key",
      is_enabled: true,
      deleted_at: null,
      created_at: 1,
      updated_at: 2,
      credential_selection_mode: "RANDOM",
      upstream_sources: [
        {
        id: 100,
        provider_id: 99,
        profile_type: "VERTEX",
        base_url: "https://bootstrap.example.com",
        base_url_is_default: false,
        use_proxy: true,
        chat_completions_enabled: null,
        chat_completions_path_override: null,
        embeddings_enabled: null,
        embeddings_path_override: null,
        rerank_enabled: null,
        rerank_path_override: null,
        is_enabled: true,
        is_default: true,
        deleted_at: null,
        created_at: 1,
        updated_at: 2,
        },
      ],
    },
    created_credential: {
      id: 12,
      provider_id: 99,
      description: "bootstrap key",
      key_prefix: "sk-b",
      key_last4: "trap",
      is_enabled: true,
      created_at: 2,
      updated_at: 2,
    },
    created_model: {
      id: 13,
      revision: 0,
      public_name: "gemini-1.5-pro",
      upstream_model_name: "gemini-1.5-pro-latest",
      model_kind: "CHAT",
      billing_mode: "FREE",
      is_enabled: false,
    },
    provider_name: "Bootstrapped Provider",
    provider_key: "boot-key",
    check_result: { ok: true },
  });

  assert.equal(hydrated.id, 99);
  assert.equal(hydrated.name, "Bootstrapped Provider");
  assert.equal(hydrated.provider_key, "boot-key");
  assert.deepEqual(hydrated.upstream_sources, [
    {
      id: 100,
      provider_id: 99,
      profile_type: "VERTEX",
      base_url: "https://bootstrap.example.com",
      base_url_is_default: false,
      use_proxy: true,
      chat_completions_enabled: null,
      chat_completions_path_override: null,
      embeddings_enabled: null,
      embeddings_path_override: null,
      rerank_enabled: null,
      rerank_path_override: null,
      is_enabled: true,
      is_default: true,
      deleted_at: null,
      created_at: 1,
      updated_at: 2,
    },
  ]);
  assert.equal(hydrated.provider_credentials.length, 2);
  assert.deepEqual(hydrated.provider_credentials[1], {
    id: 12,
    provider_id: 99,
    description: "bootstrap key",
    key_prefix: "sk-b",
    key_last4: "trap",
    is_enabled: true,
    created_at: 2,
    updated_at: 2,
    checkStatus: "unchecked",
  });
  assert.equal(hydrated.models.length, 2);
  assert.deepEqual(hydrated.models[1], {
    id: 13,
    revision: 0,
    public_name: "gemini-1.5-pro",
    upstream_model_name: "gemini-1.5-pro-latest",
    model_kind: "CHAT",
    billing_mode: "FREE",
    source_config: {
      source_selection_mode: "INHERIT_ALL",
      bindings: [],
      declared_source_count: 1,
      enabled_source_count: 1,
      model_default_source_id: null,
      warnings: [],
    },
    is_enabled: false,
    is_direct_access_enabled: true,
    isEditing: false,
    checkStatus: "unchecked",
  });
});

test("normalizeBootstrapCheckResult supports mixed bootstrap responses", () => {
  assert.deepEqual(normalizeBootstrapCheckResult(true), {
    ok: true,
    message: "",
  });
  assert.deepEqual(normalizeBootstrapCheckResult("boom"), {
    ok: false,
    message: "boom",
  });
  assert.deepEqual(normalizeBootstrapCheckResult(["timeout", "dns"]), {
    ok: false,
    message: "timeout, dns",
  });
  assert.deepEqual(
    normalizeBootstrapCheckResult({ status: "failed", message: "upstream 401" }),
    { ok: false, message: "upstream 401" },
  );
  assert.deepEqual(
    normalizeBootstrapCheckResult({
      status: "check_skipped",
      message: "CHAT only",
    }),
    { ok: true, message: "CHAT only" },
  );
});

test("syncProviderBootstrapFormState copies saved provider identity into the edit form", () => {
  const form = createProviderBootstrapFormState();
  const editingData = createEmptyEditingProviderData();
  editingData.id = 7;
  editingData.name = "Saved Provider";
  editingData.provider_key = "saved-provider";
  editingData.upstream_sources.push({
    id: 7,
    provider_id: 7,
    profile_type: "ANTHROPIC",
    base_url: "https://anthropic.example.com/v1",
    base_url_is_default: false,
    use_proxy: true,
    chat_completions_enabled: null,
    chat_completions_path_override: null,
    embeddings_enabled: null,
    embeddings_path_override: null,
    rerank_enabled: null,
    rerank_path_override: null,
    is_enabled: true,
    is_default: true,
    deleted_at: null,
    created_at: 1,
    updated_at: 1,
  });

  syncProviderBootstrapFormState(form, editingData);

  assert.deepEqual(form, {
    profile_type: "ANTHROPIC",
    reported_cost_profile: "NONE",
    base_url: "https://anthropic.example.com/v1",
    chat_completions_enabled: false,
    chat_completions_path_override: "",
    embeddings_enabled: false,
    embeddings_path_override: "",
    rerank_enabled: false,
    rerank_path_override: "",
    is_enabled: true,
    is_default: true,
    api_key: "",
    public_name: "",
    model_kind: "CHAT",
    billing_mode: "FREE",
    api_key_description: "",
    use_proxy: true,
    provider_name: "Saved Provider",
    provider_key: "saved-provider",
  });
});

test("buildProviderUpdatePayload keeps the existing provider key immutable", () => {
  const editingData = createEmptyEditingProviderData();
  editingData.id = 11;
  editingData.name = "Existing Provider";
  editingData.provider_key = "existing-provider";
  editingData.upstream_sources.push({
    id: 11,
    provider_id: 11,
    profile_type: "OPENAI",
    base_url: "https://old.example.com/v1",
    base_url_is_default: false,
    use_proxy: false,
    chat_completions_enabled: true,
    chat_completions_path_override: null,
    embeddings_enabled: true,
    embeddings_path_override: null,
    rerank_enabled: null,
    rerank_path_override: null,
    is_enabled: true,
    is_default: true,
    deleted_at: null,
    created_at: 1,
    updated_at: 1,
  });

  const payload = buildProviderUpdatePayload(editingData, {
    profile_type: "RESPONSES",
    base_url: " https://new.example.com/v1 ",
    api_key: "",
    public_name: "",
    api_key_description: "",
    use_proxy: true,
    provider_name: " Updated Name ",
    provider_key: "should-not-be-used",
  });

  assert.deepEqual(payload, {
    expected_revision: 0,
    name: "Updated Name",
    is_enabled: true,
    credential_selection_mode: "QUEUE",
  });
});

test("provider state uses the aggregate Source contract without legacy fields", async () => {
  const [state, edit, baseForm, sourceList, sourceState] = await Promise.all([
    readFile(
      new URL("src/pages/provider-edit/composables/providerEditState.ts", ROOT),
      "utf8",
    ),
    readFile(
      new URL("src/pages/provider-edit/composables/useProviderEdit.ts", ROOT),
      "utf8",
    ),
    readFile(
      new URL("src/pages/provider-edit/components/ProviderBaseInfoForm.vue", ROOT),
      "utf8",
    ),
    readFile(
      new URL("src/pages/provider-edit/components/ProviderSourceList.vue", ROOT),
      "utf8",
    ),
    readFile(
      new URL("src/pages/provider-edit/composables/useProviderSources.ts", ROOT),
      "utf8",
    ),
  ]);

  assert.match(state, /upstream_sources:\s*\[\]/);
  assert.match(state, /initial_source:/);
  assert.match(edit, /detail\.provider\.upstream_sources\.map/);
  assert.doesNotMatch(state, /provider_type/);
  assert.doesNotMatch(edit, /detail\.provider\.provider_type/);
  assert.doesNotMatch(state, /source_key/);
  assert.doesNotMatch(edit, /source_key/);
  assert.doesNotMatch(baseForm, /labelSourceKey|source_key/);
  assert.match(sourceList, /useProviderSources/);
  assert.match(sourceState, /createProviderSource/);
  assert.match(sourceState, /updateProviderSource/);
  assert.match(sourceState, /previewProviderSourceDeletion/);
  assert.match(sourceState, /applyProviderSourceDeletion/);
  assert.match(sourceState, /usePublicNameDialog/);
  assert.doesNotMatch(sourceState, /deleteProviderSource/);
});

test("provider credential plaintext stays in dialog-local state and clears on every boundary", () => {
  const state = useProviderCredentialSecretState();
  state.draftSecret.value = "draft-sensitive-marker";
  state.openCreate();
  state.draftSecret.value = "rotation-sensitive-marker";
  state.setRevealed({
    id: 41,
    provider_id: 7,
    description: null,
    key_prefix: "sk-a",
    key_last4: "last",
    is_enabled: true,
    created_at: 1,
    updated_at: 2,
    api_key: "revealed-sensitive-marker",
  });

  state.providerChanged();
  assert.equal(state.draftSecret.value, "");
  assert.equal(state.revealedSecret.value, null);

  state.draftSecret.value = "route-sensitive-marker";
  state.leaveRoute();
  assert.equal(state.draftSecret.value, "");

  state.draftSecret.value = "logout-sensitive-marker";
  state.logout();
  assert.equal(state.draftSecret.value, "");
});

test("provider credential service and UI keep saved summaries plaintext-free", async () => {
  const [types, service, component, bootstrap, check] = await Promise.all([
    readFile(new URL("src/services/types/providers.ts", ROOT), "utf8"),
    readFile(new URL("src/services/providers.ts", ROOT), "utf8"),
    readFile(
      new URL("src/pages/provider-edit/components/ProviderCredentialList.vue", ROOT),
      "utf8",
    ),
    readFile(
      new URL("src/pages/provider-edit/components/ProviderBaseInfoForm.vue", ROOT),
      "utf8",
    ),
    readFile(
      new URL("src/pages/provider-edit/composables/useProviderCheck.ts", ROOT),
      "utf8",
    ),
  ]);

  const summaryContract = types.match(
    /interface ProviderCredentialSummary \{[\s\S]*?\n\}/,
  )?.[0];
  assert.ok(summaryContract);
  assert.doesNotMatch(summaryContract, /api_key\s*:/);
  assert.match(summaryContract, /key_prefix: string/);
  assert.match(summaryContract, /key_last4: string/);
  assert.match(summaryContract, /is_enabled: boolean/);

  assert.match(service, /provider\/\$\{id\}\/credentials`/);
  assert.match(service, /credentials\/\$\{credentialId\}\/reveal/);
  assert.doesNotMatch(service, /replaceProviderCredential|\/replace/);
  assert.doesNotMatch(service, /sensitiveTotpRequestConfig|totpCode/);
  assert.doesNotMatch(service, /provider_key\/\$\{keyId\}/);

  assert.match(component, /api_key: secretInput\.value/);
  assert.match(check, /provider_credential_id: key\.id/);
  assert.doesNotMatch(check, /provider_credential: key/);
  assert.doesNotMatch(component, /localStorage|sessionStorage|console\.error/);
  assert.doesNotMatch(bootstrap, /localStorage|sessionStorage|console\.error/);
});

test("remote model discovery contracts are removed and model creation stays atomic", async () => {
  const [types, component, service, createSheet] = await Promise.all([
    readFile(new URL("src/services/types/providers.ts", ROOT), "utf8"),
    readFile(
      new URL("src/pages/provider-edit/components/ProviderModelList.vue", ROOT),
      "utf8",
    ),
    readFile(new URL("src/services/providers.ts", ROOT), "utf8"),
    readFile(
      new URL("src/pages/model-edit/components/ModelCreateSheet.vue", ROOT),
      "utf8",
    ),
  ]);

  assert.doesNotMatch(types, /ProviderRemoteModels|ProviderRemoteModelItem/);
  assert.doesNotMatch(component, /remote|batch|checkBatch/i);
  assert.doesNotMatch(service, /remote_models|RemoteModels/);
  assert.match(createSheet, /source_config: toSourceConfigPayload/);
  assert.match(createSheet, /modelService\.createModel/);
});

test("provider Source management keeps the API explicit and refreshes server state", async () => {
  const [types, service, sourceState, sourceList, editPage] = await Promise.all([
    readFile(new URL("src/services/types/providers.ts", ROOT), "utf8"),
    readFile(new URL("src/services/providers.ts", ROOT), "utf8"),
    readFile(
      new URL("src/pages/provider-edit/composables/useProviderSources.ts", ROOT),
      "utf8",
    ),
    readFile(
      new URL("src/pages/provider-edit/components/ProviderSourceList.vue", ROOT),
      "utf8",
    ),
    readFile(new URL("src/pages/provider-edit/ProviderEditPage.vue", ROOT), "utf8"),
  ]);

  assert.match(types, /upstream_sources: UpstreamSource\[\]/);
  assert.match(types, /source_count: number/);
  assert.match(types, /default_source_id: number \| null/);
  assert.match(types, /initial_source: UpstreamSourcePayload/);
  assert.match(types, /base_url: string/);
  assert.match(types, /base_url_is_default: boolean/);
  assert.doesNotMatch(types, /source_key/);
  assert.match(service, /provider\/\$\{providerId\}\/sources`/);
  assert.match(service, /sources\/\$\{sourceId\}`/);
  assert.match(service, /sources\/\$\{sourceId\}\/model-impact/);
  assert.doesNotMatch(service, /remote_models/);
  assert.match(service, /sources\/\$\{sourceId\}\/check/);
  assert.doesNotMatch(service, /provider\/\$\{id\}\/remote_models/);
  assert.doesNotMatch(service, /provider\/\$\{id\}\/check/);
  assert.match(sourceState, /await refreshSources\(\)/g);
  assert.match(sourceState, /buildSourceCreatePayload\(draft\)/);
  assert.match(sourceState, /buildSourceUpdatePayload\(draft\)/);
  assert.match(sourceList, /hidden .*md:block/);
  assert.match(sourceList, /md:hidden/);
  assert.match(sourceList, /isDesktop \? 'right' : 'bottom'/);
  assert.match(sourceList, /zeroWarning/);
  assert.match(editPage, /id: "sources"/);
});
