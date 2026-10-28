import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { createContext, runInContext } from "node:vm";
import { parse, compileScript } from "@vue/compiler-sfc";
import ts from "typescript";
import * as vue from "vue";
import * as recordState from "../src/pages/account-record/recordState.ts";
import * as modelState from "../src/pages/account-model/modelState.ts";
import * as amounts from "../src/utils/exactAmounts.ts";
import * as selfStatistics from "../src/pages/account-statistics/statisticsState.ts";
import * as selfStatisticsPresentation from "../src/pages/account-statistics/statisticsPresentation.ts";
import * as homePresentation from "../src/pages/account-home/homePresentation.ts";
import * as policyState from "../src/pages/account-sensitive-content/policyState.ts";
import * as sensitiveSummary from "../src/components/sensitive-content/summaryView.ts";
import { createInitialRead } from "../src/services/initialRead.ts";
import * as personalRead from "../src/pages/personalRead.ts";
import { createSelfHomeState } from "../src/pages/account-home/homeState.ts";
import * as creditState from "../src/pages/account-credit/creditState.ts";
import * as homeState from "../src/pages/account-home/homeState.ts";
import * as personalPresentation from "../src/pages/personalStatisticsPresentation.ts";
import * as analysisPresentation from "../src/pages/account-statistics/analysisPresentation.ts";
import * as statisticsQuery from "../src/pages/account-statistics/statisticsQuery.ts";
import * as operationsPresentation from "../src/utils/operationsStatisticsPresentation.ts";
import * as calendarDates from "@internationalized/date";

// Execute the real component setup with controlled HTTP/lifecycle inputs.
async function setup(path, dependencies, document = {}, props = {}) {
  const source = await readFile(new URL(`../src/${path}`, import.meta.url), "utf8");
  const { descriptor, errors } = parse(source, { filename: path });
  assert.deepEqual(errors, []);
  const script = compileScript(descriptor, { id: "refresh-regression" });
  const code = ts.transpileModule(script.content, {
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
  }).outputText;
  const mounted = [], unmounted = [], watchers = [];
  const modules = {
    vue: { ...vue, onMounted: callback => mounted.push(callback), onBeforeUnmount: callback => unmounted.push(callback), onUnmounted: callback => unmounted.push(callback), watch: (source, callback) => { watchers.push({ source, callback }); return () => {}; } },
    "@/i18n": { useAppI18n: () => ({ t: key => key, locale: vue.ref("en") }) },
    "@/services/initialRead": { createInitialRead },
    "@/services/performance": { beginPageMeasurement: () => null },
    "../personalRead": personalRead,
    "./homeState": homeState,
    "../personalStatisticsPresentation": personalPresentation,
    "./analysisPresentation": analysisPresentation,
    "./statisticsQuery": statisticsQuery,
    "@internationalized/date": calendarDates,
    "@/utils/operationsStatisticsPresentation": operationsPresentation,
    ...dependencies,
  };
  const exports = {};
  const context = createContext({ exports, require: name => modules[name] ?? {}, AbortController, document, setTimeout, clearTimeout });
  runInContext(code, context, { filename: path });
  const emitted = [];
  return { view: exports.default.setup(props, { expose() {}, emit: (...args) => emitted.push(args) }), emitted, mounted, unmounted, watchers, template: descriptor.template };
}
const settled = () => new Promise(resolve => setImmediate(resolve));

async function records(listOptions = async () => ({ current_items: [], items: [], total: 0 }), delayedBack = false) {
  const requests = [];
  let backCount = 0;
  const route = { query: {} }, history = [{}];
  let component;
  function navigate(query) {
    const previous = route.query;
    route.query = query;
    for (const watcher of component.watchers) watcher.callback(query, previous);
  }
  let rows = Array.from({ length: 100 }, (_, index) => 100 - index);
  component = await setup("pages/account-record/SelfRecordPage.vue", {
    "vue-router": { useRoute: () => route, useRouter: () => ({ push({ query }) { history.push(query); navigate(query); }, back() { backCount++; const step = () => { history.pop(); navigate(history.at(-1)); }; if (delayedBack) queueMicrotask(step); else step(); }, replace({ query }) { history[history.length - 1] = query; navigate(query); } }) },
    "./recordState": recordState,
    "@/components/sensitive-content/summaryView": sensitiveSummary,
    "@/services/selfErrors": { selfQueryReason: () => "UNAVAILABLE" },
    "@/services/accountScope": { accountVerificationState: () => ({ pending: false }), onAccountScopeChange: () => () => {}, onAccountVerificationChange: () => () => {} },
    "@/services/selfRecords": {
      async listSelfRecords(filters, cursor, signal) {
        requests.push({ filters: { ...filters }, cursor, signal });
        const selected = rows.filter(id => cursor === null || id < Number(cursor));
        const items = selected.slice(0, 20).map(id => ({ id }));
        return { items, total: rows.length, next_cursor: selected.length > 20 ? String(items.at(-1).id) : null };
      },
      listSelfRecordOptions: listOptions,
      async getSelfRecordDetail(requestId) { return { summary: { request_id: requestId } }; },
    },
  });
  for (const mount of component.mounted) mount();
  await settled();
  return { ...component, requests, backCount: () => backCount, insert: id => rows.unshift(id) };
}

test("repeated overlay dismissal before history navigation completes only goes back once", async () => {
  const { view, requests, backCount } = await records(undefined, true);
  view.changeFilters({ status: "SUCCESS" }); await settled();
  view.go(2); await settled();
  const snapshot = view.result.value, reads = requests.length;
  await view.openDetail({ request_id: "00000000-0000-0000-0000-000000000001" }); await settled();
  view.dismissDetail(); view.dismissDetail();
  assert.equal(backCount(), 1);
  assert.equal(view.selectedId.value, "");
  await settled();
  assert.equal(view.result.value, snapshot);
  assert.equal(view.page.value, 2);
  assert.equal(view.filters.value.status, "SUCCESS");
  assert.equal(requests.length, reads);
});

test("reapplying record filters rebuilds the cursor series and never serves pages from the previous snapshot", async () => {
  const component = await records(), { view } = component;
  view.go(2); await settled();
  assert.equal(view.result.value.items[0].id, 80);
  view.go(3); await settled();
  view.go(1); await settled();
  component.insert(101);
  await view.changeFilters({ ...view.filters.value }); await settled();
  assert.equal(view.page.value, 1);
  assert.equal(view.result.value.items[0].id, 101);
  view.go(2); await settled();
  assert.equal(view.result.value.items[0].id, 81);
  assert.equal(view.result.value.items.at(-1).id, 62);
  view.go(3); await settled();
  assert.equal(view.result.value.items[0].id, 61);
  assert.deepEqual(component.requests.map(request => request.cursor), [null, "81", "61", null, "82", "62"]);
});

test("applying record filters from a later page starts at page one and retains filters", async () => {
  const component = await records(), { view } = component;
  view.changeFilters({ status: "ERROR", model_id: "7" }); await settled();
  view.go(2); await settled();
  component.insert(101);
  view.changeFilters({ ...view.filters.value }); await settled();
  assert.equal(view.page.value, 1);
  assert.equal(view.result.value.items[0].id, 101);
  assert.deepEqual(component.requests.at(-1).filters, { status: "ERROR", model_id: "7" });
  assert.equal(component.requests.filter(request => request.cursor === null).length, 3);
});

test("closing record details preserves filters and the exact later-page cursor snapshot without another list read", async () => {
  const { view, requests } = await records();
  view.changeFilters({ model_id: "7", status: "SUCCESS", received_at_from: 1000 }); await settled();
  view.go(2); await settled();
  view.go(3); await settled();
  const held = { filters: view.filters.value, result: view.result.value, cursors: view.cursors.value, pages: view.loadedPages.value };
  const before = requests.length;
  await view.openDetail({ request_id: "00000000-0000-0000-0000-000000000001" }); await settled();
  assert.equal(view.detail.value.summary.request_id, "00000000-0000-0000-0000-000000000001");
  view.dismissDetail(); await settled();
  assert.equal(view.selectedId.value, "");
  assert.equal(view.page.value, 3);
  assert.equal(view.filters.value, held.filters);
  assert.equal(view.result.value, held.result);
  assert.equal(view.cursors.value, held.cursors);
  assert.equal(view.loadedPages.value, held.pages);
  assert.equal(requests.length, before);
  view.go(2); await settled();
  assert.equal(requests.length, before, "cached earlier pages also remain available");
});

