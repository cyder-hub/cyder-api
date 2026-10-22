import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { createContext, runInContext } from "node:vm";
import { parse, compileScript } from "@vue/compiler-sfc";
import ts from "typescript";
import * as vue from "vue";
import { createPinia, setActivePinia } from "pinia";
import { useRecordList } from "../src/pages/record/composables/useRecordList.ts";
import * as usage from "../src/pages/record/composables/recordUsageCost.ts";
import { calculateRecordTokensPerSecond as speed, calculateRecordCacheRate as cache, buildRecordTimingMetrics as timing, buildRecordUsageMetrics } from "../src/pages/record/composables/recordListPresentation.ts";
import { DEFAULT_RECORD_FILTERS, buildRecordListParams, parseRecordRouteState, mergeRecordFiltersIntoQuery, validRecordMoneyFilters } from "../src/pages/record/composables/useRecordQuery.ts";
import { buildRecordListQuery } from "../src/services/query.ts";
import { requestFinancialPresentation } from "../src/pages/record/composables/costPresentation.ts";
const read = path => readFile(new URL(`../${path}`, import.meta.url), "utf8");
const base = { primary_output_tokens: "25", upstream_request_sent_after_ms: 100, first_token_after_ms: 200, total_duration_ms: 1200, actual_response_mode: "STREAMING" };
async function component(path, modules) {
  const parsed = parse(await read(`src/${path}`), { filename: path });
  assert.deepEqual(parsed.errors, []);
  const source = compileScript(parsed.descriptor, { id: "phase2-record" }).content;
  const code = ts.transpileModule(source, { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } }).outputText;
  const exports = {};
  runInContext(code, createContext({ exports, require: name => modules[name] ?? {} }));
  return exports.default;
}
const i18n = { t: key => key, locale: vue.ref("en"), te: () => true };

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

test("amount basis, exact picos bounds and false adjustment predicates go to server before paging", () => {
  const filters = { ...DEFAULT_RECORD_FILTERS, money_metric: "WALLET_DEBIT", amount_min: "0", amount_max: "9223372.036854775807", has_pricing_adjustment: "false" };
  assert.equal(validRecordMoneyFilters(filters), true);
  const params = buildRecordListParams(filters, "", 20, 4, 123);
  assert.equal(params.amount_picos_min, "0"); assert.equal(params.amount_picos_max, "9223372036854775807");
  assert.equal(params.has_pricing_adjustment, false); assert.equal(params.money_metric, "WALLET_DEBIT"); assert.equal(params.page, 4); assert.equal(params.snapshot_at, 123);
  const route = mergeRecordFiltersIntoQuery({}, filters);
  assert.deepEqual(parseRecordRouteState(route).filters, filters);
  assert.equal(new URLSearchParams(buildRecordListQuery(params)).get("amount_picos_max"), "9223372036854775807");
  for (const extra of [{ amount_min: "2", amount_max: "1" }, { amount_min: "-1" }, { amount_min: "0.0000000000001" }, { amount_max: "9223372.036854775808" }]) assert.equal(validRecordMoneyFilters({ ...filters, ...extra }), false);
  assert.equal(parseRecordRouteState({ money_metric: "LEGACY" }).filters.money_metric, "VALUATION");
});

test("saved usage pagination bounds rendered rows and resets when the selected request changes", async () => {
  const props = vue.reactive({ owner: { usage: Array.from({ length: 121 }, (_, index) => ({ measure: "TOKEN", direction: "OUTPUT", quantity: String(index) })) }, requestCharge: null, currency: "USD", showPrices: true });
  const module = await component("pages/record/components/SavedUsageTable.vue", { vue, "vue-i18n": { useI18n: () => i18n }, "../composables/recordUsageCost": usage });
  const view = module.setup(props, { expose() {} });
  assert.equal(view.rows.value.length, 121); assert.equal(view.visibleRows.value.length, 50);
  view.page.value = 3; assert.equal(view.visibleRows.value.length, 21); assert.equal(view.visibleRows.value[0].quantity, "100");
  props.owner = { usage: [] }; await vue.nextTick(); assert.equal(view.page.value, 1); assert.equal(view.visibleRows.value.length, 0);
});

