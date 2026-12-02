import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { createContext, runInContext } from "node:vm";
import { parse, compileScript } from "@vue/compiler-sfc";
import ts from "typescript";
import * as vue from "vue";
import * as patch from "../src/utils/requestPatch.ts";
import { normalizeMutationError } from "../src/composables/mutationErrors.ts";

const pending = () => { let resolve; const promise = new Promise(done => { resolve = done; }); return { promise, resolve }; };
const rule = () => ({ version_id: 440, ordinal: 1, placement: "BODY", target: "/reasoning/effort", operation: "SET", value_json: '\"high\"', description: null });
const aggregate = (modelId = 9, extra = {}, rules = [rule()]) => ({ variant: { id: 44, provider_id: 7, model_id: modelId, request_contract: "RESPONSES", current_suffix: "fast", is_enabled: true, expose_in_models: false, ...extra }, rules });
const input = modelId => ({ provider_id: 7, model_id: modelId, request_contract: "RESPONSES", suffix: "fast", enabled: true, expose_in_models: false, rules: [{ placement: "HEADER", target: "x-custom", operation: "SET", value_json: "on", description: null }] });
const definition = { apis: ["RESPONSES", "IMAGES_GENERATIONS", "IMAGES_EDITS", "XAI_IMAGES_EDITS", "OPENAI_EMBEDDINGS"].map(request_contract => ({ request_contract })) };

async function loadComponent(name, modules, props, emit = () => {}) {
  const path = `../src/components/request-patch/${name}.vue`;
  const source = await readFile(new URL(path, import.meta.url), "utf8");
  const parsed = parse(source, { filename: path }); assert.deepEqual(parsed.errors, []);
  const script = compileScript(parsed.descriptor, { id: name }).content;
  const code = ts.transpileModule(script, { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } }).outputText;
  const exports = {};
  runInContext(code, createContext({ exports, require: name => modules[name] ?? {}, AbortController }));
  const scope = vue.effectScope();
  const view = scope.run(() => exports.default.setup(props, { expose() {}, emit }));
  return { view, stop: () => scope.stop() };
}

async function manager(modelId = 9) {
  const calls = [], messages = [], confirms = [], cleanups = [];
  const state = { generation: 1, failure: null, mutation: null, confirmed: true, providers: [], models: [], listWork: null, listStarted: null, listSignal: null };
  let accountChanged;
  const api = {};
  for (const scope of ["Provider", "Model"]) for (const action of ["create", "replace", "delete"]) {
    const name = `${action}${scope}RequestPatchVariant`;
    api[name] = async (...args) => { calls.push({ name, args }); if (state.failure) throw state.failure; if (state.mutation) await state.mutation.promise; return aggregate(modelId); };
  }
  api.listProviderRequestPatchVariants = async (...args) => { calls.push({ name: "listProvider", args }); if (state.listWork && args[0] === 7) { state.listSignal = args[1]; state.listStarted?.resolve(); return state.listWork.promise; } return { variants: state.providers }; };
  api.listModelRequestPatchVariants = async (...args) => { calls.push({ name: "listModel", args }); return { variants: state.models }; };
  for (const scope of ["Provider", "Model"]) api[`explain${scope}RequestPatchVariants`] = async () => ({ evaluation: { executable: true, layers: [], effective_rules: [], conflicts: [] } });
  const props = vue.reactive({ providerId: 7, modelId, channelType: "OPENAI", title: "Patch" });
  const loaded = await loadComponent("RequestPatchVariantManager", {
    vue: { ...vue, onMounted() {}, onBeforeUnmount: fn => cleanups.push(fn) },
    "vue-i18n": { useI18n: () => ({ t: key => key }) },
    "@/services/requestPatch": api,
    "@/store/channelDefinitionStore": { useChannelDefinitionStore: () => ({ byType: new Map([["OPENAI", definition]]), fetchDefinitions: async () => {} }) },
    "@/utils/requestPatch": patch,
    "@/utils/error": { normalizeError: error => error instanceof Error ? error : new Error("Read failed") },
    "@/composables/mutationErrors": { normalizeMutationError },
    "@/services/accountScope": { currentAccountGeneration: () => state.generation, onAccountScopeChange: fn => { accountChanged = fn; return () => {}; } },
    "@/services/uiFeedback": { confirm: async options => { confirms.push(options); return state.confirmed; }, toastController: Object.fromEntries(["success", "warn", "error"].map(kind => [kind, (...args) => messages.push({ kind, args })])) },
  }, props);
  return { ...loaded, api, props, state, calls, messages, confirms, accountChanged: () => { ++state.generation; accountChanged(); }, dispose: () => { cleanups.forEach(fn => fn()); loaded.stop(); }, writes: () => calls.filter(call => /^(create|replace|delete)/.test(call.name)) };
}

