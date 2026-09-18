import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  buildChannelConfig,
  channelConfigConnectionSummary,
  createChannelConfigDraft,
  defaultGenerationApi,
  validateGenerationApiPolicy,
  switchChannelConfigDraft,
  validateChannelConfigDraft,
} from "../src/pages/provider-edit/composables/channelContract.ts";
import {
  buildProviderBootstrapPayload,
  buildProviderUpdatePayload,
  createEmptyEditingProviderData,
  createProviderBootstrapFormState,
  hydrateEditingProviderDataFromBootstrap,
} from "../src/pages/provider-edit/composables/providerEditState.ts";
import {
  buildEnabledApiKeyOptions,
  buildEnabledModelOptions,
  formatCheckChannelEvidence,
} from "../src/pages/provider-edit/composables/providerCheckViewModel.ts";

const ROOT = new URL("../", import.meta.url);
const channelTypes = [
  "OPENAI",
  "ANTHROPIC",
  "GEMINI",
  "DEEPSEEK",
  "CLINEPASS",
  "VERTEX_AI",
  "OPENAI_COMPATIBLE",
  "RESPONSES_COMPATIBLE",
  "ANTHROPIC_COMPATIBLE",
  "GEMINI_COMPATIBLE",
];

function definition(channelType) {
  const compatible = channelType.endsWith("_COMPATIBLE");
  const vertex = channelType === "VERTEX_AI";
  return {
    config_structure_version: 2,
    channel_type: channelType,
    rules_version: 2,
    credential_form: vertex ? "VERTEX_SERVICE_ACCOUNT" : "API_KEY",
    config_shape: vertex
      ? "VERTEX_DEPLOYMENT"
      : compatible
        ? "COMPATIBLE_API_ROOT"
        : "KNOWN_API_ROOT",
    default_base_url: compatible || vertex ? null : `https://${channelType.toLowerCase()}.example/v1`,
    allows_base_url_override: !vertex,
    apis: (channelType === "DEEPSEEK" ? ["chat_completions", "responses", "messages"]
      : channelType === "CLINEPASS" || channelType === "OPENAI_COMPATIBLE" ? ["chat_completions"]
      : channelType.startsWith("ANTHROPIC") ? ["messages"]
      : channelType.startsWith("GEMINI") || vertex ? ["generate_content"]
      : ["responses"]).map((id, index) => ({
        id,
        request_contract: id === "generate_content" ? "GEMINI_GENERATE_CONTENT" : id.toUpperCase(),
        operation: "GENERATION", supports_streaming: true, is_default_generation: index === 0,
        auth: vertex ? "VERTEX_OAUTH_BEARER" : "BEARER_API_KEY",
        endpoint: `/${id}`, constraint_policy: channelType, response_adapter: id.toUpperCase(),
      })),
  };
}

const definitions = channelTypes.map(definition);

function validDraft(item) {
  const draft = createChannelConfigDraft(item);
  draft.use_proxy = true;
  if (item.config_shape === "COMPATIBLE_API_ROOT") {
    draft.base_url = `https://${item.channel_type.toLowerCase()}.example/v1`;
  }
  if (item.config_shape === "VERTEX_DEPLOYMENT") {
    draft.project = "project-a";
    draft.location = "us-central1";
  }
  return draft;
}

test("all ten server definitions build their exact typed save payload", () => {
  assert.deepEqual(definitions.map((item) => item.channel_type), channelTypes);
  for (const item of definitions) {
    const draft = validDraft(item);
    assert.equal(validateChannelConfigDraft(draft, item), null);
    const config = buildChannelConfig(draft, item);
    assert.equal(config.channel_type, item.channel_type);
    assert.equal(config.config.use_proxy, true);
    assert.equal(defaultGenerationApi(item)?.is_default_generation, true);
    if (item.config_shape === "VERTEX_DEPLOYMENT") {
      assert.deepEqual(config.config, {
        project: "project-a",
        location: "us-central1",
        use_proxy: true,
        generation_api_policy: draft.generation_api_policy,
      });
      assert.equal("base_url" in config.config, false);
    } else if (item.config_shape === "COMPATIBLE_API_ROOT") {
      assert.equal(config.config.base_url, `https://${item.channel_type.toLowerCase()}.example/v1`);
    } else {
      assert.equal(config.config.base_url_override, null);
    }
  }
});

