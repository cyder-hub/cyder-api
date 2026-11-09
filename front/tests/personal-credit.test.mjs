import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { createSelfCreditState } from "../src/pages/account-credit/creditState.ts";
import { creditMoney, creditNegative, creditRecordQuery, creditScheduledTime } from "../src/pages/account-credit/creditPresentation.ts";
import { recordRequestIdFromQuery, recordDetailUnavailable, recordRouteFiltersChanged } from "../src/pages/account-record/recordState.ts";

const summary = (balance = "1000000000000", currency = "USD") => ({ balance_picos: balance, currency, plan: null, as_of_ms: 100 });
function ledger(number = 1, more = true, asOf = 100) {
  return { as_of_ms: asOf, next_cursor: more ? `v1:${asOf}:1:${number}` : null, limit: 50,
    items: Array.from({ length: 50 }, (_, n) => ({ id: String(number * 100 + n), kind: "MANUAL_ADD", amount_picos: "1", currency: "USD", created_at: 1, request_id: null, cycle: null })) };
}
function pending() { let resolve, reject; const promise = new Promise((yes, no) => { resolve = yes; reject = no; }); return { promise, resolve, reject }; }
function harness() {
  let generation = 1, blocked = false; const summaries = [], ledgers = [];
  const controller = createSelfCreditState({ generation: () => generation, blocked: () => blocked,
    summary: (signal) => { const work = pending(); summaries.push({ signal, work }); return work.promise; },
    transactions: (cursor, signal) => { const work = pending(); ledgers.push({ cursor, signal, work }); return work.promise; } });
  return { controller, summaries, ledgers, generation: () => ++generation, block: (value) => { blocked = value; } };
}
async function ready(h) { const work = h.controller.refresh(); h.summaries.at(-1).work.resolve(summary()); h.ledgers.at(-1).work.resolve(ledger()); await work; }

test("credit display preserves signed one-pico changes and all large digits", () => {
  assert.equal(creditMoney("1", "CNY", true, "unknown"), "CNY +0.000000000001");
  assert.equal(creditMoney("-1", "USD", true, "unknown"), "USD -0.000000000001");
  assert.equal(creditMoney("-9007199254740993", "CNY", false, "unknown"), "CNY -9007.199254740993");
  assert.equal(creditMoney("12000000000000000000", "USD", false, "unknown"), "USD 12000000");
  assert.equal(creditMoney("invalid", "USD", true, "unknown"), "USD unknown");
});

test("known zero balance and a missing plan remain distinct from unknown data", () => {
  assert.equal(creditMoney("0", "CNY", false, "unknown"), "CNY 0");
  assert.equal(creditNegative(summary("0")), false); assert.equal(creditNegative(summary("-1")), true);
  assert.equal(summary().plan, null);
});

test("plan schedule follows its explicit timezone and accepts the zero epoch", () => {
  assert.match(creditScheduledTime(0, "Asia/Shanghai", "en-US"), /Jan 1, 1970.*8:00/);
  assert.match(creditScheduledTime(0, "UTC", "en-US"), /Jan 1, 1970.*12:00/);
  assert.equal(creditScheduledTime(0, "invalid", "en-US"), null);
});

test("initial read independently accepts a live summary and the latest ledger page", async () => {
  const h = harness(); await ready(h);
  assert.equal(h.ledgers[0].cursor, null); assert.equal(h.controller.state.page, 1);
  assert.equal(h.controller.state.summary.balance_picos, "1000000000000");
  assert.equal(h.controller.state.navigationExtent, 51); // known fifty plus next-page sentinel, not a claimed total
});

test("home funding history can page independently without reading an unused wallet summary", async () => {
  const reads = [];
  const controller = createSelfCreditState({ generation: () => 1, blocked: () => false,
    transactions: async cursor => { reads.push(cursor); return { ...ledger(1, false), items:[{ id:"1", amount_picos:"1000000", balance_before_picos:"0", balance_after_picos:"1000000" }] }; },
  });
  await controller.refresh();
  assert.deepEqual(reads, [null]);
  assert.equal(controller.state.summary, null);
  assert.equal(controller.state.ledger.items[0].balance_after_picos, "1000000");
});

test("next ledger pages reuse the server cursor and preserve stable ordering", async () => {
  const h = harness(); await ready(h); const first = h.controller.state.ledger;
  const next = h.controller.page(2); assert.equal(h.ledgers[1].cursor, first.next_cursor);
  h.ledgers[1].work.resolve(ledger(2)); await next;
  assert.equal(h.controller.state.page, 2); assert.deepEqual(h.controller.state.ledger.items.map((row) => row.id), ledger(2).items.map((row) => row.id));
  assert.equal(h.controller.state.navigationExtent, 101); assert.equal(h.summaries.length, 1);
});