test("personal record protection is hidden without matches and retained for matched or replaced facts", async () => {
  const { view } = await records();
  const summary = { schema_version: 1, status: "EVALUATED", policy_revision: 1, candidates: 0, replacements: 0, mappings: 0, restorations: 0, failure_reason: null, rules: [] };
  for (const value of [null, summary, { ...summary, status: "DISABLED" }, { ...summary, schema_version: 2 }]) {
    view.detail.value = { sensitive_content: value };
    assert.equal(view.hasSensitiveMatches.value, false);
  }
  for (const field of ["candidates", "replacements", "mappings", "restorations"]) {
    view.detail.value = { sensitive_content: { ...summary, [field]: 1 } };
    assert.equal(view.hasSensitiveMatches.value, true);
  }
});

test("record overview separates timing, input, output and cache metrics with units on labels", async () => {
  const { view } = await records();
  view.detail.value = { summary: { upstream_request_sent_after_ms: 34, first_token_after_ms: 234, total_duration_ms: 1234, actual_response_mode: "STREAMING", usage: { primary_output_tokens: "4", known_input_tokens: "2000", known_output_tokens: "4", known_cache_read_input_tokens: "1000" } } };
  assert.deepEqual(Array.from(view.overviewMetrics.value, ({ key, value, unit }) => ({ key, value, unit })), [
    { key: "tps", value: "3", unit: "tok/s" },
    { key: "duration", value: "1.234", unit: "s" },
    { key: "ttft", value: "0.234", unit: "s" },
    { key: "input", value: "2,000", unit: undefined },
    { key: "output", value: "4", unit: undefined },
    { key: "cache", value: "50%", unit: undefined },
  ]);
  assert.equal(view.overviewMetrics.value.find(metric => metric.key === "input").exact, undefined);
  assert.equal(view.usage(view.detail.value.summary), "2,000 / 4 · 50%");
});

test("date selection applies immediately while incomplete or invalid times never query", async () => {
  const { view, requests } = await records();
  view.chooseTimeBound("from", "2026-10-27T01:00:00"); await settled();
  assert.equal(requests.at(-1).filters.received_at_from, new Date("2026-10-27T01:00:00").getTime());
  const count = requests.length;
  view.chooseTimeBound("to", "2026-10-27T12:"); await settled();
  assert.equal(requests.length, count);
  assert.equal(view.timeError.value, false);
  view.chooseOperation("CONVERSATION"); await settled();
  view.chooseProtocol("RESPONSES"); await settled();
  assert.equal(requests.at(-1).filters.received_at_to, undefined, "enumerations cannot apply an incomplete time");
  const validReads = requests.length;
  view.chooseTimeBound("to", "2026-10-27T00:00:00"); await settled();
  assert.equal(view.timeError.value, true);
  assert.equal(requests.length, validReads);
  view.chooseTimeBound("to", "2026-10-27T23:59:59"); await settled();
  assert.equal(view.timeError.value, false);
  assert.equal(requests.at(-1).filters.received_at_to, new Date("2026-10-27T23:59:59").getTime());
  assert.equal(requests.at(-1).filters.downstream_protocol, "RESPONSES");
  const sameReads = requests.length;
  view.chooseTimeBound("to", "2026-10-27T23:59:59"); await settled();
  assert.equal(requests.length, sameReads, "unchanged selection does not repeat a query");
  view.chooseTimeBound("from", ""); await settled();
  assert.equal(requests.at(-1).filters.received_at_from, undefined, "clearing a bound also applies immediately");
  view.reset(); await settled();
  assert.equal(view.draftFrom.value, "");
  assert.equal(view.draftTo.value, "");
  assert.deepEqual(requests.at(-1).filters, {});
});

test("record model options merge the complete current directory before paginated history and prefer current labels", async () => {
  const physical = (id, name) => ({ kind: "PHYSICAL", id: String(id), name, provider_id: "7", provider_name: "Provider" });
  const directory = Array.from({ length: 125 }, (_, index) => physical(index + 1, `Current ${index + 1}`));
  const old = physical(1, "Old name"), retired = physical(200, "Disabled old model");
  const logical = { kind: "LOGICAL", id: "1", name: "Logical one", provider_id: null, provider_name: null };
  const optionReads = [];
  const { view } = await records(async (search, offset) => {
    optionReads.push({ search, offset });
    if (search === "Old name") return { current_items: [], items: [old], total: 1 };
    return { current_items: [...directory, logical], items: offset === 0 ? [old, retired] : [physical(201, "Retired second")], total: 3 };
  });
  assert.equal(view.currentOptions.value.length, 126, "unused directory entries are not limited to 100 or the 20 visible records");
  assert.equal(view.modelOptions.value.length, 127);
  assert.equal(view.physicalOptions.value.find(option => option.id === "1").name, "Current 1");
  view.chooseModel(old); await settled();
  assert.equal(view.modelLabel.value, "Provider / Current 1", "cached historical selection cannot overwrite a current label");
  await view.loadOptions(false);
  assert.equal(optionReads.at(-1).offset, 2, "history offset counts raw history rows, excluding the directory and deduplication");
  assert.equal(view.hasMoreOptions.value, false);
  assert.ok(view.modelOptions.value.some(option => option.id === "201"));
  view.optionSearch.value = "Old name";
  await view.loadOptions(true);
  assert.equal(view.modelOptions.value.length, 1);
  assert.equal(view.modelLabel.value, "Provider / Old name", "old names remain searchable after rename");
  view.clearScope();
  assert.equal(view.modelOptions.value.length, 0, "account changes clear directory, history and selected labels together");
});

test("late record directory responses cannot restore options after an account change", async () => {
  let finish, signal;
  const { view } = await records((_search, _offset, requestSignal) => {
    signal = requestSignal;
    return new Promise(resolve => { finish = resolve; });
  });
  view.clearScope();
  assert.equal(signal.aborted, true);
  finish({ current_items: [{ kind: "LOGICAL", id: "1", name: "Old account model" }], items: [], total: 0 });
  await settled();
  assert.equal(view.currentOptions.value.length, 0);
  assert.equal(view.modelOptions.value.length, 0);
});

test("FX mounted while hidden remains idle; failed reads retain a deduplicated retry", async t => {
  t.mock.timers.enable({ apis: ["setTimeout", "setInterval"] });
  const document = { visibilityState: "hidden" };
  let reads = 0, finish;
  const component = await setup("pages/dashboard/components/DashboardFxRates.vue", {
    "@/services/accountScope": { onAccountScopeChange: () => () => {} },
    "@/services/fxRates": { getCurrentFxRates: () => { reads++; return new Promise(resolve => { finish = resolve; }); } },
  }, document);
  for (const mount of component.mounted) mount();
  assert.equal(reads, 0);
  assert.equal(component.view.loading.value, false, "refresh must remain enabled when no request started");
  document.visibilityState = "visible";
  t.mock.timers.tick(65000);
  assert.equal(reads, 0, "visibility and elapsed time do not poll business data");
  assert.doesNotMatch(component.template.content, /common\.refresh/);
  const refresh = component.view.load;
  const first = refresh(); await refresh();
  assert.equal(reads, 1);
  assert.equal(component.view.loading.value, true);
  finish({ health: "DISABLED" }); await first;
  assert.equal(component.view.loading.value, false);
  assert.equal(component.view.rates.value.health, "DISABLED");
});