test("Vertex required segments and compatibility roots are validated without guessing paths", () => {
  const vertex = definition("VERTEX_AI");
  const vertexDraft = createChannelConfigDraft(vertex);
  assert.deepEqual(validateChannelConfigDraft(vertexDraft, vertex), {
    field: "project",
    code: "PROJECT_REQUIRED",
  });
  vertexDraft.project = "Project A";
  vertexDraft.location = "global";
  assert.equal(validateChannelConfigDraft(vertexDraft, vertex)?.code, "PROJECT_INVALID");
  vertexDraft.project = "project-a";
  assert.equal(validateChannelConfigDraft(vertexDraft, vertex), null);

  const compatible = definition("OPENAI_COMPATIBLE");
  const compatibleDraft = createChannelConfigDraft(compatible);
  assert.equal(validateChannelConfigDraft(compatibleDraft, compatible)?.code, "BASE_URL_REQUIRED");
  compatibleDraft.base_url = "https://relay.example/custom/root";
  assert.equal(validateChannelConfigDraft(compatibleDraft, compatible), null);
  assert.equal(
    buildChannelConfig(compatibleDraft, compatible).config.base_url,
    "https://relay.example/custom/root",
  );
});

test("channel switches preserve shared proxy/root state and clear type-specific fields", () => {
  const openai = validDraft(definition("OPENAI"));
  openai.base_url = "https://relay.example/v1";
  const anthropic = switchChannelConfigDraft(openai, definition("ANTHROPIC"));
  assert.equal(anthropic.base_url, "https://relay.example/v1");
  assert.equal(anthropic.use_proxy, true);

  const vertex = switchChannelConfigDraft(anthropic, definition("VERTEX_AI"));
  assert.equal(vertex.base_url, "");
  assert.equal(vertex.use_proxy, true);
  vertex.project = "project-a";
  vertex.location = "global";
  const compatible = switchChannelConfigDraft(vertex, definition("GEMINI_COMPATIBLE"));
  assert.equal(compatible.project, "");
  assert.equal(compatible.location, "");
  assert.equal(compatible.use_proxy, true);
});

test("known roots report server defaults while compatible roots remain explicit", () => {
  const openai = definition("OPENAI");
  const openaiConfig = buildChannelConfig(validDraft(openai), openai);
  assert.deepEqual(channelConfigConnectionSummary(openaiConfig, openai), {
    primary: openai.default_base_url,
    uses_default: true,
    use_proxy: true,
  });
  const compatible = definition("RESPONSES_COMPATIBLE");
  const compatibleConfig = buildChannelConfig(validDraft(compatible), compatible);
  assert.equal(channelConfigConnectionSummary(compatibleConfig, compatible).uses_default, false);
});

test("bootstrap and update payloads use channel DTOs and keep plaintext outside reusable state", () => {
  const openai = definition("OPENAI");
  const editing = createEmptyEditingProviderData(openai);
  const form = createProviderBootstrapFormState(openai, editing);
  Object.assign(form, {
    provider_name: " Provider A ",
    provider_key: " provider-a ",
    public_name: " model-a ",
    upstream_model_name: " upstream-a ",
    api_key_description: " first ",
  });
  assert.equal(Object.hasOwn(editing, "api_key"), false);
  assert.equal(Object.hasOwn(editing, "credential"), false);
  assert.equal(Object.hasOwn(form, "api_key"), false);
  assert.equal(Object.hasOwn(form, "credential"), false);

  const bootstrap = buildProviderBootstrapPayload(form, openai, "  secret bytes  ", true);
  assert.equal(bootstrap.provider_key, "provider-a");
  assert.equal(bootstrap.name, "Provider A");
  assert.equal(bootstrap.credential, "  secret bytes  ");
  assert.equal(bootstrap.perform_check, true);
  assert.equal(bootstrap.channel_type, "OPENAI");
  assert.equal("initial_source" in bootstrap, false);

  editing.id = 7;
  editing.revision = 3;
  const update = buildProviderUpdatePayload(editing, form, openai);
  assert.equal(update.expected_revision, 3);
  assert.equal(update.channel_type, "OPENAI");
  assert.equal("default_source_id" in update, false);
});

