import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { createContext, runInContext } from "node:vm";
import { parse, compileScript } from "@vue/compiler-sfc";
import ts from "typescript";
import * as vue from "vue";
import * as credit from "../src/composables/creditAccountState.ts";
import * as userState from "../src/pages/user/userState.ts";
import { createCreditCycleState } from "../src/pages/account-credit/creditCycleState.ts";
import { creditMoney } from "../src/pages/account-credit/creditPresentation.ts";

const read = path => readFile(new URL(`../src/${path}`, import.meta.url), "utf8");
const plain = value => JSON.parse(JSON.stringify(value));
async function execute(path, modules, component = false) {
  let source = await read(path);
  if (component) { const parsed = parse(source, { filename: path }); assert.deepEqual(parsed.errors, []); source = compileScript(parsed.descriptor, { id: "phase2-credit" }).content; }
  const code = ts.transpileModule(source, { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } }).outputText;
  const exports = {};
  runInContext(code, createContext({ exports, require: name => modules[name] ?? {}, AbortController }), { filename: path });
  return exports;
}
const draft = cap => ({ mode: "FIXED_GRANT", interval: "MONTHLY", grantAmount: "10", capAmount: cap, targetAmount: "" });

test("fixed grant cap is optional, positive when supplied, and may be below the grant", () => {
  assert.equal(credit.buildCreditPlanPayload(draft("")).cap_amount_micros, null);
  assert.equal(credit.buildCreditPlanPayload(draft("  ")).cap_amount_micros, null);
  assert.equal(credit.buildCreditPlanPayload(draft("1")).cap_amount_micros, 1000000);
  assert.throws(() => credit.buildCreditPlanPayload(draft("0")), /MUST_BE_POSITIVE/);
  assert.throws(() => credit.buildCreditPlanPayload(draft("-1")), /FORMAT/);
  assert.throws(() => credit.buildCreditPlanPayload(draft("0.0000001")), /FORMAT/);
  assert.equal(credit.parseCreditMoneyInput("9223372.036854"), 9223372036854);
  assert.throws(() => credit.parseCreditMoneyInput("9223372.036855"), /TOO_LARGE/);
  const zero = credit.buildCreditAdjustmentPayload({ operationId: "00000000-0000-0000-0000-000000000007", operation: "SET_TO", amount: "0", reason: "zero balance" });
  assert.equal(zero.amount_micros, 0);
});

test("the plan form keeps the cap optional while grant and target inputs remain required", async () => {
  const source = await read("components/credit/CreditPlanFields.vue");
  const fields = [];
  function walk(node) { if (node.tag === "CreditMoneyInput") fields.push(node); for (const child of node.children ?? []) walk(child); }
  walk(parse(source).descriptor.template.ast);
  const field = name => fields.find(node => node.props.some(prop => prop.name === "model" && prop.exp?.content === `draft.${name}`));
  assert.equal(field("capAmount").props.some(prop => prop.name === "required"), false);
  assert.equal(field("grantAmount").props.some(prop => prop.name === "required"), true);
  assert.equal(field("targetAmount").props.some(prop => prop.name === "required"), true);
  assert.doesNotMatch(source, /effective_from|future|enable/);
});

test("plan HTTP saves a disabled new plan and omits initial_enabled on edits", async () => {
  const calls = [];
  const request = Object.fromEntries(["put", "post"].map(method => [method, (...args) => { calls.push([method, ...plain(args)]); return Promise.resolve({}); }]));
  const service = await execute("services/users.ts", { "./http": { request } });
  const plan = credit.buildCreditPlanPayload(draft(""));
  await service.replaceUserPlan(7, null, plan);
  assert.deepEqual(calls[0], ["put", "/api/admin/user/7/plan", { expected_revision: null, initial_enabled: false, plan }]);
  await service.replaceUserPlan(7, 4, plan);
  assert.deepEqual(calls[1], ["put", "/api/admin/user/7/plan", { expected_revision: 4, plan }]);
  await service.enableUserPlan(7, 5); await service.disableUserPlan(7, 6);
  assert.deepEqual(calls[2], ["post", "/api/admin/user/7/plan/enable", { expected_revision: 5 }]);
  assert.deepEqual(calls[3], ["post", "/api/admin/user/7/plan/disable", { expected_revision: 6 }]);
});