test("model search debounces input, deduplicates trimmed queries and cancels work on reset or account verification", async t => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const reads = [];
  let verification = { pending: false }, verify;
  const { view, unmounted } = await setup("pages/account-model/SelfModelPage.vue", {
    "./modelState": modelState,
    "@/store/authStore": { useAuthStore: () => ({ subject: { user_id: 1 } }) },
    "@/services/accountScope": {
      accountVerificationState: () => verification,
      onAccountScopeChange: () => () => {},
      onAccountVerificationChange: callback => { verify = callback; return () => {}; },
    },
    "@/services/selfModels": { async listSelfModels(filters) { reads.push({ ...filters }); return { items: [], total: 0, providers: [], access_state_id: "current" }; } },
  });
  await view.load();
  view.scheduleSearch("mo"); t.mock.timers.tick(200);
  view.scheduleSearch("model"); t.mock.timers.tick(299);
  assert.equal(reads.length, 1);
  t.mock.timers.tick(1); await settled();
  assert.equal(reads.length, 2); assert.equal(reads.at(-1).search, "model");
  view.scheduleSearch(" model "); t.mock.timers.tick(1000); await settled();
  view.applySearch(); assert.equal(reads.length, 2, "unchanged Enter and surrounding spaces do not reload");
  view.scheduleSearch("queued"); view.clearSearch(); await settled(); t.mock.timers.tick(1000);
  assert.equal(reads.length, 3); assert.equal(reads.at(-1).search, undefined);
  view.scheduleSearch("reset me"); view.reset(); await settled(); const afterReset = reads.length;
  t.mock.timers.tick(1000); assert.equal(reads.length, afterReset);
  view.scheduleSearch("old account"); view.clearScope(); t.mock.timers.tick(1000);
  assert.equal(reads.length, afterReset);
  view.scheduleSearch("verification"); verification = { pending: true }; verify(verification);
  t.mock.timers.tick(1000); assert.equal(reads.length, afterReset);
  for (const unmount of unmounted) unmount();
});

test("personal analysis uses the complete model directory with current labels, isolated paging and account fencing", async () => {
  const reads = [], usages = [], urlWrites = [];
  let generation = 1, pending;
  const route = { query: {} };
  const { view, template } = await setup("pages/account-statistics/SelfStatisticsPage.vue", {
    "vue-router": { useRoute: () => route, useRouter: () => ({ push: value => { route.query = value.query; urlWrites.push(value); }, replace: value => { route.query = value.query; urlWrites.push(value); } }) },
    "./statisticsState": selfStatistics,
    "./statisticsPresentation": selfStatisticsPresentation,
    "@/pages/account-record/recordState": recordState,
    "@/utils/exactAmounts": amounts,
    "@/services/accountScope": { currentAccountGeneration: () => generation, accountVerificationState: () => ({ pending: false, failed: false }), onAccountScopeChange: () => () => {}, onAccountVerificationChange: () => () => {} },
    "@/services/selfStatistics": { async resolveSelfStatistics(time) { return { time, timezone: "UTC", as_of_ms: 10000, current: { start_ms: 0, end_ms: 10000 }, previous: null, adjustments: {} }; }, async getSelfCurrent(input) { usages.push(input); return null; }, async getSelfModelsStatistics() { return null; } },
    "@/services/selfRecords": { listSelfRecordOptions(search, offset, signal) { reads.push({ search, offset, signal }); return new Promise(resolve => { pending = resolve; }); } },
  }, { visibilityState: "visible" });
  view.loadModels();
  pending({ current_items: [{ kind: "PHYSICAL", id: "9007199254740993", name: "Unused current", provider_id: "1", provider_name: "Provider" }], items: [{ kind: "PHYSICAL", id: "9007199254740993", name: "Old current" }, { kind: "LOGICAL", id: "2", name: "Old logical" }], total: 3 }); await settled();
  assert.equal(view.modelOptions.value.length, 2); assert.equal(view.modelOptions.value[0].name, "Unused current");
  assert.deepEqual(reads.map(({search, offset}) => ({search, offset})), [{search:"",offset:0}]);
  view.chooseModel(view.modelOptions.value[0]); await settled();
  assert.equal(usages.at(-1).filters.model.id, "9007199254740993"); assert.equal(view.modelLabel.value, "Provider / Unused current");
  view.loadModels(false); assert.equal(reads.at(-1).offset, 2);
  view.clearScope(); assert.equal(reads.at(-1).signal.aborted, true);
  pending({ current_items: [], items: [{kind:"LOGICAL",id:"3",name:"Old account"}], total:3 }); await settled();
  assert.equal(view.modelOptions.value.length, 0);
  view.loadModels(); generation++; pending({ current_items: [{kind:"LOGICAL",id:"4",name:"Stale"}], items:[], total:0 }); await settled();
  assert.equal(view.modelOptions.value.length, 0);
  const filters = template.content.slice(template.content.indexOf('data-self-statistics-filters'), template.content.indexOf('<SelfErrorNotice v-if="state.resolution'));
  assert.doesNotMatch(filters, /data-self-statistics-grouping|selfStatistics\.modelType/);
  assert.match(filters, /RECORD_OPERATIONS/); assert.doesNotMatch(filters, /data-self-more-filters/); assert.match(filters, /data-self-filter="OPERATION"/);
  assert.equal(urlWrites.at(-1).query.model_id, undefined);
});

test("personal price rows omit repeated token units and currency while keeping per-request prices explicit", async () => {
  const scene = { currency: "USD", bands: [] };
  const { view } = await setup("pages/account-model/SelfPriceMatrix.vue", {
    "@/utils/exactAmounts": amounts,
    "@/pages/rate-card/composables/pricingProfileEditor": { selectorId: selector => selector.kind === "REQUEST_COUNT" ? "request" : "token_input_uncached" },
  }, {}, { scene });
  const token = { unit:"MILLION_TOKENS", selector:{kind:"USAGE"}, flat_amount_picos:"12340000" };
  assert.equal(view.unitAmount(token), "0.00001234");
  const request = { unit:"ITEM", selector:{kind:"REQUEST_COUNT"}, flat_amount_picos:"1000000000000" };
  assert.equal(view.unitAmount(request), "$1/selfModels.requestUnit");
  scene.currency = "CNY";
  assert.equal(view.unitAmount(request), "¥1/selfModels.requestUnit");
  assert.equal(view.unitAmount(undefined), "/");
});

test("price columns use the default profile first across all tiers and preserve exact spec and request prices", async () => {
  const item = amount => ({selector:{kind:'USAGE'},unit:'MILLION_TOKENS',flat_amount_picos:amount,spec_dimensions:null,spec_rows:[],unmatched_spec_default_amount_picos:null});
  const image = {...item(null),unit:'ITEM',spec_dimensions:{width_height:true},spec_rows:[{spec:{width:1024,height:1024},amount_picos:'12340000'}],unmatched_spec_default_amount_picos:'0'};
  const base = [item('2000000000000'),{...item('1000000000000'),selector:{kind:'REQUEST_COUNT'},unit:'ITEM'},image];
  const defaults = {kind:'PERIODIC_DEFAULT',bands:[{min_basis_quantity:'0',items:base},{min_basis_quantity:'1000',items:[item('1500000000000'),base[1],image]}]};
  const alternate = {kind:'PERIODIC_ALTERNATE',bands:[{min_basis_quantity:'0',items:[item('500000000000'),base[1],image]},{min_basis_quantity:'1000',items:[item('250000000000'),base[1],image]}]};
  const scene = vue.reactive({currency:'USD',bands:alternate.bands,profiles:[alternate,defaults],selected_profile:'PERIODIC_ALTERNATE'});
  const { view } = await setup('pages/account-model/SelfPriceMatrix.vue', {
    '@/utils/exactAmounts':amounts,
    '@/pages/rate-card/composables/pricingProfileEditor':{selectorId:selector=>selector.kind==='REQUEST_COUNT'?'request':'image'},
  }, {}, {scene});
  assert.deepEqual(Array.from(view.profiles.value,profile=>profile.kind),['PERIODIC_DEFAULT','PERIODIC_ALTERNATE']);
  assert.deepEqual(Array.from(view.bands.value,band=>band.min_basis_quantity),['0','1000']);
  assert.equal(view.rows.value.length,3);
  for (const [band,expected] of [[0,['2','0.5']],[1,['1.5','0.25']]]) assert.deepEqual(Array.from(view.profiles.value,profile=>view.unitAmount(view.itemAt(profile,band,0))),expected);
  assert.equal(view.unitAmount(view.itemAt(view.profiles.value[0],1,1)),'$1/selfModels.requestUnit');
  assert.equal(view.amount(image.spec_rows[0].amount_picos,image),'$0.00001234/selfModels.imageUnit');
  assert.equal(view.amount(image.unmatched_spec_default_amount_picos,image),'$0/selfModels.imageUnit');
  scene.profiles=[{...defaults,kind:'STANDARD',bands:[defaults.bands[0]]}];
  assert.equal(view.profiles.value.length,1);assert.equal(view.bands.value.length,1);
});

