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
import { parseRecordRouteState } from "../src/pages/record/composables/useRecordQuery.ts";

const ROOT = new URL("../", import.meta.url);
const channelTypes = [
  "OPENAI",
  "ANTHROPIC",
  "GEMINI",
  "DEEPSEEK",
  "CLINEPASS",
  "CLIPROXYAPI",
  "SILICONFLOW",
  "VERTEX_AI",
  "OPENAI_COMPATIBLE",
  "RESPONSES_COMPATIBLE",
  "ANTHROPIC_COMPATIBLE",
  "GEMINI_COMPATIBLE",
  "OPENROUTER",
  "OPENCODE_ZEN",
  "XAI",
  "NEW_API",
  "OPENCODE_GO",
  "COMMAND_CODE",
  "OLLAMA_CLOUD",
];

function definition(channelType) {
  const compatible = channelType.endsWith("_COMPATIBLE");
  const vertex = channelType === "VERTEX_AI";
  const deployment = channelType === "CLIPROXYAPI" || channelType === "NEW_API";
  const apiIds = channelType === "NEW_API"
    ? ["chat_completions", "responses", "messages", "generate_content", "images_generations", "images_edits", "embeddings", "rerank"]
    : channelType === "XAI"
      ? ["chat_completions", "responses", "images_generations", "images_edits"]
      : deployment
    ? ["chat_completions", "responses", "messages", "generate_content", "images_generations", "images_edits"]
    : channelType === "SILICONFLOW"
      ? ["chat_completions", "messages", "images_generations", "embeddings", "rerank"]
      : channelType === "OPENROUTER"
        ? ["chat_completions", "responses", "messages", "images_generations", "embeddings", "rerank"]
        : channelType === "OPENCODE_ZEN" || channelType === "OPENCODE_GO"
          ? ["chat_completions", "responses", "messages", "generate_content"]
      : ["DEEPSEEK", "COMMAND_CODE", "OLLAMA_CLOUD"].includes(channelType) ? ["chat_completions", "responses", "messages"]
        : channelType === "CLINEPASS" || channelType === "OPENAI_COMPATIBLE" ? ["chat_completions"]
          : channelType.startsWith("ANTHROPIC") ? ["messages"]
            : channelType.startsWith("GEMINI") || vertex ? ["generate_content"]
              : ["responses"];
  const requestContract = (id) => ({
    responses: "RESPONSES",
    chat_completions: "CHAT_COMPLETIONS",
    images_generations: channelType === "XAI"
      ? "XAI_IMAGES_GENERATIONS"
      : channelType === "SILICONFLOW"
      ? "SILICONFLOW_IMAGES"
      : channelType === "OPENROUTER" ? "OPENROUTER_IMAGES" : "IMAGES_GENERATIONS",
    images_edits: channelType === "XAI" ? "XAI_IMAGES_EDITS" : "IMAGES_EDITS",
    embeddings: "OPENAI_EMBEDDINGS",
    messages: "ANTHROPIC_MESSAGES",
    generate_content: "GEMINI_GENERATE_CONTENT",
    rerank: "COMPATIBLE_RERANK",
  })[id];
  return {
    channel_type: channelType,
    options_shape: channelType === "OPENROUTER" ? "OPENROUTER_PARAMETER_SUPPORT" : channelType === "OPENCODE_GO" ? "OPENCODE_GO_FIXED_SESSION" : "NONE",
    credential_form: vertex ? "VERTEX_SERVICE_ACCOUNT" : "API_KEY",
    config_shape: vertex
      ? "VERTEX_DEPLOYMENT"
      : deployment
        ? "DEPLOYMENT_ROOT"
      : compatible
        ? "COMPATIBLE_API_ROOT"
        : "KNOWN_API_ROOT",
    default_base_url: compatible || vertex || deployment
      ? null
      : channelType === "SILICONFLOW"
        ? "https://api.siliconflow.cn/v1"
        : channelType === "OPENROUTER"
          ? "https://openrouter.ai/api/v1"
          : channelType === "OPENCODE_ZEN"
            ? "https://opencode.ai/zen/v1"
            : channelType === "OPENCODE_GO"
              ? "https://opencode.ai/inference/go"
              : channelType === "COMMAND_CODE"
                ? "https://api.commandcode.ai/provider/v1"
                : channelType === "OLLAMA_CLOUD"
                  ? "https://ollama.com/v1"
                  : `https://${channelType.toLowerCase()}.example/v1`,
    allows_base_url_override: !vertex,
    model_discovery: { supported: true, public_catalog: channelType === "OLLAMA_CLOUD" },
    generation_api_priority: apiIds.filter((id) => ["responses", "chat_completions", "messages", "generate_content"].includes(id)),
    apis: apiIds.map((id, index) => ({
        id,
        request_contract: requestContract(id),
        operations: id === "images_generations"
          ? ["SILICONFLOW", "OPENROUTER"].includes(channelType) ? ["IMAGE_GENERATION", "IMAGE_EDIT"] : ["IMAGE_GENERATION"]
          : id === "images_edits" ? ["IMAGE_EDIT"]
            : id === "embeddings" ? ["EMBEDDING"]
              : id === "rerank" ? ["RERANK"]
                : ["CONVERSATION"],
        supports_streaming: true, is_default_generation: index === 0,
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
  if (item.config_shape === "DEPLOYMENT_ROOT") {
    draft.base_url = "http://127.0.0.1:8317";
  }
  if (item.config_shape === "VERTEX_DEPLOYMENT") {
    draft.project = "project-a";
    draft.location = "us-central1";
  }
  return draft;
}

test("all nineteen server definitions build their exact typed save payload", () => {
  assert.deepEqual(definitions.map((item) => item.channel_type), channelTypes);
  for (const item of definitions) {
    assert.deepEqual(Object.keys(item).sort(), [
      "channel_type", "credential_form", "config_shape", "options_shape",
      "default_base_url", "allows_base_url_override", "model_discovery",
      "apis", "generation_api_priority",
    ].sort());
    assert.equal(defaultGenerationApi(item)?.id, item.generation_api_priority[0]);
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
    } else if (item.config_shape === "DEPLOYMENT_ROOT") {
      assert.equal(config.config.base_url, "http://127.0.0.1:8317");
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

test("CLIProxyAPI requires an unversioned deployment root and SiliconFlow supports default or override roots", () => {
  const cli = definition("CLIPROXYAPI");
  const cliDraft = createChannelConfigDraft(cli);
  assert.equal(validateChannelConfigDraft(cliDraft, cli)?.code, "DEPLOYMENT_ROOT_REQUIRED");
  for (const suffix of ["v1", "V1/", "v1beta", "V1BETA/"]) {
    cliDraft.base_url = `https://cli.example/${suffix}`;
    assert.equal(validateChannelConfigDraft(cliDraft, cli)?.code, "DEPLOYMENT_ROOT_VERSIONED");
  }
  cliDraft.base_url = "https://cli.example/deployment";
  assert.equal(validateChannelConfigDraft(cliDraft, cli), null);
  assert.equal(buildChannelConfig(cliDraft, cli).config.base_url, "https://cli.example/deployment");

  const siliconflow = definition("SILICONFLOW");
  const defaultConfig = buildChannelConfig(validDraft(siliconflow), siliconflow);
  assert.equal(defaultConfig.config.base_url_override, null);
  assert.deepEqual(channelConfigConnectionSummary(defaultConfig, siliconflow), {
    primary: "https://api.siliconflow.cn/v1",
    uses_default: true,
    use_proxy: true,
  });
  const override = validDraft(siliconflow);
  override.base_url = "https://relay.example/siliconflow/v1";
  assert.equal(buildChannelConfig(override, siliconflow).config.base_url_override, override.base_url);
});

test("channel switches preserve shared proxy/root state and clear type-specific fields", () => {
  const openaiDefinition = definition("OPENAI");
  const openai = validDraft(openaiDefinition);
  openai.base_url = "https://relay.example/v1";
  const anthropicDefinition = definition("ANTHROPIC");
  const anthropic = switchChannelConfigDraft(openai, anthropicDefinition, openaiDefinition);
  assert.equal(anthropic.base_url, "https://relay.example/v1");
  assert.equal(anthropic.use_proxy, true);

  const vertexDefinition = definition("VERTEX_AI");
  const vertex = switchChannelConfigDraft(anthropic, vertexDefinition, anthropicDefinition);
  assert.equal(vertex.base_url, "");
  assert.equal(vertex.use_proxy, true);
  vertex.project = "project-a";
  vertex.location = "global";
  const compatibleDefinition = definition("GEMINI_COMPATIBLE");
  const compatible = switchChannelConfigDraft(vertex, compatibleDefinition, vertexDefinition);
  assert.equal(compatible.project, "");
  assert.equal(compatible.location, "");
  assert.equal(compatible.use_proxy, true);

  compatible.base_url = "https://api.example/v1";
  const cliDefinition = definition("CLIPROXYAPI");
  const cli = switchChannelConfigDraft(compatible, cliDefinition, compatibleDefinition);
  assert.equal(cli.base_url, "");
  cli.base_url = "https://deployment.example";
  const siliconflow = switchChannelConfigDraft(cli, definition("SILICONFLOW"), cliDefinition);
  assert.equal(siliconflow.base_url, "");
  assert.equal(siliconflow.use_proxy, true);

  const editing = createEmptyEditingProviderData(openaiDefinition);
  editing.models.push({ id: 9, public_name: "preserved-model" });
  editing.provider_credentials.push({ id: 10, credential_form: "API_KEY" });
  const form = createProviderBootstrapFormState(openaiDefinition, editing);
  Object.assign(form, switchChannelConfigDraft(form, cliDefinition, openaiDefinition));
  assert.equal(editing.models[0].public_name, "preserved-model");
  assert.equal(editing.provider_credentials[0].credential_form, "API_KEY");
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

test("bootstrap hydration preserves the separate model list and credential form without Source state", () => {
  const openai = definition("OPENAI");
  const editing = createEmptyEditingProviderData(openai);
  editing.models.push({ id: 99, public_name: "existing-model" });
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
      channel_config: { channel_type: "OPENAI", config: { base_url_override: null, use_proxy: false } },
    },
    created_credential: {
      id: 8,
      provider_id: 7,
      credential_form: "API_KEY",
      description: null,
      key_mask: "sk-a****last",
      revision: 1,
      is_enabled: true,
      created_at: 1,
      updated_at: 1,
    },
    check_result: null,
  };
  hydrateEditingProviderDataFromBootstrap(editing, response);
  assert.equal(editing.id, 7);
  assert.equal(editing.provider_credentials[0].credential_form, "API_KEY");
  assert.equal(editing.models[0].public_name, "existing-model");
  assert.equal("upstream_sources" in editing, false);
});

test("simple-check options use enabled conversation-capable models and target credential form", () => {
  const models = [
    { id: 1, capabilities: ["CONVERSATION", "EMBEDDING"], is_enabled: true, public_name: "chat" },
    { id: 2, capabilities: ["EMBEDDING"], is_enabled: true, public_name: "embed" },
    { id: 3, capabilities: ["CONVERSATION"], is_enabled: false, public_name: "off" },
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
  const [types, service, page, base, fields, models, createModel, check, providerPage] = await Promise.all([
    readFile(new URL("src/services/types/providers.ts", ROOT), "utf8"),
    readFile(new URL("src/services/providers.ts", ROOT), "utf8"),
    readFile(new URL("src/pages/provider-edit/ProviderEditPage.vue", ROOT), "utf8"),
    readFile(new URL("src/pages/provider-edit/components/ProviderBaseInfoForm.vue", ROOT), "utf8"),
    readFile(new URL("src/pages/provider-edit/components/ProviderChannelConfigFields.vue", ROOT), "utf8"),
    readFile(new URL("src/pages/provider-edit/components/ProviderModelList.vue", ROOT), "utf8"),
    readFile(new URL("src/pages/model-edit/components/ModelCreateSheet.vue", ROOT), "utf8"),
    readFile(new URL("src/pages/provider-edit/composables/useProviderCheck.ts", ROOT), "utf8"),
    readFile(new URL("src/pages/provider/ProviderPage.vue", ROOT), "utf8"),
  ]);
  for (const source of [types, service, page, base, fields, models, createModel, check]) {
    // Match retired field identifiers; resource_id is a current commit receipt.
    assert.doesNotMatch(source, /UpstreamSource|\binitial_source\b|\bsource_id\b|\bpath_override\b|\breported_cost_profile\b|\bsource_config\b/);
  }
  assert.doesNotMatch(service, /\/sources/);
  assert.match(service, /channel-definitions/);
  assert.match(service, /channel-switch\/preview/);
  assert.match(service, /provider\/\$\{providerId\}\/check/);
  assert.match(base, /const credentialSecret = ref\(""\)/);
  assert.match(base, /payload\.credential = ""/);
  assert.match(base, /previewProviderChannelSwitch/);
  assert.match(base, /patch\.current_applicability !== patch\.applicability/);
  assert.match(base, /patchPreserved/);
  assert.match(fields, /grid-cols-1[\s\S]*sm:grid-cols-2/);
  assert.match(fields, /deploymentRoot/);
  assert.match(models, /md:hidden/);
  assert.match(providerPage, /ProviderCards[\s\S]*md:hidden/);
  assert.match(providerPage, /ProviderTable[\s\S]*hidden md:block/);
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
    for (const api of ["responses", "chat_completions", "images_generations", "images_edits", "embeddings", "messages", "generate_content", "count_tokens", "openai_chat", "openai_embeddings", "rerank"]) {
      assert.ok(locale.providerEditPage.channel.apis[api]);
    }
    assert.ok(locale.providerEditPage.channel.validation.BASE_URL_REQUIRED);
    assert.ok(locale.providerEditPage.channel.validation.DEPLOYMENT_ROOT_REQUIRED);
    assert.ok(locale.providerEditPage.channel.validation.DEPLOYMENT_ROOT_VERSIONED);
    assert.ok(locale.requestPatchVariant.contracts.SILICONFLOW_IMAGES);
    assert.ok(locale.providerEditPage.modelChannel.failures.unsupported_operation);
  }
});

test("request-record filters accept new channel identities while retaining V3 labels", () => {
  for (const channel_type of ["CLIPROXYAPI", "SILICONFLOW", "OPENROUTER", "OPENCODE_ZEN", "XAI", "NEW_API"]) {
    assert.equal(parseRecordRouteState({ channel_type }).filters.channel_type, channel_type);
  }
  for (const channel_type of channelTypes.filter((value) => !["CLIPROXYAPI", "SILICONFLOW", "OPENROUTER", "OPENCODE_ZEN", "XAI", "NEW_API"].includes(value))) {
    assert.equal(parseRecordRouteState({ channel_type }).filters.channel_type, channel_type);
  }
});

test("Manager Provider OpenAPI and frontend DTOs publish the same current channel identities", async () => {
  const [openapi, providerTypes, patchTypes] = await Promise.all([
    readFile(new URL("../docs/openapi/manager-provider.openapi.yaml", ROOT), "utf8"),
    readFile(new URL("src/services/types/providers.ts", ROOT), "utf8"),
    readFile(new URL("src/services/types/requestPatch.ts", ROOT), "utf8"),
  ]);
  const openapiChannels = openapi
    .match(/ChannelType:\n\s+type: string\n\s+enum: \[([^\]]+)\]/)?.[1]
    .split(",")
    .map((value) => value.trim());
  const dtoChannels = providerTypes
    .match(/export type ChannelType =([\s\S]*?);/)?.[1]
    .match(/"[A-Z0-9_]+"/g)
    .map((value) => value.slice(1, -1));
  assert.deepEqual(openapiChannels.toSorted(), channelTypes.toSorted());
  assert.deepEqual(dtoChannels.toSorted(), channelTypes.toSorted());

  const openapiContracts = openapi
    .match(/ApiRequestContractId:\n\s+type: string\n\s+enum: \[([^\]]+)\]/)?.[1]
    .split(",")
    .map((value) => value.trim());
  const dtoContracts = patchTypes
    .match(/export type ApiRequestContractId =([\s\S]*?);/)?.[1]
    .match(/"[A-Z0-9_]+"/g)
    .map((value) => value.slice(1, -1));
  assert.deepEqual(openapiContracts, dtoContracts);
  assert.match(openapi, /version: 1\.0\.0-r10\.5-r10\.9/);
  assert.match(openapi, /enum: \[CLIPROXYAPI, NEW_API\][\s\S]*DeploymentRootConfig/);
  // The console renders typed channel controls from this response, so the
  // OpenAPI must publish the option shape contract it reads.
  assert.match(openapi, /ChannelOptionsShape:[\s\S]*enum: \[NONE, OPENROUTER_PARAMETER_SUPPORT, OPENCODE_GO_FIXED_SESSION\]/);
  assert.match(openapi, /ChannelDefinition:[\s\S]*options_shape: \{ \$ref: "#\/components\/schemas\/ChannelOptionsShape" \}/);
});

function multiApiDefinition() {
  const item = definition("OPENAI");
  item.apis = [
    { ...item.apis[0], id: "responses", request_contract: "RESPONSES" },
    { ...item.apis[0], id: "chat_completions", request_contract: "CHAT_COMPLETIONS", is_default_generation: false },
    { ...item.apis[0], id: "embeddings", request_contract: "EMBEDDINGS", operations: ["EMBEDDING"], is_default_generation: false },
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


test("Go fixed-session payloads normalize blank values and validate UTF-8 header limits", async () => {
  const go=definition("OPENCODE_GO"), command=definition("COMMAND_CODE");
  assert.equal(go.default_base_url,"https://opencode.ai/inference/go");
  assert.equal(command.default_base_url,"https://api.commandcode.ai/provider/v1");
  const draft=createChannelConfigDraft(go);
  for(const value of ["","   "]) {draft.options.fixed_session_id=value;assert.equal(validateChannelConfigDraft(draft,go),null);assert.equal(buildChannelConfig(draft,go).config.options.fixed_session_id,null);}
  for(const value of ["fixed-a","x".repeat(256),"会".repeat(85)]) {draft.options.fixed_session_id=value;assert.equal(validateChannelConfigDraft(draft,go),null);assert.equal(buildChannelConfig(draft,go).config.options.fixed_session_id,value);}
  for(const value of [" leading","trailing ","fixed\nvalue","fixed\u0000value","fixed\u0085value","x".repeat(257),"会".repeat(86)]) {draft.options.fixed_session_id=value;assert.deepEqual(validateChannelConfigDraft(draft,go),{field:"fixed_session_id",code:"FIXED_SESSION_ID_INVALID"});}
  draft.options.fixed_session_id="fixed-a";
  const editing=createEmptyEditingProviderData(go);editing.id=7;editing.revision=1;
  const form=createProviderBootstrapFormState(go,editing);form.options.fixed_session_id="fixed-a";
  const payload=buildProviderUpdatePayload(editing,form,go);
  assert.deepEqual(payload.channel_config.config.options,{fixed_session_id:"fixed-a"});
  assert.equal(Object.hasOwn(payload,"credential"),false);
  assert.equal(Object.hasOwn(payload,"org_id"),false);
  const [fields,en,zh]=await Promise.all([readFile(new URL("src/pages/provider-edit/components/ProviderChannelConfigFields.vue",ROOT),"utf8"),readFile(new URL("src/i18n/locales/en/messages.json",ROOT),"utf8").then(JSON.parse),readFile(new URL("src/i18n/locales/zh/messages.json",ROOT),"utf8").then(JSON.parse)]);
  assert.match(fields,/options_shape === "OPENCODE_GO_FIXED_SESSION"/);
  assert.match(fields,/<FieldGroup v-if="declaresFixedSessionOption"/);
  assert.match(fields,/v-model="draft.options.fixed_session_id"/);
  assert.match(fields,/channel-fixed-session-error/);
  assert.doesNotMatch(fields,/<textarea|<input\b/);
  for(const locale of [en,zh]) {assert.ok(locale.providerEditPage.channel.options.fixedSessionId);assert.ok(locale.providerEditPage.channel.options.fixedSessionIdHelp);assert.ok(locale.providerEditPage.channel.validation.FIXED_SESSION_ID_INVALID);assert.ok(locale.providerEditPage.channel.fields.FIXED_SESSION_ID);}
});
