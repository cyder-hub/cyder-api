import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { createContext, runInContext } from "node:vm";
import { parse, compileScript } from "@vue/compiler-sfc";
import ts from "typescript";
import * as vue from "vue";
import * as amounts from "../src/utils/exactAmounts.ts";
import { formatTokenCount } from "../src/utils/exactAmounts.ts";
import { zeroFilledSeries, tokenValueState, moneyDisplayState } from "../src/utils/statisticsPresentation.ts";
import { absoluteTimeDraft } from "../src/composables/statisticsQueryState.ts";

test("aggregate Tokens use exact decimal thresholds and up to three decimals without trailing zeros", () => {
  for (const [raw, display] of [
    ["0", "0"], ["999", "999"], ["1000", "1 K"], ["1784", "1.784 K"],
    ["1785", "1.785 K"], ["999999", "999.999 K"], ["1000000", "1 M"],
    ["235690000", "235.69 M"], ["1780000000", "1.78 B"], ["1000000000000", "1 T"],
    ["9007199254740993", "9,007.199 T"], ["340282366920938463463374607431768211455", "340,282,366,920,938,463,463,374,607.432 T"],
  ]) assert.equal(formatTokenCount(raw, "en-US"), display, raw);
  for (const value of [null, undefined, "", "-1", "1.2", "NaN"]) assert.equal(formatTokenCount(value), null);
});

test("requests remain full integers below one million; money and latency retain their semantic precision", () => {
  for (const [raw, display] of [["0", "0"], ["12345", "12,345"], ["999999", "999,999"], ["1000000", "1M"], ["1023000", "1.023M"], ["1234567890", "1.235B"]]) assert.equal(amounts.formatRequestCount(raw, "en-US"), display);
  for (const [raw, display] of [["1", "0.000"], ["500000000", "0.001"], ["1234500000000", "1.235"], ["-1234500000000", "-1.235"], ["-1", "0.000"], ["12000000000000000000", "12000000.000"]]) assert.equal(amounts.formatAggregatePicoAmount(raw), display);
  assert.equal(amounts.formatPicoAmountString("12340000"), "0.00001234");
  assert.equal(amounts.formatPicoAmountString("2000000000000"), "2");
  assert.equal(amounts.formatAggregateDecimalAmount("12.3400", "USD"), "USD 12.340");
  assert.equal(amounts.formatSeconds("1234"), "1.234");
  assert.equal(amounts.formatSeconds("1", "2"), "0.001");
  assert.equal(amounts.formatSeconds("1000", "3"), "0.333");
  assert.equal(amounts.formatSeconds("1", "0"), null);
  assert.equal(amounts.formatTps(8), "8");
  assert.equal(amounts.formatTps(23.456), "23.46");
});

test("empty and missing chart values draw zero without changing source coverage", () => {
  const source = [null, 0, 12, undefined, NaN, Infinity];
  assert.deepEqual(zeroFilledSeries(source), [0, 0, 12, 0, 0, 0]);
  assert.deepEqual(zeroFilledSeries([]), [0, 0]);
  assert.equal(source[0], null);
  assert.deepEqual(tokenValueState("0", [{known_sum:"0", known_samples:"0", unknown_samples:"1"}]), {known:null,partial:false});
  assert.equal(moneyDisplayState({complete:false,known_usd_components:"0"}), "UNKNOWN");
});

test("custom range starts in the application timezone, including exact DST offsets", () => {
  const range = {start_ms:Date.parse("2026-11-01T05:30:00Z"),end_ms:Date.parse("2026-11-01T06:30:00Z")};
  const draft = absoluteTimeDraft(range, "America/New_York");
  assert.equal(draft.start_local, "2026-11-01T01:30:00");
  assert.equal(draft.end_local, "2026-11-01T01:30:00");
  assert.equal(draft.start_offset_seconds, -14400);
  assert.equal(draft.end_offset_seconds, -18000);
});

test("Token component defaults missing counts to zero and keeps exact evidence in its hover content", async () => {
  const path = new URL("../src/components/TokenAmount.vue", import.meta.url);
  const parsed = parse(await readFile(path, "utf8"), {filename:path.pathname});
  const script = compileScript(parsed.descriptor, {id:"token-display"}).content;
  const exports = {}, modules = {vue,"vue-i18n":{useI18n:()=>({locale:vue.ref("en-US"),t:key=>key})},"@/utils/exactAmounts":amounts};
  runInContext(ts.transpileModule(script,{compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText,createContext({exports,require:name=>modules[name]??{}}));
  const props = vue.reactive({value:null,partial:false});
  const view = exports.default.setup(props,{expose(){}});
  assert.equal(view.display.value, "0");
  assert.equal(view.showExact.value, false);
  props.value = "1234";
  assert.equal(view.showExact.value, false);
  props.value = null;
  assert.equal(view.detail.value, "homeStats.noValidData");
  props.value = "235690000";
  assert.equal(view.display.value, "235.69 M");
  assert.equal(view.showExact.value, true);
  assert.equal(view.detail.value, "235,690,000");
  props.value = "9007199254740993";
  props.partial = true;
  assert.equal(view.detail.value, "9,007,199,254,740,993");
  props.hint = "coverage details";
  assert.equal(view.detail.value, "9,007,199,254,740,993", "exact-number hover contains only the number");
});
