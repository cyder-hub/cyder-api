import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { createContext, runInContext } from "node:vm";
import { parse, compileScript } from "@vue/compiler-sfc";
import ts from "typescript";
import * as vue from "vue";
import * as fxState from "../src/pages/fx-rate/composables/fxRateState.ts";
import { createEmptyPricingV5Editor, buildPricingV5Structure, hydratePricingV5Editor, addPricingTier } from "../src/pages/rate-card/composables/pricingProfileV5Editor.ts";
import { parsePicoAmount, formatPicoAmount, parseI64Quantity } from "../src/pages/rate-card/composables/rateCardNumbers.ts";
import { addSelector } from "../src/pages/rate-card/composables/pricingProfileEditor.ts";

async function execute(path, modules, component = false) {
  let source = await readFile(new URL(`../src/${path}`, import.meta.url), "utf8");
  if (component) {
    const parsed = parse(source, { filename: path });
    assert.deepEqual(parsed.errors, []);
    source = compileScript(parsed.descriptor, { id: "phase2-fx" }).content;
  }
  const code = ts.transpileModule(source, { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } }).outputText;
  const exports = {};
  runInContext(code, createContext({ exports, require: name => modules[name] ?? {} }), { filename: path });
  return exports;
}
const plain = value => JSON.parse(JSON.stringify(value));
const status = (revision = 3, fact = 7) => ({ health: "NOT_REFRESHED", automatic_enabled: true, revision, current_fact_id: fact, updated_at: 10, last_attempt_at: null, last_success_at: null, last_error_code: null, stale_after_ms: 604800000, stale_age_ms: null });
const fact = (id, at) => ({ id, base_currency: "USD", quote_currency: "CNY", rate_numerator: "29", rate_denominator: "4", source: "MANUAL", provider_date: null, manual_reason: null, effective_at: at });

function priced(scene = "CONVERSATION") {
  const editor = createEmptyPricingV5Editor(scene);
  for (const item of editor.base.items) { item.flatPrimaryAmount = "9223372.036854775807"; item.flatAlternateAmount = "0"; }
  return editor;
}
function assertCurrent(value) {
  if (Array.isArray(value)) { for (const item of value) assertCurrent(item); }
  else if (value && typeof value === "object") {
    for (const [key, item] of Object.entries(value)) {
      assert.notEqual(key, "pricing_quantity");
      if (["amount_picos", "min_basis_quantity", "unmatched_spec_default_price"].includes(key) && item !== null) assert.equal(typeof item, "string");
      assertCurrent(item);
    }
  }
}

test("V5 exact price and quantity boundaries include i64 max and reject overflow, blanks and exponents", () => {
  assert.equal(parsePicoAmount("9223372.036854775807"), "9223372036854775807");
  assert.equal(formatPicoAmount("9223372036854775807"), "9223372.036854775807");
  assert.equal(parsePicoAmount("0"), "0");
  assert.equal(parsePicoAmount("0.000000000001"), "1");
  assert.equal(parseI64Quantity("9007199254740993"), "9007199254740993");
  for (const amount of ["", "-1", "1e2", "0.0000000000001", "9223372.036854775808"]) assert.throws(() => parsePicoAmount(amount));
  assert.throws(() => parseI64Quantity("9223372036854775808"));
});

test("all V5 scenes serialize fixed-unit strings and never forward stale editor base fields", () => {
  for (const scene of ["CONVERSATION", "EMBEDDING", "RERANK", "COUNT_TOKENS", "IMAGE_GENERATION", "IMAGE_EDIT", "HOSTED_IMAGE_TOOL"]) {
    const editor = priced(scene);
    for (const item of editor.base.items) item.pricingQuantity = "7";
    const result = buildPricingV5Structure(editor, scene);
    assert.equal(result.ok, true, scene);
    assertCurrent(result.pricing);
    for (const item of result.pricing.standard.base.items) assert.equal(item.unit_price.amount_picos, "9223372036854775807");
  }
});

