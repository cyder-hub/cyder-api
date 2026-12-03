import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  FX_SOURCE_HEALTHS,
  buildFxHealthView,
  fxAvailability,
  fxSourceLabelKey,
  fxStatePair,
  buildManualFxRatePayload,
  committedFxSourceRevision,
  formatFxDecimal,
  formatFxRatio,
  parseFxRatePicos,
  safeFxProviderErrorKey,
} from "../src/pages/fx-rate/composables/fxRateState.ts";
import { navItems } from "../src/router/nav-items.ts";
import { RouteName } from "../src/router/route-names.ts";

const ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");

test("FX saved source receipt requires the explicit follow-up failure contract", () => {
  const error = { response: { status: 503, data: {
    code: 1527, symbol: "FX_SOURCE_COMMITTED_FOLLOWUP_FAILED", committed: true,
    resource: { type: "FX_SOURCE", revision: 0 },
  } } };
  assert.equal(committedFxSourceRevision(error), 0);
  for (const revision of [-1, "1", 1.5, null, Number.MAX_SAFE_INTEGER + 1]) {
    const copy = structuredClone(error); copy.response.data.resource.revision = revision;
    assert.equal(committedFxSourceRevision(copy), null);
  }
  const failed = structuredClone(error); failed.response.data.committed = false;
  assert.equal(committedFxSourceRevision(failed), null);
  const wrong = structuredClone(error); wrong.response.data.symbol = "RUNTIME_SYNC_FAILED";
  assert.equal(committedFxSourceRevision(wrong), null);
});

test("manual FX input serializes an exact positive pico string", () => {
  assert.equal(parseFxRatePicos("7.25"), "7250000000000");
  assert.equal(parseFxRatePicos("0.000000000001"), "1");
  assert.equal(
    parseFxRatePicos("9223372.036854775807"),
    "9223372036854775807",
  );
  assert.throws(() => parseFxRatePicos("0"), /RATE_POSITIVE/);
  assert.throws(() => parseFxRatePicos("1e2"), /RATE_INVALID/);
  assert.throws(() => parseFxRatePicos("1.0000000000001"), /RATE_TOO_PRECISE/);
  assert.throws(() => parseFxRatePicos("9223372.036854775808"), /RATE_TOO_LARGE/);
  assert.equal(formatFxRatio("29", "4"), "29 / 4");
});

test("current FX values preserve exact ratios without floating point formatting", () => {
  assert.equal(formatFxDecimal("8", "1"), "8");
  assert.equal(formatFxDecimal("29", "4"), "7.25");
  assert.equal(formatFxDecimal("1", "3"), "0.333333333333…");
  assert.equal(formatFxDecimal("1", "-2"), "-0.5");
  assert.equal(formatFxDecimal("1", "0"), "—");
  assert.equal(formatFxDecimal("9007199254740993", "1"), "9007199254740993");
});

test("manual FX fixes USD/CNY and preserves the captured state pair with an optional reason", () => {
  const expected = fxStatePair({ revision: 8, current_fact_id: null });
  const input = { expected, rate: "7.25", reason: " operator evidence " };
  const first = buildManualFxRatePayload(input);
  assert.deepEqual(first, buildManualFxRatePayload(input));
  assert.deepEqual(first, { expected_revision: 8, expected_fact_id: null, rate_picos: "7250000000000", reason: "operator evidence" });
  assert.deepEqual(buildManualFxRatePayload({ ...input, reason: "  " }), { expected_revision: 8, expected_fact_id: null, rate_picos: "7250000000000" });
  assert.equal(buildManualFxRatePayload({ ...input, reason: "😀".repeat(500) }).reason.length, 1000);
  assert.throws(() => buildManualFxRatePayload({ ...input, reason: "😀".repeat(501) }), /REASON_TOO_LONG/);
  for (const status of [{revision:-1,current_fact_id:null},{revision:0,current_fact_id:0},{revision:Number.MAX_SAFE_INTEGER+1,current_fact_id:1}]) assert.throws(() => fxStatePair(status), /STATE_REQUIRED/);
});

test("dispatch initialization is independent from process refresh health", () => {
  for (const health of FX_SOURCE_HEALTHS) {
    assert.equal(fxAvailability({ health, current_fact_id: null, last_error_code: null }).blocked, true);
    assert.equal(fxAvailability({ health, current_fact_id: 99, last_error_code: null }).blocked, false);
  }
  assert.equal(fxAvailability({ health: "FETCH_FAILED", current_fact_id: 99, last_error_code: "FETCH_TIMEOUT" }).descriptionKey, "fxRatePage.availability.retainedAfterFailure");
  assert.equal(fxAvailability({ health: "NOT_REFRESHED", current_fact_id: 99, last_error_code: null }).descriptionKey, "fxRatePage.availability.notRefreshed");
});

