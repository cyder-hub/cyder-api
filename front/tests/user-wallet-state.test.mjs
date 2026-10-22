import { isNegativePicoAmountString } from "../src/utils/exactAmounts.ts";
import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import {
  buildCreditAdjustmentPayload, buildCreditPlanPayload,
  formatCreditAmount, newCreditOperationId, parseCreditMoneyInput, planDraftFromPlan,
} from "../src/composables/creditAccountState.ts";

const read = (path) => readFile(new URL(path, import.meta.url), "utf8");

test("shared User wallet amounts are exact and distinguish zero", () => {
  assert.equal(parseCreditMoneyInput("1.000001"), 1_000_001);
  assert.equal(parseCreditMoneyInput("0", { allowZero: true }), 0);
  assert.throws(() => parseCreditMoneyInput("0"), /MUST_BE_POSITIVE/);
  assert.throws(() => parseCreditMoneyInput("1.0000001"), /FORMAT/);
  assert.equal(formatCreditAmount(-1_500_001, "USD"), "USD -1.500001");
  assert.equal(formatCreditAmount(0, "CNY", true), "CNY <0.000001");
});

test("User replenishment payload uses mode-specific amounts", () => {
  assert.deepEqual(buildCreditPlanPayload({ mode: "FIXED_GRANT", interval: "MONTHLY", grantAmount: "10", capAmount: "25.5", targetAmount: "" }), {
    mode: "FIXED_GRANT", interval: "MONTHLY", grant_amount_micros: 10_000_000, cap_amount_micros: 25_500_000, target_amount_micros: null,
  });
  assert.deepEqual(buildCreditPlanPayload({ mode: "TOP_UP_TO", interval: "DAILY", grantAmount: "", capAmount: "", targetAmount: "12.25" }), {
    mode: "TOP_UP_TO", interval: "DAILY", grant_amount_micros: null, cap_amount_micros: null, target_amount_micros: 12_250_000,
  });
});

test("wallet adjustment keeps the same intent ID for a retry", () => {
  const operationId = newCreditOperationId();
  const input = { operationId, operation: "DEDUCT", amount: "2.75", reason: " operator correction " };
  const first = buildCreditAdjustmentPayload(input);
  assert.deepEqual(buildCreditAdjustmentPayload(input), first);
  assert.equal(first.amount_micros, 2_750_000);
  assert.equal(first.reason, "operator correction");
  assert.equal(buildCreditAdjustmentPayload({ operationId, operation: "SET_TO", amount: "0", reason: "reset" }).amount_micros, 0);
});

test("User wallet page owns adjustments and plan writes", async () => {
  const [service, page, types] = await Promise.all([
    read("../src/services/users.ts"), read("../src/pages/user/UserDetailPage.vue"), read("../src/services/types/users.ts"),
  ]);
  assert.match(service, /\/wallet\/adjustments/);
  assert.match(service, /\/plan\/disable/);
  assert.match(page, /operationId\.value = newCreditOperationId\(\)/);
  assert.match(page, /buildCreditAdjustmentPayload/);
  assert.match(page, /buildCreditPlanPayload/);
  assert.match(types, /wallet: UserWallet/);
  assert.doesNotMatch(types, /api_key_id: number;\s*credit_account_id/);
});

test("English and Chinese User copy covers zero, negative balance, and plan state", async () => {
  for (const locale of ["en", "zh"]) {
    const messages = JSON.parse(await read(`../src/i18n/locales/${locale}/messages.json`));
    for (const key of ["blankUnlimited", "negativeBalance", "planDisabled", "walletUpdated", "secretOneTime"]) assert.ok(messages.userPage[key]);
  }
});

test("native plan reads preserve picos and safe input boundaries", () => {
  assert.equal(parseCreditMoneyInput("9223372.036854"), 9_223_372_036_854);
  assert.throws(() => parseCreditMoneyInput("9223372.036855"), /TOO_LARGE/);
  const plan = { mode: "FIXED_GRANT", interval: "DAILY", amount_picos: "9007199254740993", cap_amount_picos: null };
  assert.deepEqual(planDraftFromPlan(plan), { mode: "FIXED_GRANT", interval: "DAILY", grantAmount: "9007.199254740993", capAmount: "", targetAmount: "" });
  assert.deepEqual(planDraftFromPlan({ ...plan, mode: "TOP_UP_TO", amount_picos: "1" }), { mode: "TOP_UP_TO", interval: "DAILY", grantAmount: "", capAmount: "", targetAmount: "0.000000000001" });
});

test("wallet sign derives from exact picos without server flags",()=>{
  assert.equal(isNegativePicoAmountString("-9007199254740993"),true);
  assert.equal(isNegativePicoAmountString("9007199254740993"),false);
  assert.equal(isNegativePicoAmountString("0"),false);
  assert.equal(isNegativePicoAmountString("-0"),false);
  assert.equal(isNegativePicoAmountString("malformed"),false);
});
