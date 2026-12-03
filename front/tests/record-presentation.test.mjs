import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { createContext, runInContext } from "node:vm";
import { parse, compileScript } from "@vue/compiler-sfc";
import ts from "typescript";
import * as vue from "vue";
import { renderToString } from "vue/server-renderer";
import { createPinia, setActivePinia } from "pinia";
import { useRecordList } from "../src/pages/record/composables/useRecordList.ts";
import * as usage from "../src/pages/record/composables/recordUsageCost.ts";
import * as selfBilling from "../src/pages/account-record/billingPresentation.ts";
import * as recordFormat from "../src/pages/record/composables/recordFormat.ts";
import * as money from "../src/pages/record/composables/costPresentation.ts";
import * as listPresentation from "../src/pages/record/composables/recordListPresentation.ts";
import * as exactAmounts from "../src/utils/exactAmounts.ts";
import * as recordQuery from "../src/pages/record/composables/useRecordQuery.ts";
import { recordTimeBounds } from "../src/pages/account-record/recordState.ts";
import { calculateRecordTokensPerSecond as speed, calculateRecordCacheRate as cache, buildRecordTimingMetrics as timing, buildRecordUsageMetrics } from "../src/pages/record/composables/recordListPresentation.ts";
import { DEFAULT_RECORD_FILTERS, RECORD_ADVANCED_FILTER_KEYS, buildRecordListParams, parseRecordRouteState, mergeRecordFiltersIntoQuery } from "../src/pages/record/composables/useRecordQuery.ts";
const read = path => readFile(new URL(`../${path}`, import.meta.url), "utf8");
const base = { primary_output_tokens: "25", upstream_request_sent_after_ms: 100, first_token_after_ms: 200, total_duration_ms: 1200, actual_response_mode: "STREAMING" };
async function component(path, modules, inlineTemplate = false) {
  const parsed = parse(await read(`src/${path}`), { filename: path });
  assert.deepEqual(parsed.errors, []);
  const source = compileScript(parsed.descriptor, { id: "record-presentation", inlineTemplate }).content;
  const code = ts.transpileModule(source, { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } }).outputText;
  const exports = {};
  runInContext(code, createContext({ exports, require: name => modules[name] ?? {} }));
  return exports.default;
}
const i18n = { t: key => key, locale: vue.ref("en"), te: () => true };

test("management request overview displays the saved consumer pair only for consumer-owned requests", async () => {
  const stub = { render: () => null };
  const overview = await component("pages/record/components/RecordOverviewPanel.vue", {
    vue, "vue-i18n": { useI18n: () => i18n },
    "@/components/ui/badge": { Badge: stub },
    "@/components/ui/button": { Button: stub },
    "lucide-vue-next": { ArrowRight: stub },
    "./RecordUsageCostPanel.vue": { __esModule: true, default: stub },
    "../composables/recordFormat": recordFormat,
    "../composables/recordListPresentation": listPresentation,
  }, true);
  const saved = {
    status: "SUCCESS", operation: "CHAT_COMPLETIONS", detail: { terminal_stage: "DOWNSTREAM_DELIVERY" },
    received_at: 1796219027509, total_duration_ms: 1200, totals: { usage: { status: null } },
    user_name: "Saved consumer", api_key_id: "50", api_key_credential_id: "52",
    api_key_name: "Old diagnostic Key", api_key_mask: "saved-mask",
  };
  const render = record => renderToString(vue.createSSRApp(overview, { loading: false, error: null, record }));

  const standard = await render({ ...saved, request_source: "STANDARD", diagnostic_actor: null });
  assert.match(standard, /recordPage\.table\.user/);
  assert.match(standard, /data-record-key-name>Old diagnostic Key/);
  assert.match(standard, /data-record-key-mask>saved-mask/);

  const historical = await render({ ...saved, request_source: "ADMIN_DIAGNOSTIC",
    diagnostic_actor: { user_id: "7", name: saved.user_name } });
  assert.match(historical, /recordPage\.table\.recordedConsumer/);
  assert.match(historical, />Saved consumer<\/dd>/);
  assert.match(historical, /data-record-key-name>Old diagnostic Key/);
  assert.match(historical, /data-record-key-mask>saved-mask/);
  assert.doesNotMatch(historical, /recordPage\.table\.diagnosticActor/);

  const current = await render({ ...saved, request_source: "ADMIN_DIAGNOSTIC",
    user_name: "Verified manager", diagnostic_actor: { user_id: "8", name: "Verified manager" },
    api_key_id: null, api_key_credential_id: null, api_key_name: null, api_key_mask: null });
  assert.match(current, /recordPage\.table\.diagnosticActor/);
  assert.match(current, />Verified manager<\/dd>/);
  assert.doesNotMatch(current, /data-record-key-|recordPage\.table\.recordedConsumer/);
});

