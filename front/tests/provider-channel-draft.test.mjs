import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  buildChannelConfig,
  createChannelConfigDraft,
  validateChannelConfigDraft,
  switchChannelConfigDraft,
} from "../src/pages/provider-edit/composables/channelContract.ts";
import {
  activateProviderChannelDraft,
  beginProviderChannelPreview,
  buildProviderUpdatePayload,
  clearProviderChannelDraftSession,
  commitProviderChannelPreview,
  createEmptyEditingProviderData,
  createProviderBootstrapFormState,
  createProviderChannelDraftSession,
  invalidateProviderChannelPreview,
  providerChannelPreviewIsCurrent,
  providerChannelPreviewTokenIsCurrent,
  rebaseEditingProviderDataFromProvider,
} from "../src/pages/provider-edit/composables/providerEditState.ts";

const ROOT = new URL("../", import.meta.url);

const CHANNEL_APIS = {
  OPENCODE_GO: [["chat_completions","CHAT_COMPLETIONS"],["responses","RESPONSES"],["messages","ANTHROPIC_MESSAGES"],["generate_content","GEMINI_GENERATE_CONTENT"]],
  COMMAND_CODE: [["chat_completions","CHAT_COMPLETIONS"],["responses","RESPONSES"],["messages","ANTHROPIC_MESSAGES"]],
  OPENROUTER: [
    ["chat_completions", "CHAT_COMPLETIONS"],
    ["responses", "RESPONSES"],
    ["messages", "ANTHROPIC_MESSAGES"],
  ],
  OPENAI: [
    ["responses", "RESPONSES"],
    ["chat_completions", "CHAT_COMPLETIONS"],
  ],
  ANTHROPIC: [
    ["messages", "ANTHROPIC_MESSAGES"],
    ["openai_chat", "CHAT_COMPLETIONS"],
  ],
  CLIPROXYAPI: [
    ["chat_completions", "CHAT_COMPLETIONS"],
    ["responses", "RESPONSES"],
  ],
  XAI: [
    ["chat_completions", "CHAT_COMPLETIONS"],
    ["responses", "RESPONSES"],
  ],
  NEW_API: [
    ["chat_completions", "CHAT_COMPLETIONS"],
    ["responses", "RESPONSES"],
    ["messages", "ANTHROPIC_MESSAGES"],
    ["generate_content", "GEMINI_GENERATE_CONTENT"],
  ],
  VERTEX_AI: [["generate_content", "GEMINI_GENERATE_CONTENT"]],
};

function definition(channelType) {
  const deployment = channelType === "CLIPROXYAPI" || channelType === "NEW_API";
  const vertex = channelType === "VERTEX_AI";
  return {
    channel_type: channelType,
    credential_form: vertex ? "VERTEX_SERVICE_ACCOUNT" : "API_KEY",
    config_shape: vertex
      ? "VERTEX_DEPLOYMENT"
      : deployment
        ? "DEPLOYMENT_ROOT"
        : "KNOWN_API_ROOT",
    options_shape:
      channelType === "OPENROUTER" ? "OPENROUTER_PARAMETER_SUPPORT" : channelType === "OPENCODE_GO" ? "OPENCODE_GO_FIXED_SESSION" : "NONE",
    default_base_url: vertex
      ? null
      : channelType === "OPENROUTER"
        ? "https://openrouter.ai/api/v1"
        : `https://${channelType.toLowerCase()}.example/v1`,
    allows_base_url_override: !vertex,
    model_discovery: { supported: true, public_catalog: false },
    generation_api_priority: CHANNEL_APIS[channelType].map(([id]) => id),
    apis: CHANNEL_APIS[channelType].map(([id, requestContract], index) => ({
      id,
      request_contract: requestContract,
      operations: ["CONVERSATION"],
      supports_streaming: true,
      is_default_generation: index === 0,
      auth: "BEARER_API_KEY",
      endpoint: `/${id}`,
      constraint_policy: channelType,
      response_adapter: id.toUpperCase(),
    })),
  };
}