test("returning to first page starts a new cutoff rather than reusing stale rows", async () => {
  const h = harness(); await ready(h); const next = h.controller.page(2); h.ledgers[1].work.resolve(ledger(2)); await next;
  const latest = h.controller.page(1); assert.equal(h.ledgers[2].cursor, null); assert.equal(h.controller.state.ledger, null);
  h.summaries[1].work.resolve(summary("2")); h.ledgers[2].work.resolve(ledger(3, false, 200)); await latest;
  assert.equal(h.controller.state.ledger.as_of_ms, 200); assert.equal(h.controller.state.highestPage, 1);
  assert.equal(h.controller.state.navigationExtent, 50);
});

test("refresh cannot reenter an active page read; explicit pause cancels it before a fresh series", async () => {
  const h = harness(); await ready(h); const old = h.controller.page(2), fresh = h.controller.refresh();
  await fresh;assert.equal(h.ledgers[1].signal.aborted,false);assert.equal(h.summaries.length,1);
  h.controller.pause();const latest=h.controller.refresh();
  assert.equal(h.ledgers[1].signal.aborted, true); h.summaries[1].work.resolve(summary("2")); h.ledgers[2].work.resolve(ledger(3, true, 200)); await latest;
  h.ledgers[1].work.resolve(ledger(2)); await old;
  assert.equal(h.controller.state.page, 1); assert.equal(h.controller.state.ledger.as_of_ms, 200);
});

test("an appended page with a different cutoff cannot mix into the current series", async () => {
  const h = harness(); await ready(h); const previous = h.controller.state.ledger;
  const next = h.controller.page(2); h.ledgers[1].work.resolve(ledger(2, true, 101)); await next;
  assert.equal(h.controller.state.ledger, previous); assert.equal(h.controller.state.ledgerFailed, true); assert.equal(h.controller.state.page, 1);
});

test("retry repeats the failed next-page request without resetting valid prior pages", async () => {
  const h = harness(); await ready(h); const next = h.controller.page(2); h.ledgers[1].work.reject(new Error("busy")); await next;
  assert.equal(h.controller.state.failedPage, 2);
  const retry = h.controller.retryPage(); assert.equal(h.ledgers[2].cursor, h.ledgers[1].cursor);
  h.ledgers[2].work.resolve(ledger(2)); await retry; assert.equal(h.controller.state.page, 2); assert.equal(h.controller.state.ledgerFailed, false);
});

test("explicit summary refresh preserves the historical audit series", async () => {
  const h = harness(); await ready(h); const next = h.controller.page(2); h.ledgers[1].work.resolve(ledger(2)); await next;
  const previous = h.controller.state.ledger, poll = h.controller.summary(); h.summaries[1].work.resolve(summary("-1")); await poll;
  assert.equal(h.ledgers.length, 2); assert.equal(h.controller.state.ledger, previous); assert.equal(h.controller.state.page, 2); assert.equal(h.controller.state.summary.balance_picos, "-1");
});

test("explicit latest-page refresh starts a fresh series and exposes newly posted rows", async () => {
  const h = harness(); await ready(h); const poll = h.controller.refresh();await h.controller.refresh();assert.equal(h.summaries.length,2);assert.equal(h.ledgers.length,2);h.summaries[1].work.resolve(summary("2")); h.ledgers[1].work.resolve(ledger(3, true, 200)); await poll;
  assert.equal(h.ledgers[1].cursor, null); assert.equal(h.controller.state.ledger.as_of_ms, 200);
});

test("a manual summary read during next-page loading preserves that cursor series", async () => {
  const h = harness(); await ready(h); const next = h.controller.page(2), poll = h.controller.summary();
  assert.equal(h.ledgers.length, 2); assert.equal(h.ledgers[1].signal.aborted, false);
  h.summaries[1].work.resolve(summary("2")); await poll; h.ledgers[1].work.resolve(ledger(2)); await next;
  assert.equal(h.controller.state.page, 2); assert.equal(h.controller.state.ledger.as_of_ms, 100);
});

test("historical revisit always queries its original cursor and keeps only current rows", async () => {
  const h = harness(); await ready(h);
  for (let number = 2; number <= 22; number++) { const work = h.controller.page(number); h.ledgers.at(-1).work.resolve(ledger(number)); await work; }
  const older = h.controller.page(2); assert.equal(h.ledgers.length, 23); assert.equal(h.ledgers.at(-1).cursor, ledger().next_cursor);
  h.ledgers.at(-1).work.resolve(ledger(2)); await older; assert.equal(h.controller.state.page, 2);
});

test("only known cursor pages can be requested and revisits query again", async () => {
  const h = harness(); await ready(h); await h.controller.page(99); await h.controller.page(-1); await h.controller.page(1.5); assert.equal(h.ledgers.length, 1);
  const second = h.controller.page(2); h.ledgers[1].work.resolve(ledger(2)); await second;
  const third = h.controller.page(3); h.ledgers[2].work.resolve(ledger(3, false)); await third;
  const revisit=h.controller.page(2);assert.equal(h.ledgers.length,4);h.ledgers[3].work.resolve(ledger(2));await revisit;assert.equal(h.controller.state.page,2);
  await h.controller.page(4); assert.equal(h.ledgers.length, 4);
});

