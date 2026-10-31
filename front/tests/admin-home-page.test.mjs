import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { createContext, runInContext } from "node:vm";
import { parse, compileScript } from "@vue/compiler-sfc";
import ts from "typescript";
import * as vue from "vue";
import { createAdminHomeState } from "../src/composables/adminHomeBlocks.ts";
import * as amounts from "../src/utils/exactAmounts.ts";
import * as presentation from "../src/utils/adminStatisticsPresentation.ts";
import * as home from "../src/pages/dashboard/composables/homePresentation.ts";
import * as calendar from "../src/pages/account-statistics/statisticsPresentation.ts";
import { ADMIN_STATISTICS_DEFINITION as definition } from "../src/services/types/adminStatistics.ts";
const tick = () => new Promise(resolve => setImmediate(resolve));
function pending() { let resolve; const promise = new Promise(yes => { resolve = yes; }); return { promise, resolve }; }
test("actual home setup publishes resources and today while retained history is still loading", async () => {
  const source = await readFile(new URL("../src/pages/dashboard/components/DashboardHomeOverview.vue", import.meta.url), "utf8"), mounts = [], cleanup = [], calls = [];
  const fetch = kind => (...args) => { const work = pending(); calls.push({ kind, args, work }); return work.promise; };
  const modules = {
    vue: { ...vue, onMounted: fn => mounts.push(fn), onBeforeUnmount: fn => cleanup.push(fn) },
    "@/i18n": { useAppI18n: () => ({ t: key => key, locale: vue.ref("en-US") }) },
    "@/services/accountScope": { accountVerificationState: () => ({ pending: false, failed: false }), currentAccountGeneration: () => 1, onAccountScopeChange: () => () => {}, onAccountVerificationChange: () => () => {} },
    "@/services/statistics": { getStatisticsContext: fetch("context"), getStatisticsOverview: fetch("overview"), getStatisticsToday: fetch("today"), getStatisticsLifetime: fetch("lifetime") },
    "@/services/fxRates": { getCurrentFxRates: fetch("fx") }, "@/services/performance": { beginPageMeasurement: () => null },
    "@/composables/adminHomeBlocks": { createAdminHomeState }, "@/utils/adminStatisticsPresentation": presentation,
    "@/utils/exactAmounts": amounts, "@/pages/account-statistics/statisticsPresentation": calendar, "../composables/homePresentation": home,
  }, exports = {};
  const script = compileScript(parse(source, { filename: "DashboardHomeOverview.vue" }).descriptor, { id: "native-home" }).content;
  runInContext(ts.transpileModule(script, { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } }).outputText, createContext({ exports, require: name => modules[name] ?? {}, document: { visibilityState: "visible", addEventListener() {}, removeEventListener() {} } }));
  const view = exports.default.setup({}, { expose() {} }); mounts.forEach(fn => fn());
  assert.deepEqual(calls.map(c => c.kind), ["overview", "fx"]);
  calls.find(c => c.kind === "overview").work.resolve({ definition, resources: { users: "7", enabled_users: "6" } }); await tick();
  assert.equal(view.overview.value.resources.users, "7");
  calls.find(c => c.kind === "context").work.resolve({ definition, timezone: "UTC", server_time_ms: 10000 }); await tick();
  const q = { known_sum: "0", known_samples: "0", unknown_samples: "0" };
  const summary = { requests: { total: "0", success: "0", error: "0", cancelled: "0" }, success_rate: null, usage: Object.fromEntries(["total", "input", "output", "uncached_input", "cache_read_input", "cache_write_input", "input_images", "output_images"].map(k => [k, q])), money: { pricing: [], cost: [], wallet: [] } };
  summary.usage.cache_ratio = { read_tokens: "0", total_input_tokens: "0", valid_samples: "0" };
  calls.find(c => c.kind === "today").work.resolve({ summary }); await tick();
  assert.ok(view.summaries.value[0].data); assert.equal(view.summaries.value[1].data, null);
  assert.equal(view.state.value.lifetime.status, "loading");
  assert.equal(calls.find(c => c.kind === "today").args[0].as_of_ms, 10000);
  assert.equal(calls.find(c => c.kind === "lifetime").args[0].as_of_ms, 10000);
  cleanup.forEach(fn => fn());
});
test("FX display owns no transport or detail navigation and the page uses only the shared title", async () => {
  const fx = await readFile(new URL("../src/pages/dashboard/components/DashboardFxRates.vue", import.meta.url), "utf8");
  const page = await readFile(new URL("../src/pages/dashboard/DashboardPage.vue", import.meta.url), "utf8");
  assert.doesNotMatch(fx, /getCurrentFxRates|RouterLink|RouteName|onMounted|AbortController/);
  assert.match(fx, /formatFxDecimal/); assert.match(fx, /fxSourceLabelKey/);
  assert.doesNotMatch(page, /PageHeader|<h1/); assert.match(page, /app-page-shell/);
});