const openai = definition("OPENAI");
const anthropic = definition("ANTHROPIC");
const openrouter = definition("OPENROUTER");
const cliproxy = definition("CLIPROXYAPI");
const xai = definition("XAI");
const newapi = definition("NEW_API");

test("xAI and New API drafts keep their distinct roots across A-B-A switches", () => {
  const session = createProviderChannelDraftSession();
  const xaiDraft = createChannelConfigDraft(xai);
  xaiDraft.base_url = "https://xai-relay.example/v1";
  xaiDraft.generation_api_policy.default_api = "responses";
  const newapiDraft = activateProviderChannelDraft(session, newapi, xaiDraft, xai);
  assert.equal(newapiDraft.base_url, "");
  assert.equal(validateChannelConfigDraft(newapiDraft, newapi)?.code, "DEPLOYMENT_ROOT_REQUIRED");
  newapiDraft.base_url = "https://newapi.example/v1";
  assert.equal(validateChannelConfigDraft(newapiDraft, newapi)?.code, "DEPLOYMENT_ROOT_VERSIONED");
  newapiDraft.base_url = "https://newapi.example/deployment";
  newapiDraft.generation_api_policy.disabled_apis = ["messages"];
  assert.equal(validateChannelConfigDraft(newapiDraft, newapi), null);
  assert.deepEqual(buildChannelConfig(newapiDraft, newapi), {
    channel_type: "NEW_API",
    config: {
      base_url: "https://newapi.example/deployment",
      use_proxy: false,
      generation_api_policy: newapiDraft.generation_api_policy,
    },
  });
  const restoredXai = activateProviderChannelDraft(session, xai, newapiDraft, newapi);
  assert.deepEqual(restoredXai, xaiDraft);
  const restoredNewApi = activateProviderChannelDraft(session, newapi, restoredXai, xai);
  assert.equal(restoredNewApi.base_url, "https://newapi.example/deployment");
  assert.deepEqual(restoredNewApi.generation_api_policy.disabled_apis, ["messages"]);
});
const vertex = definition("VERTEX_AI");

function editingData(definition_, overrides = {}) {
  return Object.assign(createEmptyEditingProviderData(definition_), overrides);
}

test("first entry maps the current draft while a later entry restores it verbatim", () => {
  const session = createProviderChannelDraftSession();
  const source = createChannelConfigDraft(openai);
  source.base_url = "https://relay.example/v1";
  source.use_proxy = true;
  source.generation_api_policy.disabled_apis = ["chat_completions"];

  const firstVisit = activateProviderChannelDraft(
    session,
    anthropic,
    source,
    openai,
  );
  assert.equal(firstVisit.channel_type, "ANTHROPIC");
  assert.equal(firstVisit.base_url, "https://relay.example/v1");
  assert.equal(firstVisit.use_proxy, true);
  assert.deepEqual(firstVisit.generation_api_policy, {
    default_api: "messages",
    disabled_apis: ["openai_chat"],
  });

  firstVisit.base_url = "not a valid root";
  firstVisit.use_proxy = false;
  firstVisit.generation_api_policy.disabled_apis = [];

  const backToOpenai = activateProviderChannelDraft(
    session,
    openai,
    firstVisit,
    anthropic,
  );
  assert.deepEqual(backToOpenai, source);
  assert.equal(backToOpenai.base_url, "https://relay.example/v1");
  assert.equal(backToOpenai.use_proxy, true);
  assert.deepEqual(backToOpenai.generation_api_policy, {
    default_api: "responses",
    disabled_apis: ["chat_completions"],
  });

  // The restored memory keeps the unvalidated user input instead of re-mapping it.
  backToOpenai.generation_api_policy.disabled_apis = [];
  const secondVisit = activateProviderChannelDraft(
    session,
    anthropic,
    backToOpenai,
    openai,
  );
  assert.equal(secondVisit.base_url, "not a valid root");
  assert.equal(secondVisit.use_proxy, false);
  assert.deepEqual(secondVisit.generation_api_policy, {
    default_api: "messages",
    disabled_apis: [],
  });
  assert.equal(validateChannelConfigDraft(secondVisit, anthropic)?.code, "BASE_URL_INVALID");
  assert.equal(validateChannelConfigDraft(backToOpenai, openai), null);
});

