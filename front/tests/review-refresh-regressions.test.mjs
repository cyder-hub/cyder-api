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

test("personal statistics uses the complete record model directory with current-label precedence and fenced historical paging", async () => {
  const reads = [], usages = [];
  let generation = 1, pending;
  const { view, template } = await setup("pages/account-statistics/SelfStatisticsPage.vue", {
    "./statisticsState": selfStatistics,
    "./statisticsPresentation": selfStatisticsPresentation,
    "@/pages/account-record/recordState": recordState,
    "@/utils/exactAmounts": amounts,
    "@/services/selfErrors": { selfQueryReason: () => "UNAVAILABLE" },
    "@/services/accountScope": { currentAccountGeneration: () => generation, accountVerificationState: () => ({ pending: false, failed: false }), onAccountScopeChange: () => () => {}, onAccountVerificationChange: () => () => {} },
    "@/services/selfStatistics": { async getSelfUsageStatistics(input) { usages.push(input); return null; } },
    "@/services/selfRecords": { listSelfRecordOptions(search, offset, signal) { reads.push({ search, offset, signal }); return new Promise(resolve => { pending = resolve; }); } },
  }, { visibilityState: "visible" });
  const first = view.loadModels();
  pending({ current_items: [{ kind: "PHYSICAL", id: "9007199254740993", name: "Unused current", provider_id: "1", provider_name: "Provider" }], items: [{ kind: "PHYSICAL", id: "9007199254740993", name: "Old current" }, { kind: "LOGICAL", id: "2", name: "Old logical" }], total: 3 }); await first;
  assert.equal(view.modelOptions.value.length, 2);
  assert.equal(view.modelOptions.value[0].name, "Unused current");
  assert.deepEqual(reads.map(({search, offset}) => ({search, offset})), [{search:"",offset:0}]);
  view.chooseModel(view.modelOptions.value[0]); await settled();
  assert.equal(usages.at(-1).filters.model.id, "9007199254740993");
  assert.equal(view.modelLabel.value, "Provider / Unused current");
  const next = view.loadModels(false); assert.equal(reads.at(-1).offset, 2);
  view.clearScope(); assert.equal(reads.at(-1).signal.aborted, true);
  pending({ current_items: [], items: [{kind:"LOGICAL",id:"3",name:"Old account"}], total:3 }); await next;
  assert.equal(view.modelOptions.value.length, 0);
  const oldGeneration = view.loadModels(); generation++;
  pending({ current_items: [{kind:"LOGICAL",id:"4",name:"Stale"}], items:[], total:0 }); await oldGeneration;
  assert.equal(view.modelOptions.value.length, 0);
  const filters = template.content.slice(template.content.indexOf('data-self-statistics-filters'), template.content.indexOf('<SelfErrorNotice v-if="state.failed"'));
  assert.doesNotMatch(filters, /data-self-statistics-grouping|selfStatistics\.modelType/);
  assert.match(filters, /RECORD_OPERATIONS/);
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

test("home renders its frame immediately and fills account and usage independently with scoped retries", async () => {
  const overviewReads = [], usageReads = [];
  let generation = 1, scope;
  const pending = list => signal => new Promise((resolve, reject) => list.push({ signal, resolve, reject }));
  const { view, template } = await setup("pages/account-home/SelfHomePage.vue", {
    "./homePresentation": homePresentation,
    "@/utils/exactAmounts": amounts,
    "@/services/selfErrors": { selfQueryReason: () => "UNAVAILABLE" },
    "@/services/selfHome": { getSelfOverview: pending(overviewReads), getSelfHomeStatistics: pending(usageReads) },
    "@/services/accountScope": { currentAccountGeneration: () => generation, accountVerificationState: () => ({ pending: false }), onAccountScopeChange: callback => { scope = callback; return () => {}; }, onAccountVerificationChange: () => () => {} },
  }, { visibilityState: "visible" });
  assert.equal(view.usageRows.value.length, 4);
  assert.equal(view.dailyMetrics.value.length, 6);
  assert.doesNotMatch(template.content, /v-if="overview" class="grid|<section v-if="statistics"/);
  const first = view.initialRead();
  overviewReads[0].resolve({ balance_picos: "1000000000000", currency: "USD", credit_plan: {enabled:false} }); await settled();
  assert.equal(view.overviewLoading.value, false);
  assert.equal(view.overview.value.balance_picos, "1000000000000");
  assert.equal(view.statisticsLoading.value, true);
  assert.equal(view.statistics.value, null);
  assert.equal(view.planText.value, "selfHome.plan.none");
  usageReads[0].reject(new Error("usage timeout")); await first;
  assert.equal(view.statisticsFailed.value, true); assert.equal(view.overviewFailed.value, false);
  const retry = view.loadStatistics();
  assert.equal(overviewReads.length, 1, "retrying usage cannot delay or reload account information");
  usageReads[1].resolve({ id:"usage" }); await retry;
  assert.equal(view.statisticsFailed.value, false);
  assert.equal(view.statistics.value.id, "usage");
  view.resumeIncomplete(); await settled();
  assert.equal(overviewReads.length, 1, "completed account information is not refreshed on focus");
  assert.equal(usageReads.length, 2, "completed usage is not refreshed on focus");
  view.statistics.value = null;
  const interrupted = view.loadStatistics(); view.pause();
  usageReads.at(-1).resolve({id:"cancelled"}); await interrupted;
  view.resumeIncomplete();
  assert.equal(overviewReads.length, 1, "resuming an interrupted usage read keeps account information");
  usageReads.at(-1).resolve({id:"resumed"}); await settled();
  assert.equal(view.statistics.value.id, "resumed");
  const old = view.load(); generation++; scope();
  assert.equal(overviewReads.at(-1).signal.aborted, true); assert.equal(usageReads.at(-1).signal.aborted, true);
  overviewReads.at(-1).resolve({balance_picos:"999"}); usageReads.at(-1).resolve({id:"old account"}); await old;
  assert.equal(view.overview.value, null); assert.equal(view.statistics.value, null);
});