test("Patch groups use Source APIs and the exact eight Patch contracts, including Images", async () => {
  assert.deepEqual([...patch.supportedPatchContracts(definition)], ["RESPONSES", "IMAGES_GENERATIONS", "IMAGES_EDITS"]);
  assert.equal(patch.supportedPatchContracts(undefined).size, 0);
  for (const locale of ["en", "zh"]) {
    const messages = JSON.parse(await readFile(new URL(`../src/i18n/locales/${locale}/messages.json`, import.meta.url), "utf8"));
    for (const contract of patch.supportedPatchContracts(definition)) assert.ok(messages.requestPatchVariant.contracts[contract]);
    for (const kind of ["invalid_base_name", "invalid_suffix", "invalid_public_name", "public_name_conflict", "missing_target_model", "missing_provider", "invalid_patch_scope", "duplicate_patch_scope"]) assert.ok(messages.logicalModelPage.registry.diagnostic[kind]);
  }

  assert.deepEqual([...patch.supportedPatchContracts({ apis: [{ request_contract: "SILICONFLOW_IMAGES" }, { request_contract: "OPENROUTER_IMAGES" }] })], ["SILICONFLOW_IMAGES", "OPENROUTER_IMAGES"]);
});

test("empty Patch layers follow Base, Provider suffix and Model inheritance or mask boundaries", () => {
  const state = { ...input(null), rules: [] };
  for (const enabled of [true, false]) for (const suffix of [null, "fast"]) {
    assert.equal(patch.buildRequestPatchVariantPayload({ ...state, enabled, suffix }).error, "rulesRequired");
    assert.equal(patch.buildRequestPatchVariantPayload({ ...state, model_id: 9, enabled, suffix: null }).error, "rulesRequired");
  }
  assert.equal(patch.buildRequestPatchVariantPayload({ ...state, model_id: 9 }).error, "inheritanceRequired");
  assert.equal(patch.buildRequestPatchVariantPayload({ ...state, model_id: 9 }, true).payload.rules.length, 0);
  assert.equal(patch.buildRequestPatchVariantPayload({ ...state, model_id: 9, enabled: false }).payload.enabled, false);
});

test("reserved encoder, credential, request-ID and trace headers reject both Patch operations", () => {
  for (const target of ["Content-Type", "CONTENT-ENCODING", "authorization", "x-any-request-id", "request-id", "traceparent", "baggage", "x-amzn-requestid"]) for (const operation of ["SET", "REMOVE"]) {
    assert.equal(patch.buildRequestPatchRuleInput({ placement: "HEADER", target, operation, value_json_text: '\"custom\"', description: "" }).error, "reservedHeader");
  }
  for (const target of ["Accept", "User-Agent", "anthropic-beta", "x-custom"]) assert.equal(patch.buildRequestPatchRuleInput({ placement: "HEADER", target, operation: "REMOVE", value_json_text: "", description: "" }).error, null);
});

test("Provider and Model Patch saves issue one direct create or replace without preview IDs", async () => {
  for (const modelId of [null, 9]) {
    const h = await manager(modelId);
    try {
      await h.view.refresh();
      assert.deepEqual([...h.view.contractGroups.value].map(group => group.contract), ["IMAGES_EDITS", "IMAGES_GENERATIONS", "RESPONSES"]);
      h.view.openCreate("RESPONSES", false);
      assert.equal(await h.view.saveEditingVariant(input(modelId)), true);
      h.view.openEditor("RESPONSES", "fast", aggregate(modelId));
      assert.equal(await h.view.saveEditingVariant(input(modelId)), true);
      const writes = h.writes(); assert.equal(writes.length, 2);
      assert.equal(writes[0].name, `create${modelId ? "Model" : "Provider"}RequestPatchVariant`);
      assert.equal(writes[1].name, `replace${modelId ? "Model" : "Provider"}RequestPatchVariant`);
      assert.deepEqual(writes[0].args.at(-1), input(modelId));
      assert.deepEqual(writes[1].args.at(-1), input(modelId));
      assert.equal(h.confirms.length, 0);
    } finally { h.dispose(); }
  }
});