test('sensitive content mounts despite its initial loading placeholder and supports retry and verification recovery', async () => {
  const reads=[];let verification={pending:false,failed:false},verify,scope;
  const value=revision=>({revision,policy:{presets:[],exact_rules:[],excluded_provider_ids:[]}});
  const component=await setup('pages/account-sensitive-content/SelfSensitiveContentPage.vue', {
    './policyState':policyState,
    'vue-router':{onBeforeRouteLeave:()=>{}},
    '@vueuse/core':{useMediaQuery:()=>vue.ref(true)},
    '@/services/selfErrors':{selfQueryReason:()=> 'UNAVAILABLE'},
    '@/services/accountScope':{accountVerificationState:()=>verification,onAccountScopeChange:callback=>{scope=callback;return()=>{};},onAccountVerificationChange:callback=>{verify=callback;return()=>{};}},
    '@/services/selfSensitiveContent':{getSelfSensitiveContent:signal=>new Promise((resolve,reject)=>reads.push({signal,resolve,reject}))},
  });
  const state=component.view;
  assert.equal(state.loading.value,true);
  for(const mount of component.mounted)mount();
  assert.equal(reads.length,1,'a loading placeholder cannot block the first HTTP request');
  await state.load();assert.equal(reads.length,1,'in-flight reads remain deduplicated');
  reads[0].resolve(value(1));await settled();
  assert.equal(state.loading.value,false);assert.equal(state.view.value.revision,1);
  const failure=state.load();reads[1].reject(new Error('offline'));await failure;
  assert.equal(state.error.value,true);assert.equal(state.loading.value,false);
  const retry=state.load();reads[2].resolve(value(2));await retry;
  assert.equal(state.error.value,false);assert.equal(state.view.value.revision,2);
  verification={pending:true,failed:false};verify(verification);assert.equal(state.view.value,null);
  await state.load();assert.equal(reads.length,3);
  verification={pending:false,failed:false};verify(verification);assert.equal(reads.length,4,'verified access reloads the cleared policy');
  reads[3].resolve(value(3));await settled();assert.equal(state.view.value.revision,3);
  const old=state.load();scope();assert.equal(reads[4].signal.aborted,true);
  const fresh=state.load();reads[4].resolve(value(4));await old;
  assert.equal(state.loading.value,true);assert.equal(state.view.value,null);
  reads[5].resolve(value(5));await fresh;assert.equal(state.view.value.revision,5);assert.equal(state.loading.value,false);
});

test('rejected policy saves retain the draft and display failures after further edits', async () => {
  const initial={revision:1,limits:{exact_rules:20,exact_text_bytes:1024,target_bytes:1024,affix_bytes:64,digest_lengths:[8,16,24,32,64],exact_default_prefix:'[test-',default_suffix:']'},catalog:[{rule_id:'private_key',default_prefix:'[key-'}],providers:[],warnings:[],policy:{presets:[{rule_id:'private_key',enabled:false,action:'REPLACE',hash:policyState.defaultHash()}],exact_rules:[],excluded_provider_ids:[]}};
  let status=400,reads=0,writes=0;
  const {view:state}=await setup('pages/account-sensitive-content/SelfSensitiveContentPage.vue',{
    './policyState':policyState,'vue-router':{onBeforeRouteLeave:()=>{}},
    '@/services/accountScope':{accountVerificationState:()=>({pending:false}),onAccountScopeChange:()=>()=>{},onAccountVerificationChange:()=>()=>{}},
    '@/services/selfSensitiveContent':{
      getSelfSensitiveContent:async()=>{reads++;return initial;},
      saveSelfSensitiveContent:async()=>{writes++;if(status)throw {response:{status}};return {...initial,revision:2,policy:policyState.copyDraft(state.draft.value)};},
    },
  });
  await state.load();state.draft.value.presets[0].enabled=true;
  for(status of [400,413,422]){
    const draft=state.draft.value;
    await state.save();
    assert.equal(state.draft.value,draft,'rejections preserve all unsaved edits');
    assert.equal(state.dirty.value,true);assert.equal(state.readRequired.value,false);assert.equal(state.saving.value,false);
    assert.equal(state.visibleMessage.value,'INVALID');
    state.draft.value.presets[0].hash.prefix+='edited';
    assert.equal(state.visibleMessage.value,'INVALID','further edits cannot hide the rejection');
  }
  assert.equal(writes,3);assert.equal(reads,1,'known rejections do not read back or replay');
  status=0;await state.save();assert.equal(state.visibleMessage.value,'SAVED');
  state.draft.value.presets[0].enabled=false;assert.equal(state.visibleMessage.value,null,'only success becomes stale after edits');
  for(const message of ['CONFLICT','UNCERTAIN','READBACK_FAILED']){
    state.message.value=message;assert.equal(state.visibleMessage.value,message);
  }
});

test('sensitive policy keeps all three edits in one draft and sends one complete save; discard restores the saved policy', async () => {
  const limits={exact_rules:20,exact_text_bytes:1024,target_bytes:1024,affix_bytes:64,digest_lengths:[8,16,24,32,64],exact_default_prefix:'[test-',default_suffix:']'};
  const initial={revision:1,limits,catalog:[{rule_id:'private_key',default_prefix:'[key-'}],providers:Array.from({length:9},(_,i)=>({id:i+1,name:`Channel ${i+1}`})),warnings:[],policy:{format_version:1,presets:[{rule_id:'private_key',enabled:false,action:'REPLACE',hash:policyState.defaultHash()}],exact_rules:[{id:'saved-id',original:'saved-value',enabled:true,action:'REPLACE',replacement:{mode:'CUSTOM',text:'saved-marker'},final_target:'saved-marker'}],excluded_provider_ids:[99]}};
  const saved=[],previews=[];let reads=0,finish;
  const component=await setup('pages/account-sensitive-content/SelfSensitiveContentPage.vue',{
    './policyState':policyState,'vue-router':{onBeforeRouteLeave:()=>{}},'@vueuse/core':{useMediaQuery:()=>vue.ref(true)},
    '@/services/selfErrors':{selfQueryReason:()=> 'UNAVAILABLE'},
    '@/services/accountScope':{accountVerificationState:()=>({pending:false}),onAccountScopeChange:()=>()=>{},onAccountVerificationChange:()=>()=>{}},
    '@/services/selfSensitiveContent':{
      getSelfSensitiveContent:async()=>{reads++;return initial;},
      saveSelfSensitiveContent:(revision,draft)=>{saved.push({revision,draft:JSON.parse(JSON.stringify(draft))});return new Promise(resolve=>{finish=resolve;});},
      previewSelfSensitiveContent:async(text,draft,provider)=>{previews.push({text,draft:JSON.parse(JSON.stringify(draft)),provider});return {outcome:'UNMATCHED'};},
    },
  });
  const state=component.view;for(const mount of component.mounted)mount();await settled();
  state.draft.value.presets[0].enabled=true;state.toggleProvider(5,true);
  state.applyExact({...policyState.newExactRule(),original:'new-entry-value',replacement:{mode:'CUSTOM',text:'replacement-marker'}},null);
  assert.equal(state.dirty.value,true);assert.equal(saved.length,0,'adding an exact entry is not an independent save');
  assert.equal(state.view.value.policy.exact_rules.length,1);assert.equal(state.view.value.policy.presets[0].enabled,false);
  state.previewText.value='new-entry-value';await state.runPreview();
  assert.equal(saved.length,0);assert.equal(previews[0].draft.exact_rules.length,2);assert.deepEqual(previews[0].draft.excluded_provider_ids,[5,99]);
  const saving=state.save();await state.save();assert.equal(saved.length,1,'repeated save cannot submit twice');
  assert.equal(saved[0].revision,1);assert.equal(saved[0].draft.presets[0].enabled,true);assert.equal(saved[0].draft.exact_rules[1].original,'new-entry-value');assert.deepEqual(saved[0].draft.excluded_provider_ids,[5,99]);
  finish({...initial,revision:2,policy:{...saved[0].draft,exact_rules:saved[0].draft.exact_rules.map((rule,i)=>({...rule,id:rule.id??'new-saved-id',final_target:i?'replacement-marker':'saved-marker'}))}});await saving;
  assert.equal(state.dirty.value,false);assert.equal(state.view.value.revision,2);assert.equal(reads,1);
  state.draft.value.presets[0].enabled=false;state.draft.value.exact_rules.splice(0,1);state.toggleProvider(99,false);state.preview.value={outcome:'UNMATCHED'};
  state.discardChanges();assert.equal(state.dirty.value,false);assert.equal(state.preview.value,null);assert.equal(state.draft.value.presets[0].enabled,true);assert.equal(state.draft.value.exact_rules.length,2);assert.deepEqual(Array.from(state.draft.value.excluded_provider_ids),[5,99]);assert.equal(saved.length,1);
  state.providerSearch.value='Channel 5';assert.equal(state.filteredProviders.value.length,1);assert.equal(state.filteredProviders.value[0].id,5);assert.ok(state.providerOptions.value.some(option=>option.id===99),'retained unavailable exclusions can still be removed');
});

