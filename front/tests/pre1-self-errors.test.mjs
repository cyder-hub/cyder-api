import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { selfHistoricalError, selfQueryReason, selfQueryActions, selfErrorDestination, selfAssociatedRequestId } from "../src/services/selfErrors.ts";
import { RouteName } from "../src/router/route-names.ts";
import { createSelfCreditState } from "../src/pages/account-credit/creditState.ts";
import { createPersonalReadBlock } from "../src/pages/personalRead.ts";
import { createConnectionGuideState } from "../src/pages/account-model/connectionGuideState.ts";

const cases = {
  CREDENTIAL: ["CHECK_KEYS", "CONTACT_ADMIN"], ACCESS: ["VIEW_MODELS", "CONTACT_ADMIN"],
  LIMIT: ["WAIT_AND_RETRY", "CONTACT_ADMIN"], BALANCE: ["VIEW_CREDIT", "CONTACT_ADMIN"],
  REQUEST: ["CHECK_REQUEST", "VIEW_MODELS", "CONTACT_ADMIN"],
  UPSTREAM_TIMEOUT: ["WAIT_AND_RETRY", "CONTACT_ADMIN"], UPSTREAM_LIMIT: ["WAIT_AND_RETRY", "CONTACT_ADMIN"],
  UPSTREAM: ["CONTACT_ADMIN"], GATEWAY: ["CONTACT_ADMIN"], CANCELLED: ["CHECK_REQUEST", "CONTACT_ADMIN"],
};
for (const [category, actions] of Object.entries(cases)) {
  test(`historical ${category} offers only its allowed navigation or manual guidance`, () => {
    const result = selfHistoricalError({ category, actions: [...actions, "EXECUTE_PROXY", "ROTATE_KEY", "CHECK_KEYS", "https://private.invalid"], description: "SECRET_PROVIDER_TEXT_ADMIN_NOTE" });
    assert.deepEqual(result, { category, actions });
    assert.doesNotMatch(JSON.stringify(result), /SECRET|private|EXECUTE|ROTATE/);
  });
}

test("unknown or incomplete historical contracts use a safe closed fallback", () => {
  for (const value of [null, "upstream_SECRET", {}, { category: "__proto__", description: "secret" }, { category: "upstream_timeout_error", actions: ["CHECK_KEYS"] }]) {
    assert.deepEqual(selfHistoricalError(value), { category: "GATEWAY", actions: ["CONTACT_ADMIN"] });
  }
  assert.deepEqual(selfHistoricalError({ category: "ACCESS", actions: ["EXECUTE_PROXY"] }), { category: "ACCESS", actions: ["CONTACT_ADMIN"] });
});

test("numeric console codes distinguish sessions, missing records, limits and query timeouts", () => {
  for (const [code, reason] of [[1400,"INVALID"],[1412,"INVALID"],[1410,"CREDENTIAL"],[1411,"ACCESS"],[1413,"BUSY"],[1424,"NOT_FOUND"],[1425,"UNAVAILABLE"],[1426,"BUSY"],[1427,"TIMEOUT"]]) {
    assert.equal(selfQueryReason({ response: { data: { code, msg: "SECRET_UPSTREAM_TEXT" } } }), reason);
    assert.equal(selfQueryReason({ code }), reason);
    assert.equal(selfQueryActions(reason).includes("CHECK_KEYS"), false);
    assert.equal(selfQueryActions(reason).includes("VIEW_CREDIT"), false);
  }
});

test("unknown console envelopes never classify messages or manufacture historical causes", () => {
  for (const value of [null, "permission_error", new Error("credit_balance_exhausted"), { msg: "upstream_timeout_error" }, { code: "1424" }, { code: 9999, status: 404 }, { response: { status: 403, data: { code: 9876, error: { reason: "BALANCE", actions: ["ROTATE_KEY"] } } } }]) {
    assert.equal(selfQueryReason(value), "UNAVAILABLE");
  }
  for (const [status, reason] of [[401,"CREDENTIAL"],[403,"ACCESS"],[404,"NOT_FOUND"],[429,"BUSY"],[503,"UNAVAILABLE"]]) {
    assert.equal(selfQueryReason({ response: { status } }), reason);
    assert.equal(selfQueryReason({ code: "ERR_BAD_RESPONSE", response: { status } }), reason);
  }
  assert.equal(selfQueryReason({ response: { status: 404, data: { code: 1427 } } }), "TIMEOUT");
});

test("error navigation is fixed to self Keys, models and account home", () => {
  assert.equal(selfErrorDestination("CHECK_KEYS"), RouteName.SelfKeys);
  assert.equal(selfErrorDestination("VIEW_MODELS"), RouteName.SelfModels);
  assert.equal(selfErrorDestination("VIEW_CREDIT"), RouteName.Account);
  for (const value of ["CHECK_REQUEST", "WAIT_AND_RETRY", "CONTACT_ADMIN", "ROTATE_KEY", "EXECUTE_PROXY", "Provider", "https://private.invalid"]) assert.equal(selfErrorDestination(value), null);
});