test("openrouter options default on first entry and are restored instead of re-defaulted", () => {
  const session = createProviderChannelDraftSession();
  const source = createChannelConfigDraft(openai);

  const firstVisit = activateProviderChannelDraft(
    session,
    openrouter,
    source,
    openai,
  );
  assert.deepEqual(firstVisit.options, { enforce_parameter_support: true });

  firstVisit.base_url = "https://openrouter.example/v1";
  firstVisit.options.enforce_parameter_support = false;

  const backToOpenai = activateProviderChannelDraft(
    session,
    openai,
    firstVisit,
    openrouter,
  );
  assert.deepEqual(backToOpenai.options, { enforce_parameter_support: true });
  assert.equal("options" in buildChannelConfig(backToOpenai, openai).config, false);

  const restored = activateProviderChannelDraft(
    session,
    openrouter,
    backToOpenai,
    openai,
  );
  assert.deepEqual(restored.options, { enforce_parameter_support: false });
  const payload = buildChannelConfig(restored, openrouter);
  assert.equal(payload.channel_type, "OPENROUTER");
  assert.deepEqual(payload.config.options, { enforce_parameter_support: false });
  assert.equal(payload.config.base_url_override, "https://openrouter.example/v1");
});

test("drafts are deep copies so nested policy and options cannot leak between types", () => {
  const session = createProviderChannelDraftSession();
  const source = createChannelConfigDraft(openai);
  source.generation_api_policy.disabled_apis = ["chat_completions"];

  const onAnthropic = activateProviderChannelDraft(
    session,
    anthropic,
    source,
    openai,
  );
  source.base_url = "https://mutated.example/v1";
  source.generation_api_policy.disabled_apis.push("responses");

  const restored = activateProviderChannelDraft(
    session,
    openai,
    onAnthropic,
    anthropic,
  );
  assert.equal(restored.base_url, "");
  assert.deepEqual(restored.generation_api_policy.disabled_apis, [
    "chat_completions",
  ]);

  restored.generation_api_policy.disabled_apis.push("responses");
  restored.options.enforce_parameter_support = true;
  const roundTrip = activateProviderChannelDraft(
    session,
    anthropic,
    restored,
    openai,
  );
  // Leaving a type remembers the live draft, and that memory stays isolated from others.
  assert.deepEqual(session.drafts.get("OPENAI").generation_api_policy.disabled_apis, [
    "chat_completions",
    "responses",
  ]);
  assert.deepEqual(roundTrip.generation_api_policy, {
    default_api: "messages",
    disabled_apis: ["openai_chat"],
  });
  roundTrip.generation_api_policy.disabled_apis.push("messages");
  const restoredAgain = activateProviderChannelDraft(
    session,
    openai,
    roundTrip,
    anthropic,
  );
  assert.deepEqual(restoredAgain.generation_api_policy.disabled_apis, [
    "chat_completions",
    "responses",
  ]);
  assert.deepEqual(restoredAgain.options, { enforce_parameter_support: true });
});