test("User page separates rule save and enable and retains an exact zero adjustment receipt", async () => {
  const calls = [], notices = [];
  const user = { id: 7, nickname: "synthetic", is_enabled: true, rate_limit_rpm: null, max_concurrent_requests: null, wallet: { currency_code: "USD", available_amount_picos: "9007199254740993" } };
  const current = { user_id: 7, revision: 4, enabled: false, mode: "FIXED_GRANT", interval: "MONTHLY", amount_picos: "10000000000000", cap_amount_picos: null };
  const modules = {
    vue: { ...vue, onMounted() {}, onUnmounted() {} },
    "vue-i18n": { useI18n: () => ({ t: key => key, locale: vue.ref("en") }) },
    "vue-router": { useRoute: () => ({ params: { id: "7" }, query: {} }), useRouter: () => ({}), onBeforeRouteLeave() {} },
    "@/store/authStore": { useAuthStore: () => ({ lifecycle: "authenticated", clearReauth() {} }) },
    "@/services/accountScope": { currentAccountGeneration: () => 1, onAccountScopeChange: () => () => {} },
    "@/composables/creditAccountState": credit,
    "./userState": userState,
    "@/services/uiFeedback": { toastController: { success: value => notices.push(value), error: value => { throw Error(value); } } },
    "@/services/users": {
      async replaceUserPlan(id, revision, plan) { calls.push(["save", id, revision, plain(plan)]); return current; },
      async enableUserPlan(id, revision) { calls.push(["enable", id, revision]); return { ...current, revision: 5, enabled: true }; },
      async getUser() { return user; },
      async adjustUserWallet(id, payload) { calls.push(["adjust", id, plain(payload)]); return { wallet: user.wallet, applied_delta_picos: "0", resulting_available_amount_picos: "0", created: false, operation_id: payload.operation_id }; },
    },
  };
  const module = await execute("pages/user/UserDetailPage.vue", modules, true);
  const view = module.default.setup({}, { expose() {} }); view.user.value = user; view.plan.value = current;
  view.openPlan(); view.planDraft.value.grantAmount = "11"; await view.savePlan();
  assert.equal(calls.length, 1); assert.equal(view.plan.value.enabled, false);
  await view.enablePlan(); assert.deepEqual(calls[1], ["enable", 7, 4]); assert.equal(view.plan.value.enabled, true);
  view.operationId.value = "00000000-0000-0000-0000-000000000007"; view.adjustmentOperation.value = "SET_TO"; view.adjustmentAmount.value = "0"; view.adjustmentReason.value = "historical zero";
  await view.adjustWallet(); assert.equal(view.lastAdjustment.value.applied_delta_picos, "0"); assert.equal(view.lastAdjustment.value.resulting_available_amount_picos, "0");
  assert.equal(view.user.value.wallet.available_amount_picos, "9007199254740993", "historical receipt result never replaces the current wallet with zero");
  view.clearSensitiveState(); assert.equal(view.lastAdjustment.value, null);
});

function pending() { let resolve, reject; const promise = new Promise((yes, no) => { resolve = yes; reject = no; }); return { promise, resolve, reject }; }
const cycles = (number = 1, more = true, cutoff = 100) => ({ as_of_ms: cutoff, limit: 50, next_cursor: more ? `cycle-${number}` : null, items: Array.from({ length: more ? 50 : 2 }, (_, index) => ({ id: `${number}-${index}`, plan_version_id: "9007199254740993", balance_before_picos: "-9007199254740993", amount_picos: "1", currency: "USD", executed_at: 0, local_cycle_key: "DAILY:2026-10-22", starts_at: 0, ends_at: 86400000, timezone: "UTC", execution_reason: "PLAN_ENABLED" })) });
function harness() {
  const requests = []; let generation = 1, blocked = false;
  const controller = createCreditCycleState({ read: (cursor, signal) => { const work = pending(); requests.push({ cursor, signal, work }); return work.promise; }, generation: () => generation, blocked: () => blocked });
  return { controller, requests, switchAccount: () => generation++, block: () => { blocked = true; } };
}
async function ready(h) { const read = h.controller.refresh(); h.requests.at(-1).work.resolve(cycles()); await read; }