test("bootstrap hydration preserves models and credential form without Source state", () => {
  const openai = definition("OPENAI");
  const editing = createEmptyEditingProviderData(openai);
  const response = {
    provider: {
      id: 7,
      current_version_id: 70,
      revision: 0,
      provider_key: "provider-a",
      name: "Provider A",
      balance_query_config: null,
      is_enabled: true,
      deleted_at: null,
      created_at: 1,
      updated_at: 1,
      credential_selection_mode: "QUEUE",
      channel_type: "OPENAI",
      config_structure_version: 2,
      channel_config: { channel_type: "OPENAI", config: { base_url_override: null, use_proxy: false } },
    },
    created_credential: {
      id: 8,
      provider_id: 7,
      credential_form: "API_KEY",
      description: null,
      key_prefix: "sk-a",
      key_last4: "last",
      is_enabled: true,
      created_at: 1,
      updated_at: 1,
    },
    created_model: {
      id: 9,
      provider_id: 7,
      current_version_id: 90,
      revision: 0,
      public_name: "model-a",
      upstream_model_name: null,
      model_kind: "CHAT",
      billing_mode: "FREE",
      deleted_at: null,
      is_enabled: true,
      direct_access_enabled: true,
      created_at: 1,
      updated_at: 1,
    },
    check_result: null,
  };
  hydrateEditingProviderDataFromBootstrap(editing, response);
  assert.equal(editing.id, 7);
  assert.equal(editing.provider_credentials[0].credential_form, "API_KEY");
  assert.equal(editing.models[0].public_name, "model-a");
  assert.equal("upstream_sources" in editing, false);
});

test("simple-check options use enabled CHAT models and target credential form", () => {
  const models = [
    { id: 1, model_kind: "CHAT", is_enabled: true, public_name: "chat" },
    { id: 2, model_kind: "EMBEDDING", is_enabled: true, public_name: "embed" },
    { id: 3, model_kind: "CHAT", is_enabled: false, public_name: "off" },
  ];
  const keys = [
    { id: 4, is_enabled: true, credential_form: "API_KEY", description: "key" },
    { id: 5, is_enabled: true, credential_form: "VERTEX_SERVICE_ACCOUNT", description: "vertex" },
  ];
  assert.deepEqual(buildEnabledModelOptions(models, (model) => model.public_name).map((item) => item.value), [0]);
  assert.deepEqual(
    buildEnabledApiKeyOptions(keys, "VERTEX_SERVICE_ACCOUNT", (key) => key.description).map((item) => item.value),
    [1],
  );
  assert.equal(
    formatCheckChannelEvidence({
      success: true,
      message: "ok",
      provider_id: 7,
      channel_api: { channel_type: "GEMINI", api_id: "generate_content" },
      request_contract: "GEMINI_GENERATE_CONTENT",
      provider_credential_id: 5,
    }, { channel: "Gemini", api: "GenerateContent", credential: "vertex" }),
    "Gemini · GenerateContent · vertex",
  );
});

test("provider/model UI has no Source authority and remains mobile-first", async () => {
  const [types, service, page, base, fields, models, createModel, check] = await Promise.all([
    readFile(new URL("src/services/types/providers.ts", ROOT), "utf8"),
    readFile(new URL("src/services/providers.ts", ROOT), "utf8"),
    readFile(new URL("src/pages/provider-edit/ProviderEditPage.vue", ROOT), "utf8"),
    readFile(new URL("src/pages/provider-edit/components/ProviderBaseInfoForm.vue", ROOT), "utf8"),
    readFile(new URL("src/pages/provider-edit/components/ProviderChannelConfigFields.vue", ROOT), "utf8"),
    readFile(new URL("src/pages/provider-edit/components/ProviderModelList.vue", ROOT), "utf8"),
    readFile(new URL("src/pages/model-edit/components/ModelCreateSheet.vue", ROOT), "utf8"),
    readFile(new URL("src/pages/provider-edit/composables/useProviderCheck.ts", ROOT), "utf8"),
  ]);
  for (const source of [types, service, page, base, fields, models, createModel, check]) {
    assert.doesNotMatch(source, /UpstreamSource|initial_source|source_id|path_override|reported_cost_profile|source_config/);
  }
  assert.doesNotMatch(service, /\/sources/);
  assert.match(service, /channel-definitions/);
  assert.match(service, /channel-switch\/preview/);
  assert.match(service, /provider\/\$\{providerId\}\/check/);
  assert.match(base, /const credentialSecret = ref\(""\)/);
  assert.match(base, /payload\.credential = ""/);
  assert.match(base, /previewProviderChannelSwitch/);
  assert.match(fields, /grid-cols-1[\s\S]*sm:grid-cols-2/);
  assert.match(models, /md:hidden/);
  await assert.rejects(readFile(new URL("src/pages/provider-edit/components/ProviderSourceList.vue", ROOT)));
  await assert.rejects(readFile(new URL("src/components/model-source-config/ModelSourceConfigEditor.vue", ROOT)));
});