test('blocking an exact entry needs no replacement and confirming it only emits a draft update', async()=>{
  const limits={exact_rules:20,exact_text_bytes:1024,target_bytes:1024,affix_bytes:64,digest_lengths:[8,16,24,32,64],exact_default_prefix:'[test-',default_suffix:']'};
  const {view,emitted}=await setup('pages/account-sensitive-content/ExactRuleSheet.vue',{'./policyState':policyState,'@vueuse/core':{useMediaQuery:()=>vue.ref(true)}},{},{open:true,index:null,rules:[],limits});
  view.rule.value={...policyState.newExactRule(),original:'matched-secret-value',action:'BLOCK',replacement:{mode:'CUSTOM',text:''}};
  assert.equal(view.error.value,null);assert.equal(view.appliedRule.value.replacement.mode,'HASH');assert.equal(view.rule.value.replacement.mode,'CUSTOM','switching actions keeps the editor text until confirmation');
  view.rule.value.action='REPLACE';assert.equal(view.error.value,'EMPTY');view.apply();assert.equal(emitted.length,0);
  view.rule.value.action='BLOCK';view.apply();assert.equal(emitted.length,2);assert.equal(emitted[0][0],'apply');assert.equal(emitted[0][1].replacement.mode,'HASH');assert.deepEqual(emitted[1],['update:open',false]);
  emitted.length=0;view.rule.value.replacement={mode:'CUSTOM',text:'retained-custom-marker'};view.apply();
  assert.equal(emitted[0][1].replacement.mode,'CUSTOM');assert.equal(emitted[0][1].replacement.text,'retained-custom-marker','switching to block must preserve valid existing replacement settings');
});