test("cycle pages use their own cursor, fixed snapshot, exact posted amount and execution evidence", async () => {
  const h = harness(); await ready(h);
  const next = h.controller.page(2); assert.equal(h.requests[1].cursor, "cycle-1"); h.requests[1].work.resolve(cycles(2)); await next;
  assert.equal(h.controller.state.page, 2); assert.equal(h.controller.state.result.items[0].plan_version_id, "9007199254740993");
  assert.equal(creditMoney(h.controller.state.result.items[0].balance_before_picos, "USD", false, "unknown"), "USD -9007.199254740993");
  assert.equal(creditMoney(h.controller.state.result.items[0].amount_picos, "USD", false, "unknown"), "USD 0.000000000001");
  const stale = h.controller.page(3); h.requests[2].work.resolve(cycles(3, false, 101)); await stale;
  assert.equal(h.controller.state.failed, true); assert.equal(h.controller.state.page, 2);
  const retry = h.controller.retry(); assert.equal(h.requests[3].cursor, "cycle-2"); h.requests[3].work.resolve(cycles(3, false)); await retry;
  assert.equal(h.controller.state.page, 3); assert.equal(h.controller.state.failed, false);
  const fresh = h.controller.page(1); assert.equal(h.requests[4].cursor, null); h.requests[4].work.resolve(cycles(4, false, 200)); await fresh;
  assert.equal(h.controller.state.navigationExtent, 2);
});

test("cycle account switches, re-verification and cancellation never release stale rows", async () => {
  for (const action of [h => h.controller.clear(), h => h.switchAccount(), h => h.block(), h => h.controller.pause()]) {
    const h = harness(), reading = h.controller.refresh(); action(h); h.requests[0].work.resolve(cycles()); await reading;
    assert.equal(h.controller.state.result, null);
  }
  const h = harness(), old = h.controller.refresh(); h.controller.clear(); const fresh = h.controller.refresh();
  h.requests[1].work.resolve(cycles(2, false, 200)); await fresh; h.requests[0].work.resolve(cycles()); await old;
  assert.equal(h.controller.state.result.as_of_ms, 200);
});

test("cycle failures retry independently, unavailable pages do nothing and refresh does not overlap", async () => {
  const h = harness(), first = h.controller.refresh(); await h.controller.refresh(); assert.equal(h.requests.length, 1);
  h.requests[0].work.reject({ response: { status: 503 } }); await first; assert.equal(h.controller.state.failed, true);
  const retry = h.controller.retry(); h.requests[1].work.resolve(cycles(1, false)); await retry;
  for (const page of [2, -1, 1.5, NaN]) await h.controller.page(page);
  assert.equal(h.requests.length, 2);
});

test("cycle API remains session-bound while home funding history hides execution metadata", async () => {
  const calls = [], service = await execute("services/selfCredit.ts", { "./http": { request: { get: (...args) => { calls.push(plain(args)); return Promise.resolve(cycles()); } } } });
  await service.getSelfCreditCycles("opaque-cursor");
  assert.equal(calls[0][0], "/api/me/credit-account/cycles"); assert.deepEqual(calls[0][1].params, { cursor: "opaque-cursor", limit: 50 });
  const page = await read("pages/account-home/SelfBalanceChanges.vue");
  for (const field of ["created_at", "balance_before_picos", "balance_after_picos", "amount_picos"]) assert.ok(page.includes(`row.${field}`), field);
  assert.doesNotMatch(page, /user_id|api\/admin|plan_version_id|local_cycle_key|granted_amount_picos|scheduled_at|setInterval/);
  assert.match(page, /<DialogContent/); assert.match(page, /getSelfCreditChanges/);
});