test("the preset is a saved rate with a distinct source label and exact ratio", async () => {
  const key = fxSourceLabelKey("PRESET");
  assert.equal(key, "fxRatePage.sources.PRESET");
  assert.equal(formatFxRatio("72691", "10907"), "72691 / 10907");
  const translations = await Promise.all(["en", "zh"].map(async locale =>
    JSON.parse(await readSource(`src/i18n/locales/${locale}/messages.json`)).fxRatePage.sources.PRESET,
  ));
  assert.deepEqual(translations, ["System preset", "系统预置"]);
  assert.equal(fxAvailability({ health: "NOT_REFRESHED", current_fact_id: 99, last_error_code: null }).blocked, false);
});

test("Dashboard attention consumes the seven-state server DTO without recreating the seven-day boundary", () => {
  assert.deepEqual(FX_SOURCE_HEALTHS, [
    "MISSING",
    "NOT_REFRESHED",
    "HEALTHY",
    "STALE",
    "FETCH_FAILED",
    "MANUAL_OVERRIDE",
    "DISABLED",
  ]);
  assert.equal(buildFxHealthView("MISSING").attention, true);
  assert.equal(buildFxHealthView("STALE").attention, true);
  assert.equal(buildFxHealthView("FETCH_FAILED").attention, true);
  assert.equal(buildFxHealthView("MANUAL_OVERRIDE").attention, true);
  assert.equal(buildFxHealthView("HEALTHY").attention, false);
  assert.equal(buildFxHealthView("DISABLED").attention, false);
  assert.equal(buildFxHealthView("HEALTHY").labelKey, "fxRatePage.health.HEALTHY.label");
});

test("provider failures map to closed safe copy and never expose a raw response", () => {
  assert.equal(
    safeFxProviderErrorKey("FETCH_TIMEOUT"),
    "fxRatePage.providerErrors.FETCH_TIMEOUT",
  );
  assert.equal(
    safeFxProviderErrorKey("surprise upstream body"),
    "fxRatePage.providerErrors.UNKNOWN",
  );
  assert.equal(safeFxProviderErrorKey(null), null);
});

test("FX history is available from Settings while services and stale guards remain wired", async () => {
  const [router, service, state, page, settings] = await Promise.all([
    readSource("src/router/index.ts"),
    readSource("src/services/fxRates.ts"),
    readSource("src/pages/fx-rate/composables/useFxRateData.ts"),
    readSource("src/pages/fx-rate/FxRatePage.vue"),
    readSource("src/pages/settings/components/SettingsFxSection.vue"),
  ]);
  const nav = navItems.find((item) => item.name === RouteName.FxRate);
  assert.equal(nav, undefined);
  assert.match(router, /path:\s*"fx-rate"[\s\S]*name:\s*RouteName.FxRate/);
  assert.match(router, /name:\s*RouteName.FxRate[\s\S]*redirect:\s*\(to\)\s*=>[\s\S]*name:\s*RouteName.Settings[\s\S]*query:\s*to\.query/);
  assert.match(settings, /<FxRatePage v-if="open" embedded/);
  assert.match(settings, /sm:max-w-\[min\(96rem,calc\(100vw-2rem\)\)\]/);
  assert.match(settings, /min-h-0 flex-1 overflow-y-auto/);
  for (const route of ["status", "current", "facts", "manual", "automatic-source", "refresh"]) {
    assert.match(service, new RegExp(`fx-rates/${route}`));
  }
  assert.match(service, /getCurrentFxRates\(signal\?: AbortSignal, parent\?: string\): Promise<FxCurrentRates>/);
  assert.match(service, /fx-rates\/current", \{ signal, _cyderPerformanceParent: parent \}/);
  assert.match(await readSource("src/services/types/fxRates.ts"), /interface FxCurrentRates/);
  assert.match(service, /cursor_effective_at/);
  assert.match(service, /getFxRateFact\(id: number\)/);
  assert.match(service, /fx-rates\/facts\/\$\{id\}/);
  assert.match(service, /FxStatePair/);
  assert.match(state, /statusGeneration/);
  assert.match(state, /currentGeneration/);
  assert.match(state, /loadCurrent/);
  assert.match(state, /factGeneration/);
  assert.match(state, /getFxHttpErrorCode\(error\) === 1524/);
  assert.match(state, /ensureFactVisible/);
  assert.match(state, /getFxRateFact\(factId\)/);
  assert.match(page, /safeFxProviderErrorKey/);
  assert.match(page, /result\.outcome === "FAILED"/);
  assert.match(page, /route\.query\.fact_id/);
  assert.match(page, /ensureFactVisible\(factId\)/);
  assert.match(page, /scrollIntoView/);
  assert.match(page, /<FxCurrentRatesPanel/);
  assert.doesNotMatch(page, /FxUsdBackfillPanel/);
});

test("FX source display follows the latest immutable fact after automatic enable", async () => {
  const [types, service, banner, facts, current] = await Promise.all([
    readSource("src/services/types/fxRates.ts"),
    readSource("src/services/fxRates.ts"),
    readSource("src/pages/fx-rate/components/FxStatusBanner.vue"),
    readSource("src/pages/fx-rate/components/FxFactList.vue"),
    readSource("src/pages/fx-rate/components/FxCurrentRatesPanel.vue"),
  ]);
  assert.match(types, /current_fact_id: number \| null/);
  assert.doesNotMatch(types, /active_provider|pending_provider|manual_override/);
  assert.match(types, /"ECB" \| "MANUAL" \| "PRESET"/);
  assert.match(service, /\.\.\.expected,[\s\S]*enabled/);
  assert.doesNotMatch(service, /provider,\s*\n\s*\}/);
  assert.match(banner, /fxAvailability/);
  assert.match(banner, /fxSourceLabelKey/);
  assert.match(facts, /fact\.effective_at/);
  assert.match(facts, /`fx-fact-\$\{fact\.id\}`/);
  assert.doesNotMatch(facts, /fact\.created_at|fact\.fetched_at/);
  assert.match(current, /formatFxDecimal/);
  assert.match(current, /rates\.inverse/);
  assert.match(current, /data-fx-fact-link/);
});