test("home frame renders today and lifetime independently, hides verification data and keeps local retries scoped", async () => {
  const reads = { overview: [], today: [], lifetime: [] };
  let generation = 1, scope, verification;
  const pending = kind => signal => new Promise((resolve, reject) => reads[kind].push({ signal, resolve, reject }));
  const { view, template } = await setup("pages/account-home/SelfHomePage.vue", {
    "./homePresentation": homePresentation,
    "@/utils/exactAmounts": amounts,
    "@/services/selfHome": { getSelfOverview: pending("overview"), getSelfToday: pending("today"), getSelfLifetime: pending("lifetime") },
    "@/services/accountScope": { currentAccountGeneration: () => generation, accountVerificationState: () => ({ pending: false, failed: false }), onAccountScopeChange: callback => { scope = callback; return () => {}; }, onAccountVerificationChange: callback => { verification = callback; return () => {}; } },
  }, { visibilityState: "visible" });
  assert.equal(view.lifetimeRows.value.length, 6);
  assert.doesNotMatch(template.content, /ECharts|data-self-trend|data-self-change|data-self-daily-metric|visible_provider_count/);
  assert.match(template.content, /order-2[^\"]*lg:order-3[^\"]*" data-self-today/);
  assert.match(template.content, /order-3[^\"]*lg:order-2" data-self-bases/);
  view.controller.resume();
  assert.equal(reads.overview.length, 1); assert.equal(reads.today.length, 1); assert.equal(reads.lifetime.length, 0);
  reads.overview[0].resolve({ balance_picos: "1000000000000", currency: "USD", credit_plan: { enabled: false } }); await settled();
  assert.equal(view.overview.value.balance_picos, "1000000000000"); assert.equal(view.planText.value, "selfHome.plan.none");
  assert.equal(reads.lifetime.length, 1);
  const tokens = { known_sum: "3", known_samples: "1", unknown_samples: "0", partial_samples: "0" };
  const wallet = { currency: "USD", complete_debit_picos: "0", known_debit_picos: "0", state: "KNOWN" };
  reads.today[0].resolve({ summary: { request_count: "2", success_count: "1", total_tokens: tokens, wallet }, input_tokens: tokens, output_tokens: tokens, query_complete: true }); await settled();
  assert.equal(view.todayTokens.value.value, "3", "whole-request total is not input plus output"); assert.equal(view.successRate.value, "50.00%");
  reads.lifetime[0].reject({ code: 1427 }); await settled();
  assert.equal(view.state.value.lifetime.status, "failure"); assert.ok(view.today.value); assert.ok(view.overview.value);
  view.controller.retry("lifetime");
  assert.equal(reads.overview.length, 1); assert.equal(reads.today.length, 1);
  reads.lifetime[1].resolve({ request_count: "2", total_tokens: tokens, input_tokens: tokens, output_tokens: tokens, wallet, cache_ratio: { read_tokens: "0", total_input_tokens: "3", valid_samples: "1" }, query_complete: true }); await settled();
  assert.equal(view.lifetimeRows.value.length, 6);
  assert.equal(view.lifetimeRows.value.find(row => row.key === "cacheRatio").text, "0.0%");
  verification({ pending: true, failed: false });
  assert.equal(view.overview.value, null); assert.equal(view.today.value, null); assert.equal(view.lifetime.value, null);
  verification({ pending: false, failed: true }); assert.equal(view.overview.value, null);
  verification({ pending: false, failed: false }); await settled();
  assert.equal(view.overview.value.balance_picos, "1000000000000"); assert.equal(reads.today.length, 1); assert.equal(reads.lifetime.length, 2);
  view.baseKind.value = "gemini"; generation++; scope();
  assert.equal(view.overview.value, null); assert.equal(view.today.value, null); assert.equal(view.lifetime.value, null); assert.equal(view.baseKind.value, "aggregate");
});


function homeBlocksHarness() {
  let generation = 1, blocked = false, inFlight = 0, maximum = 0;
  const calls = [], measurements = [];
  const reader = kind => (signal, parent) => {
    let resolve, reject; inFlight++; maximum = Math.max(maximum, inFlight);
    const promise = new Promise((yes, no) => { resolve = yes; reject = no; });
    calls.push({ kind, signal, parent, resolve, reject });
    return promise.finally(() => { inFlight--; });
  };
  const controller = createSelfHomeState({ overview: reader("overview"), today: reader("today"), lifetime: reader("lifetime"),
    generation: () => generation, blocked: () => blocked,
    beginMeasurement: () => { const events = []; measurements.push(events); return { parent_id: "home-round", ready: () => events.push("ready"), finish: value => events.push(value) }; },
  });
  return { controller, calls, reader, measurements, maximum: () => maximum, of: kind => calls.filter(call => call.kind === kind), generation: () => ++generation, block: value => { blocked = value; } };
}

test("home blocks start account and today, then lifetime; failures and local retries remain independent", async () => {
  const h = homeBlocksHarness(); h.controller.resume();
  assert.deepEqual(h.calls.map(call => call.kind), ["overview", "today"]);
  h.of("overview")[0].reject({ code: 1427 }); await settled();
  assert.deepEqual(h.calls.map(call => call.kind), ["overview", "today", "lifetime"]);
  h.of("today")[0].resolve({ id: "today" }); await settled();
  assert.equal(h.controller.state.today.data.id, "today"); assert.deepEqual(h.measurements[0], []);
  h.of("lifetime")[0].reject({ code: 1426 }); await settled();
  assert.deepEqual(h.measurements[0], ["ready", "FAILURE"]);
  h.controller.resume(); assert.equal(h.calls.length, 3, "terminal failures do not retry on focus");
  h.controller.retry("overview"); h.of("overview")[1].resolve({ id: "account" }); await settled();
  assert.equal(h.of("today").length, 1); assert.equal(h.of("lifetime").length, 1);
  h.controller.retry("lifetime"); h.of("lifetime")[1].resolve({ id: "all time" }); await settled();
  assert.equal(h.controller.state.overview.data.id, "account"); assert.equal(h.controller.state.today.data.id, "today");
  assert.equal(h.measurements.length, 1); assert.ok(h.calls.every(call => call.parent === "home-round")); assert.equal(h.maximum(), 2);
});

test("home resumes interrupted initial blocks with the same parent, fences old generation and resets ownership", async () => {
  const h = homeBlocksHarness(); h.controller.resume();
  h.of("overview")[0].resolve({ id: "keep account" }); await settled();
  h.block(true); h.controller.pause(); h.controller.resume();
  assert.equal(h.of("today")[0].signal.aborted, true); assert.equal(h.of("lifetime")[0].signal.aborted, true);
  h.block(false); h.controller.resume();
  assert.equal(h.calls.length, 3, "unsettled aborted transports hold their slots");
  h.of("today")[0].resolve({ id: "late" }); h.of("lifetime")[0].resolve({ id: "late" }); await settled();
  assert.equal(h.of("overview").length, 1); assert.equal(h.of("today").length, 2); assert.equal(h.of("lifetime").length, 2);
  assert.equal(h.controller.state.today.data, null);
  h.of("today")[1].resolve({ id: "resumed today" }); h.of("lifetime")[1].resolve({ id: "resumed lifetime" }); await settled();
  assert.equal(h.controller.state.overview.data.id, "keep account"); assert.equal(h.controller.state.today.data.id, "resumed today");
  assert.deepEqual(h.measurements, [["CANCELLED"]]); assert.equal(h.maximum(), 2);
  h.generation(); h.controller.clear();
  for (const block of Object.values(h.controller.state)) assert.equal(block.data, null);
  h.controller.resume(); h.generation();
  h.of("overview").at(-1).resolve({ id: "wrong user" }); h.of("today").at(-1).resolve({ id: "wrong user" }); await settled();
  assert.equal(h.controller.state.overview.data, null); assert.equal(h.controller.state.today.data, null);
  h.controller.clear(); h.of("lifetime").at(-1).resolve({}); await settled();
});

test("page queue holds aborted slots until transports settle and never starts a cancelled queued read", async () => {
  const queue = personalRead.createPersonalReadQueue(), reads = [], controllers = Array.from({ length: 4 }, () => new AbortController());
  const results = controllers.map((controller, id) => queue.run(signal => new Promise(resolve => reads.push({ id, signal, resolve })), controller.signal).catch(error => error.name));
  assert.deepEqual(reads.map(read => read.id), [0, 1]);
  controllers[0].abort(); controllers[2].abort(); await settled();
  assert.deepEqual(reads.map(read => read.id), [0, 1]);
  reads[0].resolve("ignored"); await settled(); assert.deepEqual(reads.map(read => read.id), [0, 1, 3]);
  reads[1].resolve("second"); reads[2].resolve("fourth");
  assert.deepEqual(await Promise.all(results), ["AbortError", "second", "AbortError", "fourth"]);
});

test("real balance dialog search, pages and retry use home slots and cancellation on close hides late data", async () => {
  const h = homeBlocksHarness(); h.controller.resume();
  const props = { open: true, currency: "USD", readQueue: h.controller.queue, parent: h.controller.parent() };
  let scope, verify;
  const { view } = await setup("pages/account-home/SelfBalanceChanges.vue", {
    "@/pages/account-credit/creditState": creditState,
    "@/utils/exactAmounts": amounts,
    "@/services/selfCredit": { getSelfCreditChanges: (cursor, signal, parent) => h.reader(`changes:${cursor ?? "first"}`)(signal, parent) },
    "@/services/accountScope": { currentAccountGeneration: () => 1, accountVerificationState: () => ({ pending: false, failed: false }), onAccountScopeChange: callback => { scope = callback; return () => {}; }, onAccountVerificationChange: callback => { verify = callback; return () => {}; } },
  }, { visibilityState: "visible" }, props);
  const opening = view.controller.refresh(); assert.equal(h.calls.length, 2);
  h.of("overview")[0].resolve({}); await settled(); assert.equal(h.of("lifetime").length, 1);
  h.of("today")[0].resolve({}); await settled(); assert.equal(h.of("changes:first").length, 1);
  assert.equal(h.of("changes:first")[0].parent, "home-round");
  h.of("changes:first")[0].resolve({ items: [{ id: "one" }], as_of_ms: 10, next_cursor: "second" }); await opening;
  const page = view.controller.page(2);
  h.of("changes:second")[0].reject({ code: 1427 }); await page;
  assert.equal(view.state.value.ledgerFailed, true);
  const retry = view.controller.retryPage();
  h.of("changes:second")[1].resolve({ items: [{ id: "two" }], as_of_ms: 10, next_cursor: null }); await retry;
  assert.equal(view.state.value.page, 2); assert.equal(h.maximum(), 2);
  const restart = view.controller.page(1); const cancelled = h.of("changes:first").at(-1);
  view.close(); assert.equal(cancelled.signal.aborted, true);
  cancelled.resolve({ items: [{ id: "private late" }], as_of_ms: 20, next_cursor: null }); await restart;
  assert.equal(view.state.value.ledger, null);
  scope(); verify({ pending: true, failed: false }); assert.equal(view.state.value.ledger, null);
  h.of("lifetime")[0].resolve({}); await settled();
});


async function datePickerHarness(resolved) {
  let generation = 1, scope;
  const reads = [], listeners = new Map();
  const props = vue.reactive({ time: { kind: "PRESET", preset: "LAST_SEVEN_DAYS" }, resolved,
    resolveToday: signal => new Promise((resolve, reject) => reads.push({ signal, resolve, reject })),
  });
  const document = { visibilityState: "visible", addEventListener: (name, callback) => listeners.set(name, callback), removeEventListener: name => listeners.delete(name) };
  const component = await setup("pages/account-statistics/SelfStatisticsRangePicker.vue", {
    "./statisticsPresentation": selfStatisticsPresentation,
    "@/services/accountScope": { currentAccountGeneration: () => generation, onAccountScopeChange: callback => { scope = callback; return () => {}; } },
  }, document, props);
  component.mounted.forEach(callback => callback());
  return { ...component, props, reads, changeAccount() { generation++; scope(); }, hide() { document.visibilityState = "hidden"; listeners.get("visibilitychange")(); } };
}

test("personal date picker keeps drafts local, accepts 31 calendar dates and rejects invalid, future or longer ranges", async () => {
  const resolved = { as_of_ms: Date.parse("2026-10-30T16:30:00Z"), timezone: "Asia/Shanghai", current: { start_ms: Date.parse("2026-10-24T16:00:00Z"), end_ms: Date.parse("2026-10-30T16:30:00Z") } };
  const { view, emitted, template, props, reads } = await datePickerHarness(resolved);
  view.openCustom(); assert.equal(view.start.value, "2026-10-25"); assert.equal(view.end.value, "2026-10-31");
  assert.equal(view.valid.value, null, "dates cannot apply before the server boundary is read");
  reads[0].resolve(resolved); await settled();
  assert.equal(emitted.length, 0);
  for (const [start, end] of [["2026-10-01", "2026-11-01"], ["2026-10-03", "2026-10-02"], ["2026-02-29", "2026-03-01"]]) {
    view.start.value = start; view.end.value = end; view.apply(); assert.equal(emitted.length, 0); assert.equal(view.attempted.value, true);
  }
  view.start.value = "2026-10-01"; view.end.value = "2026-10-31"; view.apply();
  assert.deepEqual(JSON.parse(JSON.stringify(emitted)), [["apply", { kind: "CUSTOM", start_date: "2026-10-01", end_date: "2026-10-31" }]]);
  assert.equal(view.open.value, false);
  props.time = { kind: "CUSTOM", start_date: "2026-10-01", end_date: "2026-10-31" };
  assert.equal(view.selectionLabel.value, "2026-10-01 – 2026-10-31");
  assert.doesNotMatch(template.content, /type="time"|datetime-local|statisticsQueryState/);
  assert.match(template.content, /max-value="date\(serverToday\)"/);
  view.chooseDate("start", undefined);
});

test("custom dates opened after server midnight accept the new day despite the retained results cutoff", async () => {
  const old = { as_of_ms: Date.parse("2026-10-30T15:59:00Z"), timezone: "Asia/Shanghai", current: { start_ms: Date.parse("2026-10-29T16:00:00Z"), end_ms: Date.parse("2026-10-30T15:59:00Z") } };
  const fresh = { ...old, as_of_ms: Date.parse("2026-10-30T16:01:00Z") };
  const { view, emitted, reads, props } = await datePickerHarness(old);
  view.openCustom(); view.start.value = "2026-10-31"; view.end.value = "2026-10-31";
  view.apply(); assert.equal(emitted.length, 0, "an unresolved boundary cannot submit a draft");
  reads[0].resolve(fresh); await settled();
  assert.equal(view.serverToday.value, "2026-10-31", "use configured server timezone, even though its UTC date is still October 30");
  assert.equal(props.resolved.as_of_ms, old.as_of_ms, "opening a draft does not replace the result anchor");
  view.end.value = "2026-11-01"; view.apply(); assert.equal(emitted.length, 0, "tomorrow remains invalid");
  view.end.value = "2026-10-31"; view.apply();
  assert.deepEqual(JSON.parse(JSON.stringify(emitted)), [["apply", { kind: "CUSTOM", start_date: "2026-10-31", end_date: "2026-10-31" }]]);
});

test("calendar boundary failures retry locally and closed, hidden or changed-account dialogs discard late reads", async () => {
  const resolved = { as_of_ms: Date.parse("2026-10-31T12:00:00Z"), timezone: "UTC", current: { start_ms: Date.parse("2026-10-31T00:00:00Z"), end_ms: Date.parse("2026-10-31T12:00:00Z") } };
  const h = await datePickerHarness(resolved), { view, reads } = h;
  view.openCustom(); reads[0].reject({ code: 1427 }); await settled();
  assert.equal(view.clockState.value.reason, "TIMEOUT"); view.apply(); assert.equal(h.emitted.length, 0);
  const retry = view.readToday(); reads[1].resolve(resolved); await retry;
  assert.equal(view.clockState.value.status, "success");
  view.close(); view.openCustom(); const old = reads[2];
  view.close(); assert.equal(old.signal.aborted, true);
  view.openCustom(); old.resolve({ ...resolved, as_of_ms: Date.parse("2026-11-03T12:00:00Z") }); await settled();
  assert.equal(view.serverToday.value, "", "an earlier opening cannot publish a late date boundary");
  reads[3].resolve(resolved); await settled(); assert.equal(view.serverToday.value, "2026-10-31");
  view.close(); view.openCustom(); h.hide();
  assert.equal(view.open.value, false); assert.equal(reads[4].signal.aborted, true);
  reads[4].resolve(resolved); await settled(); assert.equal(view.clockState.value.data, null);
  view.openCustom(); h.changeAccount(); assert.equal(view.open.value, false); assert.equal(reads[5].signal.aborted, true);
  reads[5].resolve(resolved); await settled(); assert.equal(view.clockState.value.data, null);
  h.unmounted.forEach(callback => callback());
});

test("analysis view publishes all three trends before comparison without extra reads, and hides verification data", async () => {
  const calls = [], writes = []; let component, verify, previousResolve, modelsResolve;
  const route = { query: {} };
  const navigate = (value, mode) => { route.query = value.query; writes.push({ ...value, mode }); queueMicrotask(() => { for (const watcher of component.watchers) watcher.callback(route.query); }); };
  const qty = (known_sum, known_samples = "1", unknown_samples = "0") => ({ known_sum, known_samples, unknown_samples });
  const wallet = { currency: "CNY", known_debit_picos: "1", complete_debit_picos: "1", state: "KNOWN", known_requests: "4", unknown_requests: "0", partial_requests: "0" };
  const summary = { request_count: "4", success_count: "2", total_tokens: { ...qty("9007199254741001"), partial_samples: "0" }, wallet };
  const modelPage = name => ({ query_complete: true, models: { items: [{ kind: "PHYSICAL", id: "4", name, requests: { total: "4", success: "2", error: "1", cancelled: "1" }, total_tokens: summary.total_tokens, wallet }], total: 1, limit: 50, offset: 0 } });
  const rate = { valid_samples: "1", missing_samples: "0", not_applicable_samples: "0", tokens_per_second: { numerator: "1", denominator: "1000" } };
  const current = vue.reactive({ query_complete: true, summary, timezone: "UTC", as_of_ms: 10000, granularity: "MINUTE", requests: { total: "4", success: "2", error: "1", cancelled: "1" }, tokens: { input: qty("9007199254740993"), output: qty("7"), uncached_input: qty("2"), cache_read_input: qty("0"), cache_write_input: qty("0", "0"), cache_ratio: { read_tokens: "0", total_input_tokens: "10", valid_samples: "1" } }, performance: { average_ttft_ms: { numerator: "1", denominator: "2" }, average_duration_ms: { numerator: "1999", denominator: "2" }, ttft_samples: "1", duration_samples: "2", generation_output_rate: rate, end_to_end_output_rate: rate }, trend: [] });
  current.trend.push({ start_ms: 1000, end_ms: 10000, utc_offset_seconds: 0, partial_start: true, partial_end: true, requests: current.requests, input_tokens: current.tokens.input, output_tokens: current.tokens.output, wallet });
  const dependencies = {
    "vue-router": { useRoute: () => route, useRouter: () => ({ push: value => navigate(value, "push"), replace: value => navigate(value, "replace") }) },
    "./statisticsState": selfStatistics, "./statisticsPresentation": selfStatisticsPresentation, "@/pages/account-record/recordState": recordState, "@/utils/exactAmounts": amounts,
    "@/services/accountScope": { currentAccountGeneration: () => 1, accountVerificationState: () => ({ pending: false, failed: false }), onAccountScopeChange: () => () => {}, onAccountVerificationChange: callback => { verify = callback; return () => {}; } },
    "@/services/selfStatistics": {
      async resolveSelfStatistics(time) { calls.push("resolve"); return { time, timezone: "UTC", as_of_ms: 10000, current: { start_ms: 0, end_ms: 10000 }, previous: { start_ms: 0, end_ms: 1000 }, adjustments: {} }; },
      async getSelfCurrent() { calls.push("current"); return current; },
      getSelfPrevious() { calls.push("previous"); return new Promise(resolve => { previousResolve = resolve; }); },
      async getSelfModelsStatistics() { calls.push("models"); return calls.filter(call => call === "models").length === 1 ? modelPage("initial model") : new Promise(resolve => { modelsResolve = resolve; }); },
    },
  };
  component = await setup("pages/account-statistics/SelfStatisticsPage.vue", dependencies, { visibilityState: "visible" });
  const { view, template } = component;
  view.controller.restoreUrl({}, true); await settled();
  assert.deepEqual(calls, ["resolve", "current", "models", "previous"]);
  assert.equal(view.summary.value.length, 4); assert.equal(view.summary.value[1].token.value, "9007199254741001"); assert.equal(view.summary.value[3].value, "50.00%");
  assert.equal(view.changes.value, null); assert.equal(view.tokenRows.value.length, 5); assert.equal(view.tokenRows.value.find(row => row.key === "cache_write_input").value, "0", "absent cache writes display zero");
  current.tokens.cache_write_input.unknown_samples = "1"; assert.equal(view.tokenRows.value.find(row => row.key === "cache_write_input").value, null, "explicitly unknown cache-write samples remain distinct"); current.tokens.cache_write_input.unknown_samples = "0"; assert.equal(view.cacheRatio.value, "0.0%");
  assert.equal(view.performanceRows.value.length, 4); assert.equal(view.performanceRows.value[0].text, "0.001 s"); assert.equal(view.performanceRows.value[1].text, "1 s"); assert.equal(view.performanceRows.value[2].text, "<0.01 tok/s");
  assert.deepEqual(Array.from(view.charts.value, chart => chart.kind), ["REQUESTS", "TOKENS", "WALLET"]);
  assert.deepEqual(Array.from(view.charts.value, chart => chart.option.series.length), [4, 2, 1]);
  assert.ok(view.charts.value.every(chart => chart.option.series.every(series => series.showSymbol === true)), "a single time bucket remains visible");
  assert.equal(new Set(view.charts.value[0].option.series.map(series => series.lineStyle.color)).size, 4, "request metrics use four distinct line colors");
  assert.equal(new Set(view.charts.value[1].option.series.map(series => series.lineStyle.color)).size, 2, "input and output use distinct line colors");
  assert.ok(view.charts.value.every(chart => chart.option.series.every(series => series.lineStyle.type === "solid" && series.itemStyle.color === series.lineStyle.color)));
  const moneyTick = view.charts.value[2].option.yAxis.axisLabel.formatter;
  assert.equal(moneyTick(0.000000000001), "0.000000000001"); assert.notEqual(moneyTick(0.00001), moneyTick(0.00002));
  const tooltip = view.charts.value[1].option.tooltip.formatter([{ dataIndex: 0 }]); assert.equal(tooltip.split("9,007,199,254,740,993").length, 2); assert.ok(tooltip.includes("1970-01-01 00:00:01")); assert.ok(!tooltip.includes("UTC+00:00"));
  assert.ok(tooltip.includes(`data-self-trend-color="${view.charts.value[1].option.series[0].lineStyle.color}"`));
  current.granularity = "DAY";
  const dailyTooltip = view.charts.value[0].option.tooltip.formatter([{ dataIndex: 0 }]);
  assert.match(dailyTooltip, /data-self-trend-time[^>]*>1970-01-01<\/div>/); assert.ok(!dailyTooltip.includes("00:00:01"));
  current.granularity = "HOUR";
  current.trend.push({ ...current.trend[0], start_ms: 2000, utc_offset_seconds: 3600 });
  assert.ok(view.charts.value[0].option.tooltip.formatter([{ dataIndex: 1 }]).includes("UTC+01:00"), "DST offset remains available when the range crosses offsets");
  assert.ok(view.charts.value.every(chart => chart.option.series.every(series => series.showSymbol === false)), "multiple buckets render clean lines without persistent dots");
  current.trend[1].input_tokens = qty("0", "0", "1");
  current.trend[1].wallet = { ...wallet, state: "UNKNOWN", known_debit_picos: "0", complete_debit_picos: null, known_requests: "0", unknown_requests: "4" };
  assert.deepEqual(Array.from(view.charts.value[1].option.series[0].data), [Number("9007199254740993"), 0]);
  assert.equal(view.trendValue(current.trend[1], "INPUT_TOKENS"), "0"); assert.equal(view.trendValue(current.trend[1], "WALLET"), "CNY 0");
  assert.ok(!view.charts.value[1].option.tooltip.formatter([{ dataIndex: 1 }]).includes("selfStatistics.unknown"), "tooltip agrees with zero-filled geometry");
  current.trend.pop(); current.granularity = "MINUTE";
  assert.ok(view.charts.value[2].option.tooltip.formatter([{ dataIndex: 0 }]).includes("CNY 0.000000000001"));
  assert.deepEqual(calls, ["resolve", "current", "models", "previous"]);
  previousResolve({ summary: { ...summary, request_count: "2", success_count: "1" }, query_complete: true }); await settled();
  assert.equal(view.changes.value.requests, "+100%"); assert.equal(view.changes.value.success, "+0%");
  verify({ pending: true, failed: false }); assert.equal(view.data.value, null); assert.equal(view.resolved.value, null); assert.equal(view.previous.value, null);
  verify({ pending: false, failed: false }); await settled(); assert.equal(view.data.value, current); assert.equal(calls.length, 4);
  assert.ok(writes.every(write => !Object.hasOwn(write.query, "chart"))); assert.doesNotMatch(template.content, /<Collapsible|<RouterLink|zeroFilledSeries|data-self-chart-metric/);
  assert.match(template.content, /v-for="trend in charts"/);
  assert.equal((template.content.match(/<ECharts /g) ?? []).length, 1);
  const props = vue.shallowReactive({ block: view.state.value.models, grouping: "PHYSICAL", order: "REQUESTS", page: 1 });
  const child = await setup("pages/account-statistics/SelfStatisticsModels.vue", { "@/utils/exactAmounts": amounts }, {}, props);
  const stop = vue.watchEffect(() => { props.block = view.state.value.models; });
  try {
    assert.equal(child.view.rows.value[0].name, "initial model");
    view.controller.table("PHYSICAL", "TOTAL_TOKENS", 1); await settled();
    assert.equal(props.block.status, "loading"); assert.equal(child.view.rows.value.length, 0);
    modelsResolve(modelPage("sorted model")); await settled();
    assert.equal(props.block.status, "success"); assert.equal(child.view.rows.value[0].name, "sorted model");
    assert.equal(child.view.rows.value[0].amount, "0.000000000001");
    assert.equal(calls.filter(call => call === "current").length, 1);
  } finally { stop(); }
});

test("model details keep seven columns, exact row picos and optional large-token detail", async () => {
  const row = { kind: "PHYSICAL", id: "4", name: "frozen provider / frozen model", requests: { total: "1", success: "0", error: "0", cancelled: "1" }, total_tokens: { known_sum: "9007199254740993", known_samples: "1", unknown_samples: "0", partial_samples: "1" }, wallet: { currency: "CNY", known_debit_picos: "1", complete_debit_picos: "1", state: "KNOWN" } };
  const { view, template } = await setup("pages/account-statistics/SelfStatisticsModels.vue", { "@/utils/exactAmounts": amounts }, {}, { block: { status: "success", data: { query_complete: true, models: { items: [row], total: 1, limit: 50, offset: 0 } } }, grouping: "PHYSICAL", order: "REQUESTS", page: 1 });
  assert.equal(view.rows.value[0].amount, "0.000000000001"); assert.equal(view.rows.value[0].token.value, "9007199254740993"); assert.equal(view.rows.value[0].token.partial, true); assert.equal(view.currency.value, "CNY");
  assert.doesNotMatch(template.content, /requests\.failed|<RouterLink|@click=".*group/);
  assert.match(template.content, /\['total', 'success', 'error', 'cancelled'\]/);
});