test("saving serializes only the active channel type and its declared options", () => {
  const session = createProviderChannelDraftSession();
  const cachedForOpenai = createChannelConfigDraft(openai);
  cachedForOpenai.base_url = "https://relay.example/v1";
  cachedForOpenai.generation_api_policy.disabled_apis = ["chat_completions"];

  const openrouterDraft = activateProviderChannelDraft(
    session,
    openrouter,
    cachedForOpenai,
    openai,
  );
  assert.deepEqual(openrouterDraft.generation_api_policy, {
    default_api: "responses",
    disabled_apis: ["chat_completions"],
  });
  openrouterDraft.base_url = "https://openrouter.example/v1";
  openrouterDraft.use_proxy = true;
  openrouterDraft.generation_api_policy.disabled_apis = ["messages"];
  openrouterDraft.options.enforce_parameter_support = false;

  const activeDraft = activateProviderChannelDraft(
    session,
    openai,
    openrouterDraft,
    openrouter,
  );
  const editing = editingData(openai, {
    id: 11,
    revision: 4,
    name: "Provider A",
    provider_key: "provider-a",
  });
  const form = Object.assign(
    createProviderBootstrapFormState(openai, editing),
    activeDraft,
  );

  const openaiPayload = buildProviderUpdatePayload(editing, form, openai);
  assert.equal(openaiPayload.channel_type, "OPENAI");
  assert.equal(openaiPayload.channel_config.channel_type, "OPENAI");
  assert.deepEqual(openaiPayload.channel_config, buildChannelConfig(activeDraft, openai));
  assert.equal("options" in openaiPayload.channel_config.config, false);
  assert.equal(
    openaiPayload.channel_config.config.base_url_override,
    "https://relay.example/v1",
  );
  assert.deepEqual(openaiPayload.channel_config.config.generation_api_policy, {
    default_api: "responses",
    disabled_apis: ["chat_completions"],
  });

  const restoredOpenrouter = activateProviderChannelDraft(
    session,
    openrouter,
    form,
    openai,
  );
  const openrouterForm = Object.assign(
    createProviderBootstrapFormState(openrouter, editing),
    restoredOpenrouter,
  );
  const openrouterPayload = buildProviderUpdatePayload(
    editing,
    openrouterForm,
    openrouter,
  );
  assert.equal(openrouterPayload.channel_type, "OPENROUTER");
  assert.deepEqual(openrouterPayload.channel_config.config, {
    base_url_override: "https://openrouter.example/v1",
    use_proxy: true,
    generation_api_policy: {
      default_api: "responses",
      disabled_apis: ["messages"],
    },
    options: { enforce_parameter_support: false },
  });
});

test("stale switch previews cannot overwrite a newer draft", () => {
  const session = createProviderChannelDraftSession();
  const stale = beginProviderChannelPreview(session);
  invalidateProviderChannelPreview(session);
  assert.equal(providerChannelPreviewTokenIsCurrent(session, stale), false);
  assert.equal(commitProviderChannelPreview(session, stale, "F1"), false);
  assert.equal(providerChannelPreviewIsCurrent(session, "F1"), false);

  const inFlight = beginProviderChannelPreview(session);
  assert.equal(providerChannelPreviewIsCurrent(session, "F2"), false);
  assert.equal(commitProviderChannelPreview(session, inFlight, "F2"), true);
  assert.equal(providerChannelPreviewIsCurrent(session, "F2"), true);
  assert.equal(providerChannelPreviewIsCurrent(session, "F3"), false);

  const older = beginProviderChannelPreview(session);
  const newer = beginProviderChannelPreview(session);
  assert.equal(commitProviderChannelPreview(session, older, "F4"), false);
  assert.equal(commitProviderChannelPreview(session, newer, "F4"), true);
  assert.equal(providerChannelPreviewIsCurrent(session, "F4"), true);

  const pending = beginProviderChannelPreview(session);
  clearProviderChannelDraftSession(session);
  assert.equal(providerChannelPreviewTokenIsCurrent(session, pending), false);
  assert.equal(commitProviderChannelPreview(session, pending, "F5"), false);
});