test("V5 scheduled tiers and image default/rows preserve exact prices during reuse", () => {
  const editor = priced("IMAGE_GENERATION"); editor.mode = "SCHEDULED"; editor.scheduleId = 51;
  addPricingTier(editor); editor.tiers[0].threshold = "9007199254740993";
  for (const band of [editor.base, ...editor.tiers]) {
    const image = band.items.find(item => item.selectorId === "image_final"); image.mode = "SPEC_TABLE";
    Object.assign(image.specRows[0], { width: "1024", height: "1024", primaryAmount: "9223372.036854775807", alternateAmount: "0" });
    Object.assign(image, { specDefaultEnabled: true, specPrimaryDefaultAmount: "0", specAlternateDefaultAmount: "9007.199254740993" });
  }
  const saved = buildPricingV5Structure(editor, "IMAGE_GENERATION"); assert.equal(saved.ok, true); assertCurrent(saved.pricing);
  const current = { pricing_schema_version: 5, effective_from: 0, schedule_id: 51, pricing: saved.pricing };
  const reused = hydratePricingV5Editor(current);
  assert.deepEqual(buildPricingV5Structure(reused, "IMAGE_GENERATION").pricing, saved.pricing);
  for (const schema of [2, 3, 4]) assert.throws(() => hydratePricingV5Editor({ ...current, pricing_schema_version: schema }), /Pricing V5/);
  addPricingTier(editor); editor.tiers[1].threshold = "9007199254740992";
  assert.equal(buildPricingV5Structure(editor, "IMAGE_GENERATION").ok, false, "compare integer thresholds without Number rounding");
});

test("conversation final-image prices survive current V5 API hydration", () => {
  const editor = priced(); assert.equal(addSelector(editor, "image_final"), true);
  const image = editor.base.items.find(item => item.selectorId === "image_final");
  image.flatPrimaryAmount = "9007.199254740993";
  const saved = buildPricingV5Structure(editor, "CONVERSATION"); assert.equal(saved.ok, true);
  const reused = hydratePricingV5Editor({ pricing_schema_version: 5, effective_from: 0, schedule_id: null, pricing: saved.pricing });
  assert.deepEqual(buildPricingV5Structure(reused, "CONVERSATION").pricing, saved.pricing);
  assertCurrent(saved.pricing);
});

test("FX current composable sends each captured state pair once and only reconciles a conflict", async () => {
  const commands = [], reads = []; let saved = status(), fail = false;
  const service = {
    async getFxRateStatus() { reads.push("status"); return saved; },
    async getCurrentFxRates() { reads.push("current"); return { as_of: 30, current: fact(saved.current_fact_id, 20), inverse: { rate_numerator: "4", rate_denominator: "29" } }; },
    async getFxRateFacts(cursor) { reads.push(cursor); return { items: [fact(7, 20), fact(6, 10)], next_cursor_effective_at: 10, next_cursor_id: 6 }; },
    async configureAutomaticFxSource(expected, enabled) { commands.push([plain(expected), enabled]); saved = status(4, 8); if (fail) throw { response: { data: { code: 1524 } } }; return { outcome: "UNCHANGED", status: saved }; },
    async recordManualFxRate(payload) { commands.push(plain(payload)); throw { response: { data: { code: 1524 } } }; },
  };
  const module = await execute("pages/fx-rate/composables/useFxRateData.ts", { vue, "@/services/fxRates": service, "@/utils/error": { normalizeError: () => ({ message: "safe" }) }, "./fxRateState": fxState });
  const state = module.useFxRateData();
  assert.throws(() => state.configureAutomatic(false), /unavailable/);
  await state.loadAll(); assert.equal(state.latestFact.value.id, 7);
  fail = true; await assert.rejects(state.configureAutomatic(false));
  assert.deepEqual(commands, [[{ expected_revision: 3, expected_fact_id: 7 }, false]]);
  assert.equal(state.status.value.current_fact_id, 8);
  const draft = { expected_revision: 3, expected_fact_id: 7, rate_picos: "7250000000000" };
  await assert.rejects(state.recordManual(draft));
  assert.deepEqual(commands[1], draft); assert.equal(commands.length, 2, "no automatic replay with the newer state");
  await state.loadFacts(true); assert.deepEqual(plain(reads.at(-1)), { effectiveAt: 10, id: 6 });
  assert.deepEqual(plain(state.facts.value.map(item => item.id)), [7, 6]);
});