test("associated IDs are preserved exactly and missing IDs are never generated", () => {
  const id = "00000000-0000-0000-0000-000000000123";
  assert.equal(selfAssociatedRequestId(id), id);
  for (const value of [undefined, null, "", "request-id", "secret\n" + id, id + "?other_user=1", "https://private.invalid"]) assert.equal(selfAssociatedRequestId(value), null);
});

function deferred() { let resolve, reject; const promise = new Promise((yes, no) => { resolve = yes; reject = no; }); return { promise, resolve, reject }; }
test("credit query failures keep independent safe reasons and clear them on account changes", async () => {
  let generation = 1;
  const summary = deferred(), ledger = deferred();
  const controller = createSelfCreditState({ generation: () => generation, blocked: () => false, summary: () => summary.promise, transactions: () => ledger.promise });
  const read = controller.refresh();
  summary.reject({ response: { data: { code: 1427, msg: "SECRET_ADMIN_NOTE" } } });
  ledger.reject({ response: { data: { code: 1425, msg: "SECRET_ROUTE" } } });
  await read;
  assert.equal(controller.state.summaryReason, "TIMEOUT"); assert.equal(controller.state.ledgerReason, "UNAVAILABLE");
  assert.doesNotMatch(JSON.stringify(controller.state), /SECRET/);
  generation++; controller.clear();
  assert.equal(controller.state.summaryReason, "UNAVAILABLE"); assert.equal(controller.state.ledgerReason, "UNAVAILABLE");
  assert.equal(controller.state.summaryFailed, false); assert.equal(controller.state.ledgerFailed, false);
});

test("old statistics block failure cannot install reasons after an account change", async () => {
  let generation = 1; const work = deferred();
  const controller = createPersonalReadBlock({ generation: () => generation, blocked: () => false }, () => {});
  const old = controller.read(() => work.promise); generation++; controller.reset(); work.reject({ code: 1410 }); await old;
  assert.equal(controller.state.status, "idle"); assert.equal(controller.state.reason, "UNAVAILABLE"); assert.equal(controller.state.data, null);
  await controller.read(async () => { throw { code: 1426, msg: "SECRET" }; });
  assert.equal(controller.state.reason, "BUSY"); assert.doesNotMatch(JSON.stringify(controller.state), /SECRET/);
});

test("guide query failures remain distinct from capability changes and clear on close", async () => {
  const controller = createConnectionGuideState({ generation: () => 1, blocked: () => false, origin: () => "http://127.0.0.1", copy: async () => true,
    fetch: async () => { throw { response: { data: { code: 1427, msg: "SECRET_CURRENT_PROVIDER" } } }; } });
  await controller.open([{ kind: "direct", name: "Provider/model" }], "Provider/model");
  assert.equal(controller.state.error, "failed"); assert.equal(controller.state.queryReason, "TIMEOUT"); assert.equal(controller.state.connection, null);
  controller.close(); assert.equal(controller.state.queryReason, "UNAVAILABLE"); assert.equal(controller.state.error, null);
});

test("shared UI renders localized codes, allows only read retries and has no command handlers", async () => {
  const source = await readFile(new URL("../src/components/account/SelfErrorNotice.vue", import.meta.url), "utf8");
  assert.match(source, /selfErrors\.history\.\$\{historical.category\}/); assert.match(source, /selfErrors\.query\.\$\{reason\}/);
  assert.match(source, /context === 'query' && retryRead/); assert.match(source, /emit\('retry'\)/);
  assert.match(source, /selfErrors.historicalOnly/); assert.match(source, /selfErrors.queryOnly/); assert.match(source, /selfErrors.noRequestId/);
  assert.doesNotMatch(source, /\.description|\.message|\.msg|v-html|fetch\(|rotateSelfKey|createSelfKey|\/ai\/|setInterval|setTimeout/);
  const records = await readFile(new URL("../src/pages/account-record/SelfRecordPage.vue", import.meta.url), "utf8");
  assert.match(records, /context="history" :history="detail.summary.error" :request-id="detail.summary.request_id"/);
  assert.doesNotMatch(records, /detail.summary.error.description|:request-id="selectedId"/);
});

test("both locales cover every category and action and retain the historical/current distinction", async () => {
  for (const locale of ["en", "zh"]) {
    const messages = JSON.parse(await readFile(new URL(`../src/i18n/locales/${locale}/messages.json`, import.meta.url), "utf8")).selfErrors;
    for (const category of Object.keys(cases)) assert.equal(typeof messages.history[category], "string");
    for (const action of new Set(Object.values(cases).flat())) { assert.equal(typeof messages.actions[action], "string"); assert.equal(typeof messages.help[action], "string"); }
    assert.notEqual(messages.historicalOnly, messages.queryOnly);
  }
});