test("revision conflict rebases the baseline and keeps every local channel draft", () => {
  const session = createProviderChannelDraftSession();
  const editing = editingData(openai, {
    id: 5,
    revision: 3,
    name: "Provider A",
    provider_key: "provider-a",
  });
  const form = createProviderBootstrapFormState(openai, editing);
  form.base_url = "https://relay.example/v1";
  form.generation_api_policy.disabled_apis = ["chat_completions"];

  const openrouterDraft = activateProviderChannelDraft(
    session,
    openrouter,
    form,
    openai,
  );
  openrouterDraft.base_url = "https://openrouter.example/v1";
  openrouterDraft.options.enforce_parameter_support = false;
  const activeDraft = activateProviderChannelDraft(
    session,
    openai,
    openrouterDraft,
    openrouter,
  );

  const token = beginProviderChannelPreview(session);
  assert.equal(commitProviderChannelPreview(session, token, "before-conflict"), true);
  assert.equal(providerChannelPreviewIsCurrent(session, "before-conflict"), true);

  const latestConfig = buildChannelConfig(
    Object.assign(createChannelConfigDraft(openrouter), {
      base_url: "https://server.example/v1",
    }),
    openrouter,
  );
  rebaseEditingProviderDataFromProvider(editing, {
    id: 5,
    current_version_id: 51,
    revision: 9,
    provider_key: "provider-a",
    name: "Server name",
    is_enabled: false,
    deleted_at: null,
    created_at: 1,
    updated_at: 2,
    credential_selection_mode: "RANDOM",
    channel_type: "OPENROUTER",
    channel_config: latestConfig,
  });
  invalidateProviderChannelPreview(session);

  assert.equal(editing.revision, 9);
  assert.equal(editing.name, "Server name");
  assert.equal(editing.is_enabled, false);
  assert.equal(editing.credential_selection_mode, "RANDOM");
  assert.equal(editing.channel_type, "OPENROUTER");
  assert.deepEqual(editing.channel_config, latestConfig);
  assert.equal(providerChannelPreviewIsCurrent(session, "before-conflict"), false);

  assert.equal(session.drafts.size, 2);
  assert.equal(session.drafts.get("OPENAI").base_url, "https://relay.example/v1");
  assert.deepEqual(Object.keys(session.drafts.get("OPENAI")).sort(), [
    "base_url",
    "channel_type",
    "generation_api_policy",
    "location",
    "options",
    "project",
    "use_proxy",
  ]);
  assert.deepEqual(session.drafts.get("OPENROUTER").options, {
    enforce_parameter_support: false,
  });
  const restored = activateProviderChannelDraft(
    session,
    openai,
    activeDraft,
    openrouter,
  );
  assert.equal(restored.base_url, "https://relay.example/v1");
  assert.deepEqual(restored.generation_api_policy.disabled_apis, [
    "chat_completions",
  ]);
});

test("ordinary failure keeps drafts while success, reset and provider switch clear them", () => {
  const session = createProviderChannelDraftSession();
  const source = createChannelConfigDraft(openai);
  source.base_url = "https://relay.example/v1";
  const onVertex = activateProviderChannelDraft(session, vertex, source, openai);
  onVertex.project = "project-a";
  onVertex.location = "us-central1";
  const onCli = activateProviderChannelDraft(session, cliproxy, onVertex, vertex);
  onCli.base_url = "https://deployment.example";
  const backToOpenai = activateProviderChannelDraft(session, openai, onCli, cliproxy);

  const token = beginProviderChannelPreview(session);
  assert.equal(commitProviderChannelPreview(session, token, "saved-draft"), true);

  // A plain save failure only reports the error; every draft and the preview survive.
  assert.equal(session.drafts.size, 3);
  assert.equal(providerChannelPreviewIsCurrent(session, "saved-draft"), true);
  assert.equal(backToOpenai.base_url, "https://relay.example/v1");
  assert.equal(session.drafts.get("CLIPROXYAPI").base_url, "https://deployment.example");

  clearProviderChannelDraftSession(session);
  assert.equal(session.drafts.size, 0);
  assert.equal(providerChannelPreviewIsCurrent(session, "saved-draft"), false);
  assert.equal(providerChannelPreviewTokenIsCurrent(session, token), false);

  // Once cleared, entering a type maps the current draft again instead of restoring memory.
  const remapped = activateProviderChannelDraft(session, vertex, backToOpenai, openai);
  assert.equal(remapped.project, "");
  assert.equal(remapped.location, "");
  assert.equal(remapped.channel_type, "VERTEX_AI");
});