test("compact management records preserve exact usage, optional TPS and original currency amounts", async () => {
  const module = await component("pages/record/components/RecordTable.vue", {
    vue, "vue-i18n": { useI18n: () => i18n },
    "../composables/recordFormat": recordFormat,
    "../composables/costPresentation": money,
    "../composables/recordListPresentation": listPresentation,
    "@/utils/exactAmounts": exactAmounts,
  });
  const props = vue.reactive({ moneyMetric: "VALUATION" });
  const view = module.setup(props, { expose() {}, emit() {} });
  const record = {
    ...base,
    totals: {
      usage: { known_input_tokens: "9223372036854775808", known_output_tokens: "0", known_input_images: "0", known_output_images: "2", known_token_lower_bound: null, known_cache_read_input_tokens: "0", primary_output_tokens: "25" },
      money: { pricing: [
        { currency: "CNY", amount_picos: "123456789", usd_amount_picos: "17000000" },
        { currency: "USD", amount_picos: "1000000000000", usd_amount_picos: "1000000000000" },
      ], cost: [], wallet: [] },
      pricing_status: "PARTIAL", cost_status: "NOT_BILLABLE", wallet_settlement_status: "NOT_REQUIRED",
    },
  };
  assert.deepEqual(Array.from(view.usageItems(record), ({ key, value }) => ({ key, value })), [
    { key: "inputTokens", value: "9,223,372,036,854,775,808" },
    { key: "outputTokens", value: "0" },
    { key: "outputImages", value: "2" },
    { key: "cacheRate", value: "0.0%" },
  ]);
  record.totals.usage.known_output_images = "0";
  assert.equal(view.usageItems(record).some(item => item.key === "inputImages" || item.key === "outputImages"), false);
  assert.equal(view.usageItems(record).find(item => item.key === "outputTokens").value, "0");
  record.totals.usage.known_input_images = "1";
  assert.equal(view.usageItems(record).find(item => item.key === "inputImages").value, "1");
  assert.equal(view.timingSummary(record), "1.2 s | 24 tok/s");
  record.totals.usage.primary_output_tokens = null;
  assert.equal(view.timingSummary(record), "1.2 s");
  record.totals.usage.primary_output_tokens = "25";
  record.first_token_after_ms = null;
  assert.equal(view.timingSummary(record), "1.2 s | ≈22.73 tok/s");
  assert.deepEqual(Array.from(view.costAmounts(record)), ["CNY 0.000123456789", "USD 1"]);
  props.moneyMetric = "COST";
  assert.deepEqual(Array.from(view.costAmounts(record)), []);
  record.totals.money.cost = [{ currency: "USD", amount_picos: "0", usd_amount_picos: "0" }];
  assert.deepEqual(Array.from(view.costAmounts(record)), ["USD 0"]);
});

test("advanced record filter count follows the compact visible filter set", () => {
  for (const key of ["api_key_id", "money_metric", "request_transform_status", "response_transform_status", "operation"]) assert.ok(RECORD_ADVANCED_FILTER_KEYS.includes(key), key);
  for (const key of ["provider_id", "model_id", "logical_model_id", "user_id", "status", "request_source", "received_at_from", "received_at_to"]) assert.equal(RECORD_ADVANCED_FILTER_KEYS.includes(key), false, key);
});