test("FX HTTP helper sends the closed Current29 payload and effective-time cursor", async () => {
  const calls = [];
  const request = Object.fromEntries(["get", "post", "put"].map(method => [method, (...args) => { calls.push([method, ...plain(args)]); return Promise.resolve({}); }]));
  const module = await execute("services/fxRates.ts", { "./http": { request } });
  const expected = { expected_revision: 0, expected_fact_id: null };
  await module.configureAutomaticFxSource(expected, false);
  assert.deepEqual(calls[0], ["put", "/api/admin/fx-rates/automatic-source", { ...expected, enabled: false }]);
  await module.recordManualFxRate({ ...expected, rate_picos: "7250000000000" });
  assert.deepEqual(calls[1], ["post", "/api/admin/fx-rates/manual", { ...expected, rate_picos: "7250000000000" }]);
  await module.getFxRateFacts({ effectiveAt: 20, id: 7 });
  assert.deepEqual(calls[2], ["get", "/api/admin/fx-rates/facts", { params: { cursor_effective_at: 20, cursor_id: 7, limit: 50 } }]);
});

test("manual FX conflict keeps the draft blocked until explicit state review", async () => {
  const props = vue.reactive({ open: false, busy: false, status: status(), intentResetToken: 0 }); const sent = [];
  const module = await execute("pages/fx-rate/components/FxManualRateDialog.vue", { vue, "vue-i18n": { useI18n: () => ({ t: key => key }) }, "@/services/uiFeedback": { toastController: { error: message => { throw Error(message); } } }, "../composables/fxRateState": fxState }, true);
  const view = module.default.setup(props, { expose() {}, emit: (event, payload) => sent.push([event, plain(payload)]) });
  props.open = true; await vue.nextTick(); view.form.rate = "7.25"; view.submit();
  assert.equal(sent.length, 1); assert.equal(sent[0][1].expected_fact_id, 7);
  props.status = status(4, 8); props.intentResetToken++; await vue.nextTick(); view.submit();
  assert.equal(sent.length, 1); assert.equal(view.form.rate, "7.25");
  view.acceptCurrentState(); view.submit(); assert.equal(sent.length, 2);
  assert.equal(sent[1][1].expected_fact_id, 8); assert.equal(sent[1][1].expected_revision, 4);
  assert.equal("operation_id" in sent[1][1], false);
});

test("fixed units are shared by editing, previews, personal prices and simulation", async () => {
  const module = await execute("pages/rate-card/composables/pricingQuantity.ts", { "vue-i18n": { useI18n: () => ({ t: (key, values) => [key, values.quantity] }) }, "@/utils/number": { formatNumberValue: value => String(value) } });
  const unit = module.usePricingQuantityText();
  assert.deepEqual(plain(unit("token_input_uncached")), ["rateCardV2.perTokens", "1000000"]);
  assert.deepEqual(plain(unit("image_final")), ["rateCardV2.perImages", "1"]);
  assert.deepEqual(plain(unit("request")), ["rateCardV2.perRequest", "1"]);
  for (const file of ["pages/rate-card/components/RateCardVersionEditor.vue", "pages/rate-card/components/RateCardPriceMatrix.vue", "pages/account-model/SelfPriceMatrix.vue", "components/pricing/PriceSimulationDialog.vue"]) {
    const source = await readFile(new URL(`../src/${file}`, import.meta.url), "utf8");
    assert.match(source, /usePricingQuantityText/); assert.doesNotMatch(source, /pricing_quantity|item\.pricingQuantity/);
  }
});