test("channel draft resets retain only current channel configuration fields", () => {
  const session = createProviderChannelDraftSession();
  const onVertex = activateProviderChannelDraft(session, vertex, createChannelConfigDraft(openai), openai);
  clearProviderChannelDraftSession(session);
  assert.equal(session.drafts.size, 0);
  assert.equal(onVertex.channel_type, "VERTEX_AI");
  assert.equal(Object.hasOwn(onVertex, "balance_query_config"), false);
  assert.equal(Object.hasOwn(session, "balance"), false);
});

test("returning to the provider's saved type restores its baseline instead of code defaults", () => {
  const session = createProviderChannelDraftSession();
  const baseline = createChannelConfigDraft(openrouter, {
    channel_type: "OPENROUTER",
    config: {
      base_url_override: "https://openrouter.example/v1",
      use_proxy: true,
      generation_api_policy: {
        default_api: "chat_completions",
        disabled_apis: ["messages"],
      },
      options: { enforce_parameter_support: false },
    },
  });
  const anthropicDraft = createChannelConfigDraft(anthropic);
  anthropicDraft.base_url = "https://anthropic.example";
  anthropicDraft.use_proxy = false;

  const restored = activateProviderChannelDraft(
    session,
    openrouter,
    anthropicDraft,
    anthropic,
    baseline,
  );
  assert.deepEqual(restored, baseline);
  assert.deepEqual(restored.options, { enforce_parameter_support: false });
  assert.equal(restored.base_url, "https://openrouter.example/v1");
  assert.deepEqual(restored.generation_api_policy, {
    default_api: "chat_completions",
    disabled_apis: ["messages"],
  });

  // Local memory still wins over the saved baseline.
  restored.base_url = "https://draft.example/v1";
  const onAnthropic = activateProviderChannelDraft(
    session,
    anthropic,
    restored,
    openrouter,
    baseline,
  );
  const backOnOpenrouter = activateProviderChannelDraft(
    session,
    openrouter,
    onAnthropic,
    anthropic,
    baseline,
  );
  assert.equal(backOnOpenrouter.base_url, "https://draft.example/v1");

  // A baseline for another type never replaces the first-visit mapping rules.
  const mapped = activateProviderChannelDraft(
    createProviderChannelDraftSession(),
    openrouter,
    createChannelConfigDraft(openai),
    openai,
    createChannelConfigDraft(openai),
  );
  assert.equal(mapped.base_url, "");
  assert.deepEqual(mapped.options, { enforce_parameter_support: true });
});

test("the parameter-support option is OpenRouter-only, explicit, and translated", async () => {
  const [fields, en, zh] = await Promise.all([
    readFile(
      new URL(
        "src/pages/provider-edit/components/ProviderChannelConfigFields.vue",
        ROOT,
      ),
      "utf8",
    ),
    readFile(new URL("src/i18n/locales/en/messages.json", ROOT), "utf8").then(JSON.parse),
    readFile(new URL("src/i18n/locales/zh/messages.json", ROOT), "utf8").then(JSON.parse),
  ]);

  assert.match(
    fields,
    /definition\.value\?\.options_shape === "OPENROUTER_PARAMETER_SUPPORT"/,
  );
  assert.match(fields, /v-model="draft\.options\.enforce_parameter_support"/);
  assert.doesNotMatch(fields, /enforce_parameter_support\s*\|\||\|\|\s*true/);
  assert.match(fields, /id="channel-enforce-parameter-support"/);
  assert.match(
    fields,
    /aria-describedby="channel-enforce-parameter-support-help"/,
  );
  assert.match(fields, /min-h-11[\s\S]*?channel-enforce-parameter-support/);
  assert.match(fields, /<Label for="channel-enforce-parameter-support"[\s\S]*?<Switch/);

  for (const locale of [en, zh]) {
    const options = locale.providerEditPage.channel.options;
    assert.equal(typeof options.enforceParameterSupport, "string");
    assert.ok(options.enforceParameterSupport.trim().length > 0);
    assert.ok(options.enforceParameterSupportHelp.trim().length > 10);
    assert.ok(options.enforceParameterSupportHelp.length < 160);
  }
  assert.equal(en.providerEditPage.channel.options.enforceParameterSupport, "Enforce parameter support");
  assert.equal(zh.providerEditPage.channel.options.enforceParameterSupport, "强制参数支持");
});