test("management calendar drafts reject partial times and reversed bounds before applying", async () => {
  const module = await component("pages/record/components/RecordFilters.vue", {
    vue, "vue-i18n": { useI18n: () => i18n },
    "../composables/useRecordQuery": recordQuery,
    "@/pages/account-record/recordState": { recordTimeBounds },
  });
  const filters = vue.reactive({ ...DEFAULT_RECORD_FILTERS });
  const view = module.setup({ filters, appliedFilters: filters }, { expose() {}, emit() {} });
  assert.equal(view.timeError.value, false);
  filters.received_at_from = String(new Date("2026-11-01T12:30:00").getTime());
  assert.equal(view.timeError.value, false);
  filters.received_at_to = "2026-11-01T12:29:59";
  assert.equal(view.timeError.value, true);
  filters.received_at_to = "2026-11-01T12:30:01";
  assert.equal(view.timeError.value, false);
  filters.received_at_to = "2026-11-01T12:3";
  assert.equal(view.timeError.value, true);
  filters.received_at_to = "";
  assert.equal(view.timeError.value, false);
});

test("TPS uses primary output and dispatch offset with generation and visibly approximate fallbacks", () => {
  assert.deepEqual(speed(base), { value: 24, approximate: false });
  for (const extra of [{ first_token_after_ms: null }, { primary_output_tokens: "1" }, { first_token_after_ms: 1200 }, { actual_response_mode: "NON_STREAMING", first_token_after_ms: null }]) {
    const input = { ...base, ...extra };
    assert.deepEqual(speed(input), { value: Number(input.primary_output_tokens) * 1000 / 1100, approximate: true });
    assert.equal(timing(input).find(item => item.unit === "tokensPerSecond").key, "approximateTps");
  }
  assert.deepEqual(speed({ ...base, status: "ERROR" }), speed(base));
  assert.deepEqual(speed({ ...base, status: "CANCELLED", tool_output_tokens: "9223372036854775807" }), speed(base));
  assert.equal(speed({ ...base, primary_output_tokens: "2", total_duration_ms: Number.MAX_SAFE_INTEGER - 1 }).value > 0, true);
  assert.equal(timing({ ...base, actual_response_mode: "NON_STREAMING", first_token_after_ms: null }).some(item => item.key === "ttft"), false);
});

test("TPS rejects absent, zero, conflicting or unformed observations instead of zero or infinity", () => {
  for (const extra of [{ primary_output_tokens: null }, { primary_output_tokens: "0" }, { primary_output_tokens: -1 }, { primary_output_tokens: Number.MAX_SAFE_INTEGER + 1 }, { upstream_request_sent_after_ms: null }, { upstream_request_sent_after_ms: 1200 }, { upstream_request_sent_after_ms: -1 }, { first_token_after_ms: 99 }, { first_token_after_ms: 1201 }, { actual_response_mode: "NOT_FORMED" }, { actual_response_mode: "NON_STREAMING", first_token_after_ms: 200 }]) assert.equal(speed({ ...base, ...extra }), null, JSON.stringify(extra));
});

test("paired cache facts preserve zero and incomplete totals without accepting conflicts", () => {
  assert.equal(cache("0", "100"), 0);
  assert.equal(cache("40", "100"), 0.4);
  assert.equal(cache("9223372036854775807", "9223372036854775807"), 1);
  for (const [c, i] of [[null, "100"], ["1", null], ["1", "0"], ["101", "100"], ["-1", "100"], [0.5, 100]]) assert.equal(cache(c, i), null);
  assert.deepEqual(buildRecordUsageMetrics({ known_input_tokens: "0", known_output_tokens: null, known_input_images: null, known_output_images: null, known_token_lower_bound: "0" }), [{ key: "inputTokens", value: "0" }]);
});

test("unknown money and Token query keys are ignored while current money and adjustment filters remain",()=>{
  const retired=["amount_min","amount_max","amount_picos_min","amount_picos_max","known_token_lower_bound_min","known_token_lower_bound_max"];
  const raw=Object.fromEntries(retired.map(key=>[key,"0"]));
  const parsed=parseRecordRouteState({...raw,money_metric:"WALLET_DEBIT",has_pricing_adjustment:"false"});
  assert.equal("retiredFilterKeys" in parsed,false);
  const params=buildRecordListParams(parsed.filters,"",20,4,123);
  for(const key of retired)assert.equal(key in params,false);
  assert.equal(params.money_metric,"WALLET_DEBIT");assert.equal(params.has_pricing_adjustment,false);assert.equal(params.page,4);assert.equal(params.snapshot_at,123);
  const reset=mergeRecordFiltersIntoQuery(raw,DEFAULT_RECORD_FILTERS);
  for(const key of retired)assert.equal(reset[key],raw[key]);
});