test("personal billing renders only safe owners and hides non-wallet price columns", async () => {
  const billing = vue.reactive({ usage: [], images: [], pricing: null, request_charge: null, tool: null });
  const module = await component("pages/account-record/WalletPricingComponents.vue", { vue, "@/i18n": { useAppI18n: () => i18n } });
  const view = module.setup({ billing }, { expose() {} });
  assert.equal(view.owners.value.length, 1); assert.equal(view.owners.value[0].value.pricing, null);
  billing.tool = { usage: [], images: [], pricing: { wallet_amount_picos: "0", wallet_currency: "USD", wallet_settlement_status: "UNSETTLED" } };
  assert.equal(view.owners.value.length, 2); assert.equal(view.owners.value[1].charge, null);
  const source = await read("src/pages/account-record/WalletPricingComponents.vue");
  assert.match(source, /:show-prices="owner.value.pricing !== null"/);
  assert.doesNotMatch(source, /cost_amount|cost_status|rate_card_version_id|billing_profile_version_id|fx_rate_fact_id|api\/admin|fetch\(/);
});

test("management and personal details share the HTTP golden saved-price subset", async () => {
  const golden = JSON.parse(await read("tests/fixtures/phase2-record-detail.json"));
  const amounts = usage.savedOwnerSubtotals(golden.billing, "RATED", golden.billing.request_charge);
  assert.deepEqual(amounts, golden.pricing);
  const view = requestFinancialPresentation({ ...golden, wallet_currency_code: "USD", pricing_usd_amount_picos: "10", cost_usd_amount_picos: "10", wallet_usd_amount_picos: "0", pricing_status: "RATED", cost_status: "RATED", wallet_settlement_status: "NOT_REQUIRED" });
  assert.equal(view.valuation.amount, "USD 0.00000000001"); assert.equal(view.cost.amount, view.valuation.amount); assert.equal(view.wallet.amount, "USD 0.00");
  const rust = await read("../server/tests/database_refactor_phase2_http/records.rs");
  assert.match(rust, /include_str!\([\s\S]*phase2-record-detail.json/);
});


test("retired record links require an explicit reset and never become valid unfiltered cache hits", () => {
  const query = { transform_outcome: "FAILED", transform_failure_origin_is_null: "true", transform_future: "X", upstream_protocol: "OPENAI", user_id: "9007199254740993", record_tab: "overview" };
  const parsed = parseRecordRouteState(query);
  assert.deepEqual(parsed.retiredFilterKeys, ["transform_outcome", "transform_failure_origin_is_null", "transform_future", "upstream_protocol"]);
  assert.equal(Object.keys(buildRecordListParams(parsed.filters)).some(key => key.startsWith("transform_")), false);
  const reset = mergeRecordFiltersIntoQuery(query, DEFAULT_RECORD_FILTERS);
  assert.deepEqual(parseRecordRouteState(reset).retiredFilterKeys, []);
  assert.equal(reset.record_tab, "overview");
  assert.equal(reset.user_id, undefined);
});

test("rejecting retired filters clears previous results and fences pending pages", async () => {
  setActivePinia(createPinia());
  let resolve;
  let calls = 0;
  const list = useRecordList(key => key, { getRequestRecordList: () => { ++calls; return new Promise(done => { resolve = done; }); } });
  list.store.acceptNumberedPage({ items: [{ request_id: "previous" }], page: 1, page_size: 50, total: 1, snapshot_at: 1, next_cursor: null });
  const pending = list.loadFirst(DEFAULT_RECORD_FILTERS, "", 50);
  list.rejectFilters("reset required");
  assert.equal(list.records.value.length, 0);
  assert.equal(list.total.value, 0);
  assert.equal(list.error.value, "reset required");
  assert.equal(list.loading.value, false);
  resolve({ items: [{ request_id: "late" }], page: 1, page_size: 50, total: 1, snapshot_at: 2, next_cursor: null });
  await pending;
  assert.equal(list.records.value.length, 0);
  assert.equal(list.error.value, "reset required");
  await list.loadPage(2);
  assert.equal(calls, 1);
});