test("channel labels, APIs, validation, and failure reasons exist in both locales", async () => {
  const [en, zh] = await Promise.all([
    readFile(new URL("src/i18n/locales/en/messages.json", ROOT), "utf8").then(JSON.parse),
    readFile(new URL("src/i18n/locales/zh/messages.json", ROOT), "utf8").then(JSON.parse),
  ]);
  for (const locale of [en, zh]) {
    for (const type of channelTypes) assert.ok(locale.providerEditPage.channel.types[type]);
    for (const api of ["responses", "chat_completions", "embeddings", "messages", "generate_content", "count_tokens", "openai_chat", "openai_embeddings", "rerank"]) {
      assert.ok(locale.providerEditPage.channel.apis[api]);
    }
    assert.ok(locale.providerEditPage.channel.validation.BASE_URL_REQUIRED);
    assert.ok(locale.providerEditPage.modelChannel.failures.unsupported_operation);
  }
});

function multiApiDefinition() {
  const item = definition("OPENAI");
  item.apis = [
    { ...item.apis[0], id: "responses", request_contract: "RESPONSES" },
    { ...item.apis[0], id: "chat_completions", request_contract: "CHAT_COMPLETIONS", is_default_generation: false },
    { ...item.apis[0], id: "embeddings", request_contract: "EMBEDDINGS", operation: "EMBEDDING", is_default_generation: false },
  ];
  return item;
}

test("policy errors locate default, all-disabled, utility and duplicate fields", () => {
  const item = multiApiDefinition();
  const check = (default_api, disabled_apis) => validateGenerationApiPolicy({ default_api, disabled_apis }, item);
  assert.equal(check("chat_completions", []), null);
  assert.deepEqual(check("embeddings", []), { field: "default_api", code: "DEFAULT_API_INVALID" });
  assert.deepEqual(check("responses", ["responses"]), { field: "default_api", code: "DEFAULT_API_DISABLED" });
  assert.deepEqual(check("responses", ["responses", "chat_completions"]), { field: "disabled_apis", code: "ALL_APIS_DISABLED" });
  for (const ids of [["embeddings"], ["chat_completions", "chat_completions"], ["messages"]]) {
    assert.deepEqual(check("responses", ids), { field: "disabled_apis", code: "DISABLED_API_INVALID" });
  }
});

test("contract mapping preserves disabled aliases and exposes single-API conflicts", () => {
  const source = multiApiDefinition();
  const draft = validDraft(source);
  draft.generation_api_policy.disabled_apis = ["chat_completions"];
  const target = definition("GEMINI");
  target.apis = [
    { ...target.apis[0], id: "generate_content", request_contract: "GEMINI_GENERATE_CONTENT" },
    { ...target.apis[0], id: "openai_chat", request_contract: "CHAT_COMPLETIONS", is_default_generation: false },
  ];
  const mapped = switchChannelConfigDraft(draft, target, source);
  assert.deepEqual(mapped.generation_api_policy, { default_api: "generate_content", disabled_apis: ["openai_chat"] });
  const single = definition("OPENAI_COMPATIBLE");
  single.apis[0].id = "chat_completions";
  single.apis[0].request_contract = "CHAT_COMPLETIONS";
  const conflict = switchChannelConfigDraft(draft, single, source);
  conflict.base_url = "https://example.test/v1";
  assert.deepEqual(conflict.generation_api_policy, { default_api: "chat_completions", disabled_apis: ["chat_completions"] });
  assert.equal(validateChannelConfigDraft(conflict, single)?.code, "ALL_APIS_DISABLED");
  assert.equal(validateChannelConfigDraft(conflict, single, false), null);
  assert.deepEqual(draft.generation_api_policy, { default_api: "responses", disabled_apis: ["chat_completions"] });
});

test("hydrated drafts and payloads never mutate the saved policy; checks use instance default", () => {
  const item = multiApiDefinition();
  const saved = { channel_type: "OPENAI", config: { base_url_override: null, use_proxy: false, generation_api_policy: { default_api: "chat_completions", disabled_apis: ["responses"] } } };
  const draft = createChannelConfigDraft(item, saved);
  assert.equal(defaultGenerationApi(item, draft.generation_api_policy)?.id, "chat_completions");
  draft.generation_api_policy.disabled_apis.length = 0;
  const payload = buildChannelConfig(draft, item);
  payload.config.generation_api_policy.disabled_apis.push("responses");
  assert.deepEqual(draft.generation_api_policy.disabled_apis, []);
  assert.deepEqual(saved.config.generation_api_policy.disabled_apis, ["responses"]);
  assert.deepEqual(createChannelConfigDraft(item, saved).generation_api_policy, saved.config.generation_api_policy);
});