test("re-enabling retains the root, rules and hidden state and refuses lost inheritance", async () => {
  const h = await manager();
  try {
    const saved = aggregate(9, { is_enabled: false });
    await h.view.reenableVariant(saved);
    assert.equal(h.writes()[0].name, "replaceModelRequestPatchVariant");
    assert.equal(h.writes()[0].args[2], 44);
    assert.equal(h.writes()[0].args[3].enabled, true);
    assert.equal(h.writes()[0].args[3].expose_in_models, false);
    assert.equal(h.writes()[0].args[3].rules[0].value_json, "high");
    assert.equal(saved.variant.is_enabled, false);
    await h.view.reenableVariant(aggregate(9, { is_enabled: false }, []));
    assert.equal(h.writes().length, 1);
    assert.equal(h.messages.at(-1).args[0], "requestPatchVariant.errors.inheritanceRequired");
    h.state.providers = [aggregate(null)]; await h.view.refresh();
    await h.view.reenableVariant(aggregate(9, { is_enabled: false }, []));
    assert.equal(h.writes().length, 2); assert.equal(h.writes()[1].args[3].rules.length, 0);
  } finally { h.dispose(); }
});

test("Patch deletion uses ordinary confirmation and DELETE for enabled or disabled configurations", async () => {
  const h = await manager();
  try {
    h.state.confirmed = false; await h.view.deleteVariant(aggregate()); assert.equal(h.writes().length, 0);
    h.state.confirmed = true; await h.view.deleteVariant(aggregate(9, { is_enabled: false }));
    assert.equal(h.writes().length, 1); assert.equal(h.writes()[0].name, "deleteModelRequestPatchVariant");
    assert.deepEqual([...h.writes()[0].args], [7, 9, 44]);
    assert.equal(h.confirms.at(-1).description, "requestPatchVariant.deleteModelDescription");
    assert.equal(h.view.busyIds.value.size, 0);
  } finally { h.dispose(); }
});

test("committed publication failure refreshes once and is never written a second time", async () => {
  const h = await manager();
  try {
    h.state.failure = { response: { status: 503, data: { code: 1202, committed: true, resource: { type: "REQUEST_PATCH", receipt: { resource_kind: "REQUEST_PATCH", resource_id: 44, revision: 7 } } } } };
    assert.equal(await h.view.saveEditingVariant(input(9)), true);
    assert.equal(h.writes().length, 1);
    assert.equal(h.calls.filter(call => call.name === "listProvider").length, 1);
    assert.equal(h.messages.filter(message => message.kind === "warn").length, 1);
    h.state.failure = { response: { status: 409, data: { code: 1210, msg: "name conflict" } } };
    h.view.openEditor("RESPONSES", "fast", aggregate());
    await assert.rejects(h.view.saveEditingVariant(input(9)), error => error === h.state.failure);
    assert.equal(h.writes().length, 2); assert.equal(h.view.isEditorOpen.value, true);
  } finally { h.dispose(); }
});

test("Patch mutation completion after account change cannot refresh or close a new editor", async () => {
  const h = await manager();
  try {
    h.state.mutation = pending(); h.view.openCreate("RESPONSES", false);
    const saving = h.view.saveEditingVariant(input(9));
    h.accountChanged(); h.view.openCreate("IMAGES_EDITS", false);
    h.state.mutation.resolve(); assert.equal(await saving, false);
    assert.equal(h.view.isEditorOpen.value, true); assert.equal(h.view.editingContract.value, "IMAGES_EDITS");
    assert.equal(h.calls.filter(call => call.name === "listProvider").length, 0);
    assert.equal(h.messages.length, 0);
  } finally { h.dispose(); }
});


