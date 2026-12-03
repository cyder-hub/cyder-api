import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { createContext, runInContext } from "node:vm";
import { parse, compileScript } from "@vue/compiler-sfc";
import ts from "typescript";
import * as vue from "vue";
import { DiagnosticRunner, summarizeDiagnosticReceipts } from "../src/pages/provider-edit/composables/diagnosticRunner.ts";
import * as accountScope from "../src/services/accountScope.ts";
import * as targetBindings from "../src/pages/provider-edit/composables/diagnosticTargetBindings.ts";

const flush = () => new Promise(resolve => setImmediate(resolve));
const deferred = () => {
  let resolve, reject;
  const promise = new Promise((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
};
const plain = value => JSON.parse(JSON.stringify(value));
const plan = (count = 1) => ({
  fingerprint: "synthetic-preview", max_requests: count, involved_images: 0,
  items: Array.from({ length: count }, (_, index) => ({
    model_id: index + 1, model_name: "model", provider_credential_id: 8,
    api: { channel_type: "OPENAI", api_id: "chat_completions" },
    case_id: "CONVERSATION_TEXT_NON_STREAMING", executable: true,
    execution_credential: `synthetic-case-${index}`,
  })),
});
const receipt = id => ({ result: {
  status: "SUCCEEDED", request_ids: [id], known_costs: [], unknown_cost_request_count: 0,
} });
const summary = amount => ({ knownCostTotals: [{ currency: "USD", amountPicos: amount }], unknownCostRequestCount: 0, items: [] });

async function load(path, modules, component = false, globals = {}) {
  let source = await readFile(new URL(`../src/${path}`, import.meta.url), "utf8");
  if (component) {
    const parsed = parse(source, { filename: path }); assert.deepEqual(parsed.errors, []);
    source = compileScript(parsed.descriptor, { id: "diagnostic-lifecycle" }).content;
  }
  const code = ts.transpileModule(source, { compilerOptions: {
    module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022,
  } }).outputText;
  const exports = {};
  runInContext(code, createContext({ exports, require: name => modules[name] ?? {},
    AbortController, DOMException, Error, ...globals }), { filename: path });
  return exports;
}
async function controllerFixture() {
  const plans = [], executions = [], unmounts = [], events = new Map();
  const module = await load("pages/provider-edit/composables/useModelDiagnostics.ts", {
    vue: { ...vue, onBeforeUnmount: callback => unmounts.push(callback) },
    "./diagnosticRunner": { DiagnosticRunner },
    "@/services/modelDiagnostics": {
      planModelDiagnostics: (provider, payload, signal) => {
        const control = deferred(); plans.push({ provider, payload, signal, control }); return control.promise;
      },
      executeModelDiagnostic: (provider, credential, signal) => {
        const control = deferred(); executions.push({ provider, credential, signal, control }); return control.promise;
      },
    },
  }, false, { window: {
    addEventListener: (name, callback) => events.set(name, callback),
    removeEventListener: (name, callback) => { assert.equal(events.get(name), callback); events.delete(name); },
  } });
  return { controller: module.useModelDiagnostics(), diagnosticPlanItemId: module.diagnosticPlanItemId, plans, executions, events,
    unmount: () => { for (const callback of unmounts) callback(); } };
}
const selection = { entry_kind: "MODEL_QUICK", model_id: 1 };

test("unmount invalidates a preview even when transport ignores abort", async () => {
  const f = await controllerFixture(), changes = [];
  const pending = f.controller.prepareAndStart("row", 2, selection, {
    onPreview: () => changes.push("preview"), onPrepared: () => changes.push("prepared"),
  });
  const rejected = assert.rejects(pending, { name: "AbortError" });
  assert.equal(f.controller.isRunning.value, true);
  f.unmount();
  assert.ok(f.plans[0].signal.aborted);
  f.plans[0].control.resolve(plan());
  await rejected;
  assert.equal(f.plans.length, 1, "PREPARE must never be sent after leaving");
  assert.equal(f.executions.length, 0);
  assert.deepEqual(changes, []);
  assert.equal(f.controller.isRunning.value, false);
  assert.equal(f.events.size, 0);
  await assert.rejects(f.controller.prepareAndStart("row", 2, selection), { name: "AbortError" });
});

test("late prepare success and error cannot publish or dispatch after unmount", async () => {
  for (const fails of [false, true]) {
    const f = await controllerFixture(), changes = [];
    const pending = f.controller.prepareAndStart("row", 2, selection, { preview: plan(), onPrepared: () => changes.push("prepared") });
    const rejected = assert.rejects(pending, { name: "AbortError" });
    assert.equal(f.plans[0].payload.intent, "PREPARE");
    f.unmount();
    if (fails) f.plans[0].control.reject(new Error("late network rejection"));
    else f.plans[0].control.resolve(plan());
    await rejected;
    assert.deepEqual(changes, []);
    assert.equal(f.executions.length, 0);
    assert.equal(f.controller.isRunning.value, false);
  }
});

test("a preview or prepared callback that closes its run prevents the next HTTP dispatch", async () => {
  for (const stage of ["preview", "prepared"]) {
    const f = await controllerFixture();
    const options = stage === "preview"
      ? { onPreview: () => f.controller.cancel("row") }
      : { preview: plan(), onPrepared: () => f.controller.cancel("row") };
    const pending = f.controller.prepareAndStart("row", 2, selection, options);
    const rejected = assert.rejects(pending, { name: "AbortError" });
    f.plans[0].control.resolve(plan());
    await rejected;
    assert.equal(f.plans.length, 1);
    assert.equal(f.executions.length, 0);
  }
});

test("rerunning a group ignores old summaries and receipts while the new run remains active", async () => {
  const f = await controllerFixture();
  const old = f.controller.prepareAndStart("row", 2, selection, { preview: plan(4) });
  const oldRejected = assert.rejects(old, { name: "AbortError" });
  f.plans[0].control.resolve(plan(4)); await flush();
  assert.equal(f.executions.length, 3);
  const stale = [...f.executions];
  const fresh = f.controller.prepareAndStart("row", 2, selection, { preview: plan(4) });
  await oldRejected;
  assert.ok(stale.every(call => call.signal.aborted));
  f.plans[1].control.resolve(plan(4));
  for (const call of stale) call.control.resolve(receipt("stale-request"));
  await flush();
  assert.equal(f.controller.isRunning.value, true);
  assert.ok([...f.controller.itemStates.values()].every(state => state.result === null));
  const newCalls = f.executions.slice(3);
  assert.equal(newCalls.length, 3);
  for (const [index, call] of newCalls.entries()) call.control.resolve(receipt(`fresh-${index}`));
  await flush();
  assert.equal(f.executions.length, 7);
  f.executions[6].control.resolve(receipt("fresh-3"));
  const result = await fresh;
  assert.deepEqual(plain(result.summary.requestIds), ["fresh-0", "fresh-1", "fresh-2", "fresh-3"]);
  assert.equal(f.controller.isRunning.value, false);
  f.unmount();
});

test("pagehide stops pending HTTP work and a new page starts with empty memory", async () => {
  const f = await controllerFixture();
  const pending = f.controller.prepareAndStart("row", 2, selection);
  const rejected = assert.rejects(pending, { name: "AbortError" });
  f.events.get("pagehide")();
  f.plans[0].control.resolve(plan()); await rejected;
  assert.equal(f.plans.length, 1);
  assert.equal(f.executions.length, 0);
  f.unmount();
  const fresh = await controllerFixture();
  assert.equal(fresh.controller.itemStates.size, 0);
  assert.equal(fresh.plans.length, 0);
  assert.equal(fresh.executions.length, 0);
  fresh.unmount();
});

async function dialogFixture(diagnostics) {
  const runs = [], cancellations = [], unmounts = [];
  const props = vue.reactive({ open: true, providerId: 2,
    model: { id: 1, public_name: "model", capabilities: ["CONVERSATION"] },
    apis: [{ id: "chat_completions" }], disabledApis: [], credentialForm: "API_KEY",
    credentials: [{ id: 8, is_enabled: true, credential_form: "API_KEY" }], models: [],
    controller: diagnostics?.controller ?? { itemStates: new Map(), cancel: id => cancellations.push(id),
      prepareAndStart: (group, provider, selected, options) => {
        const control = deferred(); runs.push({ group, provider, selected, options, control }); return control.promise;
      } },
  });
  const module = await load("pages/provider-edit/components/ProviderDiagnosticDialog.vue", {
    vue: { ...vue, onBeforeUnmount: callback => unmounts.push(callback) },
    "vue-i18n": { useI18n: () => ({ t: key => key, te: () => false }) },
    "@/services/modelDiagnostics": { planModelDiagnostics: async () => plan() },
    "@/services/uiFeedback": { confirm: async () => true },
    "../composables/diagnosticRunner": { summarizeDiagnosticReceipts },
    "../composables/diagnosticViewModel": {
      availableDiagnosticCases: () => [{ id: "CONVERSATION_TEXT_NON_STREAMING", defaultSelected: true }],
      formatDiagnosticPicos: value => value,
    },
    "../composables/useModelDiagnostics": { diagnosticPlanItemId: diagnostics?.diagnosticPlanItemId ?? (item => String(item.model_id)) },
  }, true);
  const scope = vue.effectScope();
  const view = scope.run(() => module.default.setup(props, { expose() {}, emit() {} }));
  await flush();
  return { props, view, runs, cancellations, unmount: () => { for (const callback of unmounts) callback(); scope.stop(); } };
}

test("interrupting displayed results retains completed costs and dispatched billing uncertainty", async () => {
  const f = await controllerFixture(), dialog = await dialogFixture(f);
  const run = dialog.view.startRun(true);
  f.plans[0].control.resolve(plan(5)); await flush();
  f.executions[0].control.resolve({ result: {
    ...receipt("completed-request").result,
    known_costs: [{ currency: "USD", amount_picos: "17" }], unknown_cost_request_count: 1,
  } });
  await flush();
  assert.equal(f.executions.length, 4);
  dialog.view.cancelRun(true);
  await run;
  assert.equal(dialog.view.phase.value, "results");
  assert.equal(dialog.view.running.value, false);
  assert.equal(dialog.view.previewError.value, null);
  assert.deepEqual(plain(dialog.view.knownCostTotals.value), [{ currency: "USD", amountPicos: "17" }]);
  assert.equal(dialog.view.unknownCostCount.value, 4);
  assert.deepEqual(plain(dialog.view.resultRows.value.map(row => row.status)), [
    "SUCCEEDED", "INTERRUPTED", "INTERRUPTED", "INTERRUPTED", "NOT_EXECUTED",
  ]);
  for (const call of f.executions.slice(1)) call.control.resolve(receipt("late-request"));
  await flush();
  assert.equal(f.executions.length, 4);
  assert.deepEqual(plain(dialog.view.knownCostTotals.value), [{ currency: "USD", amountPicos: "17" }]);
  assert.equal(dialog.view.unknownCostCount.value, 4);
  dialog.unmount(); f.unmount();
});

test("a connection failure retains the advanced cost summary and cancels pending plans", async () => {
  const f = await controllerFixture(), dialog = await dialogFixture(f);
  const run = dialog.view.startRun(true);
  f.plans[0].control.resolve(plan(5)); await flush();
  f.executions[0].control.resolve({ result: {
    ...receipt("completed-request").result,
    known_costs: [{ currency: "USD", amount_picos: "17" }], unknown_cost_request_count: 1,
  } });
  await flush();
  assert.equal(f.executions.length, 4);
  const pending = f.controller.prepareAndStart("pending-preview", 2, selection);
  const rejected = assert.rejects(pending, { name: "AbortError" });
  f.executions[1].control.reject(new Error("Connection lost"));
  await run;
  assert.equal(dialog.view.running.value, false);
  assert.deepEqual(plain(dialog.view.knownCostTotals.value), [{ currency: "USD", amountPicos: "17" }]);
  assert.equal(dialog.view.unknownCostCount.value, 4);
  assert.equal(dialog.view.costSummary.value, "17 · providerEditPage.diagnostics.unknownCost");
  assert.deepEqual(plain(dialog.view.resultRows.value.map(row => row.status)), [
    "SUCCEEDED", "FAILED", "INTERRUPTED", "INTERRUPTED", "NOT_EXECUTED",
  ]);
  assert.ok(f.plans[1].signal.aborted);
  f.plans[1].control.resolve(plan());
  await rejected;
  for (const call of f.executions.slice(2)) {
    assert.ok(call.signal.aborted);
    call.control.resolve(receipt("late-request"));
  }
  await flush();
  assert.equal(f.executions.length, 4);
  assert.equal(dialog.view.unknownCostCount.value, 4);
  dialog.unmount(); f.unmount();
});

test("when the first diagnostic connection fails without a receipt, cost remains unknown", async () => {
  const f = await controllerFixture(), dialog = await dialogFixture(f);
  const run = dialog.view.startRun(true);
  f.plans[0].control.resolve(plan()); await flush();
  f.executions[0].control.reject(new Error("Connection lost"));
  await run;
  assert.equal(dialog.view.running.value, false);
  assert.equal(dialog.view.unknownCostCount.value, 1);
  assert.equal(dialog.view.costSummary.value, "providerEditPage.diagnostics.costStatus.UNKNOWN · providerEditPage.diagnostics.unknownCost");
  dialog.unmount(); f.unmount();
});

test("an interrupted summary is rejected when the controller is unmounted or the run is superseded", async () => {
  for (const superseded of [false, true]) {
    const f = await controllerFixture();
    const pending = f.controller.prepareAndStart("row", 2, selection, { preview: plan() });
    const rejected = assert.rejects(pending, { name: "AbortError" });
    f.plans[0].control.resolve(plan()); await flush();
    f.controller.cancel("row", { preserveSummary: true });
    let fresh;
    if (superseded) {
      fresh = f.controller.prepareAndStart("row", 2, selection, { preview: plan() });
      f.plans[1].control.resolve(plan(0));
    } else f.unmount();
    await rejected;
    if (fresh) { await fresh; f.unmount(); }
    f.executions[0].control.resolve(receipt("stale-request"));
    await flush();
  }
});

test("closing results cancels once, late callbacks do not overwrite a new run, and preview collapse keeps execution", async () => {
  const f = await dialogFixture();
  const old = f.view.startRun(true); await flush();
  assert.equal(f.view.phase.value, "results");
  assert.equal(f.view.running.value, true);
  assert.deepEqual(f.cancellations, [], "config preview collapse is not closing results");
  f.props.open = false;
  assert.deepEqual(f.cancellations, ["advanced:1"]);
  f.props.open = true; await flush();
  const fresh = f.view.startRun(true); await flush();
  f.runs[0].options.onPreview({ ...plan(), fingerprint: "old" });
  f.runs[0].options.onPrepared({ ...plan(), fingerprint: "old" });
  f.runs[0].control.resolve({ summary: summary("999") }); await old;
  assert.equal(f.view.running.value, true);
  assert.equal(f.view.prepared.value, null);
  assert.deepEqual(plain(f.view.knownCostTotals.value), []);
  f.runs[1].control.resolve({ summary: summary("17") }); await fresh;
  assert.equal(f.view.running.value, false);
  assert.deepEqual(plain(f.view.knownCostTotals.value), [{ currency: "USD", amountPicos: "17" }]);
  f.unmount();
  assert.deepEqual(f.cancellations, ["advanced:1"]);
});

test("changing the advanced target or unmounting cancels its captured old group", async () => {
  const f = await dialogFixture();
  const old = f.view.startRun(true); await flush();
  f.props.model = { ...f.props.model, id: 2 }; await flush();
  assert.deepEqual(f.cancellations, ["advanced:1"]);
  const fresh = f.view.startRun(true); await flush();
  f.unmount();
  assert.deepEqual(f.cancellations, ["advanced:1", "advanced:2"]);
  f.runs[0].control.reject(new Error("old target failure"));
  f.runs[1].control.resolve({ summary: summary("17") });
  await Promise.all([old, fresh]);
  assert.equal(f.view.running.value, false);
  assert.equal(f.view.previewError.value, null);
});

test("late model-library metadata cannot open a dialog or dispatch after leaving", async () => {
  const details = [], definitions = deferred(), unmounts = [], calls = [], notices = [];
  const module = await load("pages/model/composables/useLibraryModelDiagnostics.ts", {
    vue: { ...vue, onBeforeUnmount: callback => unmounts.push(callback) },
    "vue-i18n": { useI18n: () => ({ t: key => key }) },
    "@/services/providers": { getProviderDetail: () => { const control = deferred(); details.push(control); return control.promise; } },
    "@/services/uiFeedback": { toastController: { error: (...args) => notices.push(args) } },
    "@/store/channelDefinitionStore": { useChannelDefinitionStore: () => ({ fetchDefinitions: () => definitions.promise }) },
    "@/pages/provider-edit/composables/useModelDiagnostics": {
      useModelDiagnostics: () => ({ itemStates: new Map(), prepareAndStart: (...args) => calls.push(args) }),
    },
    "@/pages/provider-edit/composables/diagnosticTargetBindings": { LatestDiagnosticTargetBindings: class {} },
  });
  const scope = vue.effectScope();
  const view = scope.run(() => module.useLibraryModelDiagnostics());
  const model = { id: 1, provider_id: 2, capabilities: ["HOSTED_IMAGE_TOOL"] };
  const quick = view.startQuick(model), advanced = view.openAdvanced(model);
  for (const unmount of unmounts) unmount(); scope.stop();
  details[0].resolve({ models: [{ id: 3, is_enabled: true, capabilities: ["CONVERSATION", "CONVERSATION_IMAGE_OUTPUT"] }] });
  details[1].reject(new Error("late metadata failure")); definitions.resolve([]);
  await Promise.all([quick, advanced]);
  assert.equal(view.quickDialogOpen.value, false);
  assert.equal(view.advancedOpen.value, false);
  assert.deepEqual(calls, []);
  assert.deepEqual(notices, []);
});

test("a connection failure cancels pending model-library plans and allows a successful retry", async () => {
  for (const stage of ["PREVIEW", "PREPARE"]) {
    const f = await controllerFixture(), unmounts = [], notices = [];
    const module = await load("pages/model/composables/useLibraryModelDiagnostics.ts", {
      vue: { ...vue, onBeforeUnmount: callback => unmounts.push(callback) },
      "vue-i18n": { useI18n: () => ({ t: key => key }) },
      "@/services/uiFeedback": { toastController: {
        error: (...args) => notices.push(["error", ...args]),
        success: (...args) => notices.push(["success", ...args]),
        warn: (...args) => notices.push(["warn", ...args]),
      } },
      "@/store/channelDefinitionStore": { useChannelDefinitionStore: () => ({}) },
      "@/pages/provider-edit/composables/useModelDiagnostics": {
        useModelDiagnostics: () => f.controller, diagnosticPlanItemId: f.diagnosticPlanItemId,
      },
      "@/pages/provider-edit/composables/diagnosticTargetBindings": targetBindings,
    });
    const scope = vue.effectScope();
    const view = scope.run(() => module.useLibraryModelDiagnostics());
    const first = { id: 1, provider_id: 2, capabilities: ["CONVERSATION"] };
    const second = { ...first, id: 2 };
    const secondPlan = plan(); secondPlan.items[0].model_id = second.id;
    await view.startQuick(first);
    f.plans[0].control.resolve(plan()); await flush();
    f.plans[1].control.resolve(plan()); await flush();
    await view.startQuick(second);
    if (stage === "PREPARE") { f.plans[2].control.resolve(secondPlan); await flush(); }
    const pending = f.plans.at(-1);
    assert.equal(pending.payload.intent, stage);
    assert.equal(view.states[second.id].status, "queued");
    f.executions[0].control.reject(new Error("lost execution connection")); await flush();
    assert.ok(pending.signal.aborted);
    pending.control.reject(new Error("planning transport aborted")); await flush();
    assert.equal(view.states[first.id].status, "error", "cancelled execution must retain its terminal state");
    assert.equal(view.states[second.id], undefined, "cancelled planning must release the quick-run guard");
    assert.deepEqual(notices, []);
    const previousPlans = f.plans.length;
    await view.startQuick(second);
    assert.equal(f.plans.length, previousPlans + 1, "retry must start a new preview");
    f.plans.at(-1).control.resolve(secondPlan); await flush();
    f.plans.at(-1).control.resolve(secondPlan); await flush();
    assert.equal(f.executions.length, 2);
    f.executions[1].control.resolve(receipt("retry-request")); await flush();
    assert.equal(view.states[second.id].status, "success");
    assert.equal(notices.length, 1);
    assert.equal(notices[0][0], "success");
    for (const unmount of unmounts) unmount(); scope.stop(); f.unmount();
  }
});


test("an execution connection failure invalidates other pending prepares before they can dispatch", async () => {
  const f = await controllerFixture(), published = [];
  const first = f.controller.prepareAndStart("one", 2, selection, { preview: plan() });
  const firstRejected = assert.rejects(first, { name: "AbortError" });
  f.plans[0].control.resolve(plan()); await flush();
  const second = f.controller.prepareAndStart("two", 2, selection, {
    preview: plan(), onPrepared: () => published.push("late prepare"),
  });
  const secondRejected = assert.rejects(second, { name: "AbortError" });
  f.executions[0].control.reject(new Error("lost execution connection")); await flush();
  assert.equal(f.executions.length, 1);
  assert.ok(f.plans[1].signal.aborted);
  f.plans[1].control.resolve(plan());
  await Promise.all([firstRejected, secondRejected]);
  assert.deepEqual(published, []);
  assert.equal(f.executions.length, 1);
  assert.equal(f.plans.length, 2);
  assert.equal(f.controller.isRunning.value, false);
  f.unmount();
});

async function providerPageFixture() {
  const notices = [], events = new Map(), unmounts = [], runs = [], previews = [];
  let leave, update, allowLeave = true, cancellations = 0;
  const controller = {
    itemStates: new Map(), isRunning: vue.ref(false),
    cancelAll: () => { cancellations += 1; },
    prepareAndStart: (group, provider, selected, options) => {
      const control = deferred(); runs.push({ group, provider, selected, options, control }); return control.promise;
    },
  };
  const model = { id: 1, is_enabled: true, public_name: "model", capabilities: ["CONVERSATION"] };
  const modules = {
    vue: { ...vue, onBeforeUnmount: callback => unmounts.push(callback) },
    "vue-i18n": { useI18n: () => ({ t: key => key }) },
    "vue-router": {
      useRoute: () => ({ query: {} }), useRouter: () => ({}),
      onBeforeRouteLeave: callback => { leave = callback; },
      onBeforeRouteUpdate: callback => { update = callback; },
    },
    "./composables/useProviderEdit": { useProviderEdit: () => ({
      isLoading: vue.ref(false), errorMsg: vue.ref(null), pageTitle: vue.ref("Provider"),
      editingData: vue.ref({ id: 2, channel_type: "OPENAI", models: [model], provider_credentials: [] }),
    }) },
    "./useModelDiagnostics": { useModelDiagnostics: () => controller },
    "./diagnosticTargetBindings": targetBindings,
    "@/store/channelDefinitionStore": { useChannelDefinitionStore: () => ({ byType: new Map() }) },
    "@/services/accountScope": accountScope,
    "@/services/modelDiagnostics": { planModelDiagnostics: (provider, selected, signal) => {
      const control = deferred(); previews.push({ signal, control }); return control.promise;
    } },
    "@/services/uiFeedback": {
      confirm: async () => allowLeave,
      toastController: { success: value => notices.push(value), warn: value => notices.push(value), error: value => notices.push(value) },
    },
    "./diagnosticViewModel": { quickDiagnosticNeedsDialog: () => true },
  };
  const module = await load("pages/provider-edit/composables/useProviderDiagnostics.ts", modules, false, {
    window: { addEventListener: (name, callback) => events.set(name, callback), removeEventListener: name => events.delete(name) },
  });
  const scope = vue.effectScope();
  const provider = vue.ref({ id: 2, channel_type: "OPENAI", models: [model], provider_credentials: [] });
  const settled = [];
  const view = scope.run(() => module.useProviderDiagnostics(provider, {onSettled: id => settled.push(id)}));
  return { view, provider, settled, events, controller, runs, previews, notices, update: (to, from) => update(to, from), leave: () => leave(), allow: value => { allowLeave = value; },
    cancellations: () => cancellations, unmount: () => { for (const callback of unmounts) callback(); scope.stop(); } };
}

test("starting from the quick preview closes only configuration and does not cancel the execution", async () => {
  const f = await providerPageFixture();
  f.view.quickDialogOpen.value = true; await flush();
  f.previews[0].control.resolve(plan()); await flush();
  const run = f.view.startQuickDiagnostic(); await flush();
  assert.equal(f.view.quickDialogOpen.value, false);
  assert.equal(f.runs.length, 1);
  assert.equal(f.cancellations(), 0);
  f.runs[0].control.resolve({ summary: summary("17") }); await run;
  assert.equal(f.cancellations(), 0);
  assert.equal(f.notices.length, 1);
  f.unmount();
});

test("accepting route leave stops the run immediately; declining keeps it active", async () => {
  const f = await providerPageFixture(); f.controller.isRunning.value = true;
  f.allow(false); assert.equal(await f.leave(), false);
  assert.equal(f.cancellations(), 0);
  f.allow(true); assert.equal(await f.leave(), true);
  assert.equal(f.cancellations(), 1);
  f.unmount();
});

test("shared provider preview is aborted on target change and never fills the new Provider",async()=>{
 const f=await providerPageFixture();f.view.quickDialogOpen.value=true;await flush();const request=f.previews[0];
 f.provider.value={...f.provider.value,id:99};assert.equal(request.signal.aborted,true);request.control.resolve(plan());await flush();
 assert.equal(f.view.quickPreview.value,null);assert.equal(f.view.quickDialogOpen.value,false);assert.deepEqual(plain(f.view.modelDiagnosticStates),{});assert.equal(f.runs.length,0);f.unmount();
});
test("shared provider late PREPARE and completion cannot bind or notify after switching owner",async()=>{
 const f=await providerPageFixture();f.view.quickPreview.value=plan();const running=f.view.startQuickDiagnostic();await flush();
 f.provider.value={...f.provider.value,id:99};assert.throws(()=>f.runs[0].options.onPrepared(plan()),{name:"AbortError"});f.runs[0].control.resolve({summary:summary("17")});await running;
 assert.deepEqual(plain(f.view.modelDiagnosticStates),{});assert.deepEqual(f.notices,[]);f.unmount();
});
test("shared provider account cutover and pagehide cancel previews and clear row state",async()=>{
 for(const action of [()=>accountScope.acceptAccountSubject({user_id:99,username:"next",nickname:"",role:"user",is_enabled:true}), f=>f.events.get("pagehide")()]){
 accountScope.acceptAccountSubject({user_id:1,username:"manager",nickname:"",role:"manager",is_enabled:true});const f=await providerPageFixture();f.view.modelDiagnosticStates[1]={status:"success"};f.view.quickDialogOpen.value=true;await flush();
 const preview=f.previews[0];action(f);assert.equal(preview.signal.aborted,true);assert.deepEqual(plain(f.view.modelDiagnosticStates),{});preview.control.resolve(plan());await flush();assert.equal(f.view.quickPreview.value,null);assert.equal(f.runs.length,0);f.unmount();accountScope.clearAccountSubject();
 }
});
test("shared provider route-id updates preserve the existing confirmation and cancellation contract",async()=>{
 const f=await providerPageFixture();f.controller.isRunning.value=true;f.allow(false);assert.equal(await f.update({params:{id:"3"}},{params:{id:"2"}}),false);assert.equal(f.cancellations(),0);
 f.allow(true);assert.equal(await f.update({params:{id:"3"}},{params:{id:"2"}}),true);assert.equal(f.cancellations(),1);f.unmount();
});
test("completion marks only the captured Provider stale without performing another request",async()=>{
 const f=await providerPageFixture();f.controller.isRunning.value=true;f.controller.isRunning.value=false;assert.deepEqual(f.settled,[2]);assert.equal(f.previews.length,0);assert.equal(f.runs.length,0);
 f.controller.isRunning.value=true;f.provider.value={...f.provider.value,id:99};f.controller.isRunning.value=false;assert.deepEqual(f.settled,[2,2]);assert.equal(f.previews.length,0);f.unmount();
});

test("cancelled pending Provider preparation releases queued row guards without losing completed facts",async()=>{
 const f=await providerPageFixture();f.view.quickPreview.value=plan();const run=f.view.startQuickDiagnostic();await flush();assert.equal(f.view.modelDiagnosticsBusy.value,true);
 f.runs[0].control.reject(new DOMException("planning cancelled","AbortError"));await run;
 assert.equal(f.view.modelDiagnosticStates[1].status,"error");assert.equal(f.view.modelDiagnosticsBusy.value,false);assert.equal(f.view.modelDiagnosticStates[1].result,undefined);assert.deepEqual(f.notices,[]);f.unmount();
});