test("provider edit form wires the draft session lifecycle to its own transitions", async () => {
  const [base, types] = await Promise.all([
    readFile(
      new URL("src/pages/provider-edit/components/ProviderBaseInfoForm.vue", ROOT),
      "utf8",
    ),
    readFile(new URL("src/services/types/providers.ts", ROOT), "utf8"),
  ]);

  assert.match(base, /reactive\(createProviderChannelDraftSession\(\)\)/);
  assert.match(base, /activateProviderChannelDraft\(/);
  assert.match(base, /beginProviderChannelPreview\(/);
  assert.match(base, /commitProviderChannelPreview\(/);
  assert.match(base, /providerChannelPreviewIsCurrent\(/);
  assert.match(
    base,
    /onBeforeUnmount\(\(\) => \{[\s\S]*?clearProviderChannelDraftSession\(/,
  );
  assert.match(
    base,
    /if \(previousId !== undefined && previousId !== providerId\) \{[\s\S]*?clearProviderChannelDraftSession\(/,
  );
  assert.match(
    base,
    /function resetChannelDraft\(\)[\s\S]*?clearProviderChannelDraftSession\(/,
  );
  assert.match(
    base,
    /async function handleBootstrap\(\)[\s\S]*?clearProviderChannelDraftSession\(/,
  );
  assert.match(
    base,
    /async function handleUpdateProvider\(\)[\s\S]*?clearProviderChannelDraftSession\(/,
  );
  assert.match(base, /syncProviderBootstrapFormState/);

  const conflict = base.match(
    /async function refreshProviderAfterRevisionConflict\([\s\S]*?\n\}/,
  )?.[0];
  assert.ok(conflict, "conflict refresh function must exist");
  assert.match(conflict, /rebaseEditingProviderDataFromProvider\(/);
  assert.match(conflict, /invalidateChannelPreview\(/);
  assert.doesNotMatch(conflict, /syncProviderBootstrapFormState\(/);
  assert.doesNotMatch(conflict, /providerService\.(updateProvider|bootstrapProvider)\(/);
  assert.equal(
    (base.match(/providerService\.updateProvider\(/g) ?? []).length,
    1,
    "a revision conflict must never re-submit automatically",
  );
  assert.match(types, /options_shape: ChannelOptionsShape;/);
});


test("Go fixed-session drafts preserve saved values and clear only that field across channel switches", () => {
  const go=definition("OPENCODE_GO"), command=definition("COMMAND_CODE");
  const saved={channel_type:"OPENCODE_GO",config:{base_url_override:null,use_proxy:true,generation_api_policy:{default_api:"chat_completions",disabled_apis:[]},options:{fixed_session_id:"fixed-a"}}};
  const draft=createChannelConfigDraft(go,saved);
  assert.equal(draft.options.fixed_session_id,"fixed-a");
  assert.equal(buildChannelConfig(draft,go).config.options.fixed_session_id,"fixed-a");
  const session=createProviderChannelDraftSession();
  const changed=activateProviderChannelDraft(session,command,draft,go,draft);
  assert.equal(Object.hasOwn(changed.options,"fixed_session_id"),false);
  assert.equal(Object.hasOwn(buildChannelConfig(changed,command).config,"options"),false);
  const back=activateProviderChannelDraft(session,go,changed,command,draft);
  assert.equal(back.options.fixed_session_id,"");
  back.options.fixed_session_id="fixed-b";
  assert.equal(activateProviderChannelDraft(session,go,back,go,draft).options.fixed_session_id,"fixed-b");
  assert.equal(switchChannelConfigDraft(back,go,go).options.fixed_session_id,"fixed-b");
  assert.equal(saved.config.options.fixed_session_id,"fixed-a");
  assert.equal(buildChannelConfig(createChannelConfigDraft(openrouter),openrouter).config.options.fixed_session_id,undefined);
});