test("Patch editor rejects empty Base, retains failed drafts and prevents duplicate saves or late closure", async () => {
  const writes = [], emitted = []; let work = null, fail = true;
  const props = vue.reactive({ open: true, providerId: 7, requestContract: "RESPONSES", modelId: 9, initialSuffix: null, variant: null, canInheritRules: false, onSave: async payload => {
    writes.push(payload);
    if (fail) throw { response: { status: 409, data: { code: 1210, msg: "name conflict" } } };
    if (work) await work.promise;
    return true;
  } });
  const h = await loadComponent("RequestPatchVariantEditor", {
    vue, "vue-i18n": { useI18n: () => ({ t: key => key }) },
    "@vueuse/core": { useMediaQuery: () => vue.ref(false) },
    "@/utils/requestPatch": patch, "@/composables/mutationErrors": { normalizeMutationError },
  }, props, (...args) => emitted.push(args));
  try {
    await h.view.handleSave(); assert.equal(writes.length, 0);
    assert.equal(h.view.formError.value, "requestPatchVariant.errors.rulesRequired");
    h.view.draft.value.rules = [{ placement: "HEADER", target: "x-custom", operation: "SET", value_json_text: '\"on\"', description: "" }];
    await h.view.handleSave(); assert.equal(writes.length, 1); assert.equal(h.view.formError.value, "name conflict");
    assert.equal(h.view.draft.value.rules[0].target, "x-custom"); assert.equal(emitted.length, 0);
    fail = false; work = pending();
    const saving = h.view.handleSave(); await h.view.handleSave(); assert.equal(writes.length, 2);
    props.open = false; await vue.nextTick(); props.open = true; await vue.nextTick();
    work.resolve(); await saving; assert.equal(emitted.length, 0); assert.equal(h.view.isSaving.value, false);
    h.view.draft.value.expose_in_models = true; h.view.draft.value.enabled = false; await vue.nextTick();
    assert.equal(h.view.draft.value.expose_in_models, false);
    h.view.draft.value.enabled = true; await vue.nextTick(); assert.equal(h.view.draft.value.expose_in_models, false);
  } finally { h.stop(); }
});

test("Patch scope change aborts pending reads and fences late configuration or Explain results", { timeout: 3000 }, async () => {
  const h = await manager(); const old = pending();
  try {
    h.state.listWork = old; h.state.listStarted = pending();
    const reading = h.view.refresh(); await h.state.listStarted.promise;
    assert.equal(h.state.listSignal.aborted, false);
    h.props.providerId = 8; await vue.nextTick(); await h.view.refresh();
    assert.equal(h.state.listSignal.aborted, true);
    old.resolve({ variants: [aggregate(null)] }); await reading;
    assert.equal(h.view.providerVariants.value.length, 0);
    assert.equal(h.view.loadError.value, null);
    assert.equal(h.view.isLoading.value, false);
  } finally { old.resolve({variants:[]}); h.dispose(); }
});

test("native Patch service uses owner-scoped POST, PUT and body-free DELETE URLs", async () => {
  const calls = [], request = Object.fromEntries(["post", "put", "delete"].map(method => [method, async (...args) => { calls.push({method,args}); return {}; }]));
  const source = await readFile(new URL("../src/services/requestPatch.ts",import.meta.url),"utf8");
  const code = ts.transpileModule(source,{compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText;
  const exports={};runInContext(code,createContext({exports,require:name=>name==="./http"?{request}:{}}));
  for(const modelId of [null,9]) {
    const scope=modelId?"Model":"Provider",owner=modelId?[7,9]:[7];
    await exports[`create${scope}RequestPatchVariant`](...owner,input(modelId));
    await exports[`replace${scope}RequestPatchVariant`](...owner,44,input(modelId));
    await exports[`delete${scope}RequestPatchVariant`](...owner,44);
  }
  assert.deepEqual(calls.map(call=>call.method),["post","put","delete","post","put","delete"]);
  for(const[index,base]of[[0,"/api/admin/provider/7/request-patches"],[3,"/api/admin/provider/7/models/9/request-patches"]]) {
    assert.equal(calls[index].args[0],base);assert.equal(calls[index+1].args[0],`${base}/44`);assert.equal(calls[index+2].args[0],`${base}/44`);
    assert.equal(calls[index+2].args.length,1);assert.deepEqual(calls[index].args[1],input(index?9:null));
  }
});