test("saved usage pagination bounds rendered rows and resets when the selected request changes", async () => {
  const props = vue.reactive({ owner: { usage: Array.from({ length: 121 }, (_, index) => ({ measure: "TOKEN", direction: "OUTPUT", quantity: String(index) })) }, requestCharge: null, currency: "USD", showPrices: true });
  const module = await component("pages/record/components/SavedUsageTable.vue", { vue, "vue-i18n": { useI18n: () => i18n }, "../composables/recordUsageCost": usage });
  const view = module.setup(props, { expose() {} });
  assert.equal(view.rows.value.length, 121); assert.equal(view.visibleRows.value.length, 50);
  view.page.value = 3; assert.equal(view.visibleRows.value.length, 21); assert.equal(view.visibleRows.value[0].quantity, "100");
  props.owner = { usage: [] }; await vue.nextTick(); assert.equal(view.page.value, 1); assert.equal(view.visibleRows.value.length, 0);
});

test("personal billing renders only safe owners with missing prices kept unavailable", async () => {
  const billing = vue.reactive({ usage: [], images: [], pricing: null, request_charge: null, tools: [] });
  const module = await component("pages/account-record/WalletPricingComponents.vue", { vue, "vue-i18n": { useI18n: () => i18n }, "./billingPresentation": selfBilling });
  const view = module.setup({ billing }, { expose() {} });
  assert.equal(view.owners.value.length, 1); assert.equal(view.owners.value[0].value.pricing, null);
  billing.tools = [{tool_ordinal:0,tool_kind:"IMAGE_MODEL",model_name:"image",usage:[],images:[],pricing:{wallet_amount_picos:"0",wallet_currency:"USD",wallet_settlement_status:"UNSETTLED"}}];
  assert.equal(view.owners.value.length, 2); assert.equal(view.owners.value[1].charge, null);
  const source = await read("src/pages/account-record/WalletPricingComponents.vue");
  assert.equal(view.unitPrice("2.00"), "2");
  assert.equal(view.unitPrice(null), "/");
  assert.doesNotMatch(source, /noSavedPrice|rateCard.perTokens/);
  assert.match(source, /hasPricingAdjustment\(owner.value.pricing\)/);
  assert.doesNotMatch(source, /cost_amount|cost_status|rate_card_version_id|billing_profile_version_id|fx_rate_fact_id|api\/admin|fetch\(/);
});

test("unknown record query keys preserve valid filters and match the same effective cache signature", () => {
  const query = { transform_outcome: "FAILED", transform_failure_origin_is_null: "true", transform_future: "X", upstream_protocol: "OPENAI", user_id: "9007199254740993", record_tab: "overview" };
  const parsed = parseRecordRouteState(query);
  assert.equal(parsed.filters.user_id,"9007199254740993");
  assert.deepEqual(parsed.filters,parseRecordRouteState({user_id:query.user_id}).filters);
  assert.equal(Object.keys(buildRecordListParams(parsed.filters)).some(key => key.startsWith("transform_")), false);
  const reset = mergeRecordFiltersIntoQuery(query, DEFAULT_RECORD_FILTERS);
  assert.deepEqual(parseRecordRouteState(reset).filters,DEFAULT_RECORD_FILTERS);
  assert.equal(reset.transform_future,"X");
  assert.equal(reset.record_tab, "overview");
  assert.equal(reset.user_id, undefined);
});

test("cancelling pending record pages clears incomplete results and fences late responses", async () => {
  setActivePinia(createPinia());
  let resolve;
  let calls = 0;
  const list = useRecordList(key => key, { getRequestRecordList: () => { ++calls; return new Promise(done => { resolve = done; }); } });
  list.store.acceptNumberedPage({ items: [{ request_id: "previous" }], page: 1, page_size: 50, total: 1, snapshot_at: 1, next_cursor: null });
  const pending = list.loadFirst(DEFAULT_RECORD_FILTERS, "", 50);
  list.cancelPending();
  assert.equal(list.records.value.length, 0);
  assert.equal(list.total.value, 0);
  assert.equal(list.error.value, null);
  assert.equal(list.loading.value, false);
  resolve({ items: [{ request_id: "late" }], page: 1, page_size: 50, total: 1, snapshot_at: 2, next_cursor: null });
  await pending;
  assert.equal(list.records.value.length, 0);
  assert.equal(list.error.value, null);
  await list.loadPage(2);
  assert.equal(calls, 1);
});


test("saved event pagination retains every action and resets for changed saved facts", async () => {
  const events=Array.from({length:131},(_,index)=>({phase:"REQUEST_ENCODE",semantic_object:"TEXT",action:"DROP",reason_code:"UNSUPPORTED_CONTENT",impact:"SEMANTIC_LOSS",occurrence_count:"1",parameters:{input_count:String(index)}}));
  const props=vue.reactive({title:"Request conversion",status:"LOSSY",side:{availability:"COMPLETE",unavailable_reason:null,events}});
  const module=await component("pages/record/components/RecordTransformSide.vue",{vue,"vue-i18n":{useI18n:()=>i18n}});
  const scope=vue.effectScope();const view=scope.run(()=>module.setup(props,{expose(){}}));
  assert.equal(view.visibleEvents.value.length,25);assert.equal(view.visibleEvents.value[0].parameters.input_count,"0");
  view.page.value=2;assert.equal(view.visibleEvents.value[0].parameters.input_count,"25");
  view.page.value=6;assert.equal(view.visibleEvents.value.length,6);assert.equal(view.visibleEvents.value.at(-1).parameters.input_count,"130");
  props.side={availability:"PARTIAL",unavailable_reason:"COLLECTION_FAILED",events:[events[0]]};await vue.nextTick();
  assert.equal(view.page.value,1);assert.equal(view.visibleEvents.value.length,1);
  props.side={availability:"UNAVAILABLE",unavailable_reason:"MISSING_SAVED_DIAGNOSTIC",events:[]};props.status="UNKNOWN";await vue.nextTick();
  assert.equal(view.visibleEvents.value.length,0);assert.equal(view.statusLabel.value,"recordDiagnosticLabels.statuses.UNKNOWN");scope.stop();
});

test("saved safe event parameters retain exact wide counts and explicit zero without rendering arbitrary fields", async () => {
  const props=vue.reactive({title:"Request conversion",status:"CONVERTED",side:{availability:"COMPLETE",unavailable_reason:null,events:[]}});
  const module=await component("pages/record/components/RecordTransformSide.vue",{vue,"vue-i18n":{useI18n:()=>i18n}});
  const scope=vue.effectScope();const view=scope.run(()=>module.setup(props,{expose(){}}));
  const items=view.parameters({parameters:{input_count:"18446744073709551615",default_max_tokens:0,output_count:"0",prompt:"SECRET_ARBITRARY_PARAMETER"}});
  assert.deepEqual(Array.from(items,item=>[item.key,item.value]),[["default_max_tokens","0"],["input_count","18,446,744,073,709,551,615"],["output_count","0"]]);
  assert.equal(view.integer("18446744073709551615"),"18,446,744,073,709,551,615");
  assert.equal(view.integer("SECRET_ARBITRARY_PARAMETER"),"common.notAvailable");scope.stop();
});


test("unknown-only and mixed record URLs load current pages without a reset barrier", async () => {
  for (const current of [{}, { api_key_id: "9007199254740993", money_metric: "WALLET_DEBIT" }]) {
    setActivePinia(createPinia());
    const query = { stream_mode: "STREAMING", transform_future: "LOSSY", amount_min: "1", ...current };
    const parsed = parseRecordRouteState(query), calls = [];
    const list = useRecordList(key => key, { getRequestRecordList: async params => {
      calls.push(params);
      return { items: [{ request_id: "current-row" }], page: 1, page_size: 50, total: 1, snapshot_at: 123, next_cursor: null };
    } });
    await list.loadFirst(parsed.filters, parsed.cursor, parsed.limit);
    assert.equal(calls.length, 1);
    assert.equal(list.error.value, null);
    assert.equal(list.records.value[0].request_id, "current-row");
    for (const key of ["stream_mode", "transform_future", "amount_min"]) assert.equal(key in calls[0], false);
    assert.equal(calls[0].api_key_id, current.api_key_id);
    assert.equal(calls[0].money_metric, current.money_metric ?? "VALUATION");
    assert.equal(list.matchesCache(parseRecordRouteState(current).filters, parsed.cursor, parsed.limit), true);
    assert.equal(recordQuery.recordListRouteMatches(query, parsed.filters, parsed.cursor, parsed.limit), true);
    list.cancelPending();
  }
});