test("partial summary failure leaves valid ledger data and can be retried independently", async () => {
  const h = harness(), request = h.controller.refresh(); h.summaries[0].work.reject(new Error("timeout")); h.ledgers[0].work.resolve(ledger()); await request;
  assert.equal(h.controller.state.summary, null); assert.equal(h.controller.state.summaryFailed, true); assert.ok(h.controller.state.ledger);
  const retry = h.controller.summary(); h.summaries[1].work.resolve(summary()); await retry; assert.equal(h.ledgers.length, 1);
});

test("account switches clear wallet, plan, all cursor pages and ignore old work", async () => {
  const h = harness(), request = h.controller.refresh(); h.generation(); h.controller.clear();
  assert.equal(h.summaries[0].signal.aborted, true); assert.equal(h.ledgers[0].signal.aborted, true);
  h.summaries[0].work.resolve({ ...summary("99"), plan: { mode: "TOP_UP_TO" } }); h.ledgers[0].work.resolve(ledger()); await request;
  assert.equal(h.controller.state.summary, null); assert.equal(h.controller.state.ledger, null); assert.equal(h.controller.state.navigationExtent, 0);
  await h.controller.page(2); assert.equal(h.ledgers.length, 1);
});

test("generation alone prevents a stale actor response from being accepted", async () => {
  const h = harness(), request = h.controller.refresh(); h.generation(); h.summaries[0].work.resolve(summary()); h.ledgers[0].work.resolve(ledger()); await request;
  assert.equal(h.controller.state.summary, null); assert.equal(h.controller.state.ledger, null);
});

test("verification and hidden-tab pauses abort current reads and prevent new requests", async () => {
  const h = harness(), request = h.controller.refresh(); h.block(true); h.controller.pause(); await h.controller.refresh();
  h.summaries[0].work.resolve(summary()); h.ledgers[0].work.resolve(ledger()); await request;
  assert.equal(h.ledgers.length, 1); assert.equal(h.controller.state.ledger, null);
  h.block(false); await ready(h); assert.ok(h.controller.state.summary);
});

test("request links retain only a valid opaque request ID and open the same locator", () => {
  const id = "00000000-0000-0000-0000-000000001001";
  assert.deepEqual(creditRecordQuery({ request_id: id }), { request_id: id });
  assert.equal(recordRequestIdFromQuery({ request_id: id, user_id: "9" }), id);
  assert.equal(recordRequestIdFromQuery({ request_id: [id] }), ""); assert.equal(creditRecordQuery({ request_id: "../other-user" }), null); assert.equal(creditRecordQuery({ request_id: null }), null);
});

test("record unavailability stays distinct from connection and gateway failures", () => {
  assert.equal(recordDetailUnavailable({ response: { status: 404 } }), true);
  assert.equal(recordDetailUnavailable({ response: { data: { code: 1424 } } }), true);
  assert.equal(recordDetailUnavailable({ response: { status: 503, data: { code: 1425 } } }), false);
  assert.equal(recordDetailUnavailable(new Error("raw upstream body")), false);
});

test("home balance changes are a scoped read-only dialog with no pricing or rule metadata", async () => {
  const root = new URL("../", import.meta.url), read = (path) => readFile(new URL(path, root), "utf8");
  const [page, service, records] = await Promise.all([read("src/pages/account-home/SelfBalanceChanges.vue"), read("src/services/selfCredit.ts"), read("src/pages/account-record/SelfRecordPage.vue")]);
  assert.doesNotMatch(service, /request\.(post|put|delete)|\/api\/admin/); assert.doesNotMatch(page, /<button|<select|<Input|manager_operation_id|plan_version_id|local_cycle_key/);
  assert.match(page, /onAccountScopeChange\(close\)/); assert.match(page, /generation: currentAccountGeneration/); assert.match(page, /<DialogContent/); assert.match(page, /balance_before_picos/); assert.match(page, /balance_after_picos/);
  assert.match(records, /recordRequestIdFromQuery\(route.query\)/); assert.match(records, /recordDetailUnavailable\(error\)/); assert.match(records, /SelfErrorNotice v-else-if="detailUnavailable" context="query" reason="NOT_FOUND"/);
});

test("closing a record locator leaves local filters intact while new range links update them", () => {
  assert.equal(recordRouteFiltersChanged({}, { request_id: "00000000-0000-0000-0000-000000001001" }), false);
  assert.equal(recordRouteFiltersChanged({ api_key_id: "7", model_label: "new label" }, { api_key_id: "7", model_label: "old label" }), false);
  assert.equal(recordRouteFiltersChanged({ received_at_from: "2001", received_at_to: "3000" }, { received_at_from: "1001", received_at_to: "3000" }), true);
});