test("FX facts and command surfaces remain read-only, responsive, and free of arbitrary integration inputs", async () => {
  const [page, facts, manual] = await Promise.all([
    readSource("src/pages/fx-rate/FxRatePage.vue"),
    readSource("src/pages/fx-rate/components/FxFactList.vue"),
    readSource("src/pages/fx-rate/components/FxManualRateDialog.vue"),
  ]);
  assert.match(facts, /grid-cols-1/);
  assert.match(page, /w-full sm:w-auto/);
  assert.match(facts, /md:hidden/);
  assert.match(facts, /hidden overflow-hidden md:block/);
  assert.match(facts, /<Table scroll container-class="h-auto max-h-\[36rem\]"/);
  assert.match(facts, /<TableHeader sticky>/);
  assert.match(facts, /key="fact\.id"/);
  assert.match(facts, /data-fx-fact-id/);
  assert.match(page, /:target-fact-id="targetFactId"/);
  assert.match(manual, /<form[^>]*@submit\.prevent/);
  assert.match(manual, /FieldLabel for="fx-manual-rate"/);
  assert.match(manual, /Input id="fx-manual-rate"/);
  assert.doesNotMatch(manual, /\bid="fx-rate"/);
  assert.match(manual, /needsReview/);
  for (const source of [page, facts, manual]) {
    assert.doesNotMatch(source, /JSONPath|api[_-]?key|secret|webhook/i);
    assert.doesNotMatch(source, /type="url"|base[_-]?url|endpoint[_-]?url/i);
  }
  assert.doesNotMatch(facts, /delete|edit|update|rerate/i);
  for (const source of [facts, manual]) assert.doesNotMatch(source, /observation|derivation|published_at|operation_id|baseCurrency|quoteCurrency/);
});

test("English and Chinese cover all FX health, commands, and Dashboard states", async () => {
  const [english, chinese] = await Promise.all([
    readSource("src/i18n/locales/en/messages.json").then(JSON.parse),
    readSource("src/i18n/locales/zh/messages.json").then(JSON.parse),
  ]);
  for (const messages of [english, chinese]) {
    assert.ok(messages.sidebar.fxRate);
    assert.ok(messages.dashboard.fx.action);
    assert.deepEqual(Object.keys(messages.fxRatePage.health), FX_SOURCE_HEALTHS);
    assert.ok(messages.fxRatePage.manual.rateHelp);
    assert.ok(messages.fxRatePage.automatic.refreshFailed);
    assert.ok(messages.fxRatePage.facts.loadMore);
    assert.ok(messages.fxRatePage.providerErrors.UNKNOWN);
    assert.ok(messages.fxRatePage.current.exactRatio);
    assert.ok(messages.fxRatePage.availability.initialize);
    assert.ok(messages.fxRatePage.availability.retainedAfterFailure);
    assert.ok(messages.fxRatePage.manual.reviewCurrent);
  }
});
