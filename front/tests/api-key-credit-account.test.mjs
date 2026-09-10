import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  MAX_MANAGER_AMOUNT_MICROS,
  buildCreditAdjustmentPayload,
  buildCreditPlanPayload,
  formatCreditAmount,
  newCreditOperationId,
  parseCreditMoneyInput,
} from "../src/pages/api-key/composables/creditAccountState.ts";

const ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");

test("credit money parsing is exact, bounded, and never float-based", () => {
  assert.equal(parseCreditMoneyInput("1.000001"), 1_000_001);
  assert.equal(parseCreditMoneyInput("9223372.036854"), MAX_MANAGER_AMOUNT_MICROS);
  assert.equal(parseCreditMoneyInput("0", { allowZero: true }), 0);
  assert.throws(() => parseCreditMoneyInput("0"), /MUST_BE_POSITIVE/);
  assert.throws(() => parseCreditMoneyInput("1.0000001"), /FORMAT/);
  assert.throws(() => parseCreditMoneyInput("1e2"), /FORMAT/);
  assert.throws(() => parseCreditMoneyInput("-1"), /FORMAT/);
  assert.throws(() => parseCreditMoneyInput("9223372.036855"), /TOO_LARGE/);
  assert.equal(formatCreditAmount(-1_500_001, "USD"), "USD -1.500001");
  assert.equal(formatCreditAmount(0, "CNY", true), "CNY <0.000001");
});

test("plan payloads enforce mode-specific exact amounts", () => {
  assert.deepEqual(
    buildCreditPlanPayload({
      mode: "FIXED_GRANT",
      interval: "MONTHLY",
      grantAmount: "10",
      capAmount: "25.5",
      targetAmount: "999",
    }),
    {
      mode: "FIXED_GRANT",
      interval: "MONTHLY",
      grant_amount_micros: 10_000_000,
      cap_amount_micros: 25_500_000,
      target_amount_micros: null,
    },
  );
  assert.deepEqual(
    buildCreditPlanPayload({
      mode: "TOP_UP_TO",
      interval: "DAILY",
      grantAmount: "999",
      capAmount: "999",
      targetAmount: "12.25",
    }),
    {
      mode: "TOP_UP_TO",
      interval: "DAILY",
      grant_amount_micros: null,
      cap_amount_micros: null,
      target_amount_micros: 12_250_000,
    },
  );
  assert.throws(
    () =>
      buildCreditPlanPayload({
        mode: "FIXED_GRANT",
        interval: "WEEKLY",
        grantAmount: "20",
        capAmount: "10",
        targetAmount: "",
      }),
    /CAP_BELOW_GRANT/,
  );
});

test("adjustment intent IDs are UUIDs and remain caller-owned across a retry", () => {
  const operationId = newCreditOperationId();
  const first = buildCreditAdjustmentPayload({
    operationId,
    operation: "DEDUCT",
    amount: "2.75",
    reason: " operator correction ",
  });
  const retry = buildCreditAdjustmentPayload({
    operationId,
    operation: "DEDUCT",
    amount: "2.75",
    reason: " operator correction ",
  });
  assert.match(operationId, /^[0-9a-f-]{36}$/i);
  assert.equal(first.operation_id, operationId);
  assert.deepEqual(retry, first);
  assert.equal(first.amount_micros, 2_750_000);
  assert.equal(first.reason, "operator correction");
  assert.equal(
    buildCreditAdjustmentPayload({
      operationId,
      operation: "SET_TO",
      amount: "0",
      reason: "stop metered traffic",
    }).amount_micros,
    0,
  );
  assert.throws(
    () =>
      buildCreditAdjustmentPayload({
        operationId: operationId.toUpperCase(),
        operation: "ADD",
        amount: "1",
        reason: "bad ID",
      }),
    /OPERATION_ID_INVALID/,
  );
  assert.throws(
    () =>
      buildCreditAdjustmentPayload({
        operationId,
        operation: "ADD",
        amount: "1",
        reason: "界".repeat(501),
      }),
    /REASON_TOO_LONG/,
  );
});

test("API key credit UI uses server contracts, keyset pagination, conflict reload, and exact Record cost links", async () => {
  const [service, edit, adjustment, state, panel, types] = await Promise.all([
    readSource("src/services/creditAccounts.ts"),
    readSource("src/pages/api-key/composables/useApiKeyGovernance.ts"),
    readSource("src/pages/api-key/components/CreditAdjustmentDialog.vue"),
    readSource("src/pages/api-key/composables/useCreditAccount.ts"),
    readSource("src/pages/api-key/components/ApiKeyCreditPanel.vue"),
    readSource("src/services/types/creditAccounts.ts"),
  ]);

  assert.match(service, /cursor_created_at/);
  assert.match(service, /cursor_id/);
  assert.match(service, /expected_revision/);
  assert.match(edit, /credit_account:/);
  assert.match(edit, /opening_balance_micros: parseCreditMoneyInput/);
  assert.match(adjustment, /form\.operationId = newCreditOperationId\(\)/);
  assert.match(adjustment, /submittedFingerprint !== fingerprint/);
  assert.match(adjustment, /props\.intentResetToken/);
  assert.match(state, /isCreditRevisionConflict\(error\)/);
  assert.match(state, /await loadAccount\(accountId\)/);
  assert.match(panel, /lastAdjustment\.receipt\.balance_revision/);
  assert.match(panel, /lastAdjustment\.receipt\.applied_delta_micros/);
  assert.match(panel, /account\.balance_revision/);
  assert.match(panel, /buildRecordCostLocation\(transaction\.request_id\)/);
  assert.match(panel, /replenishment_timezone/);
  assert.match(panel, /transactions\.loadMore/);
  assert.doesNotMatch(panel, /rerate|re-rate/i);
  assert.match(types, /balance_revision: number/);
  assert.match(types, /version_id: number/);
  assert.match(types, /version_no: number/);
  assert.match(types, /schema_version: number/);
  assert.match(types, /manager_operation_id: string \| null/);
  assert.match(types, /receipt: CreditAdjustmentReceipt/);

  const accountRepository = await readSource(
    "../crates/database/src/credit_account/account.rs",
  );
  assert.match(accountRepository, /credit_adjustment_receipt::dsl::reason/);
  assert.match(accountRepository, /eq_any\(&operation_ids\)/);
  assert.doesNotMatch(accountRepository, /credit_transaction::dsl::reason/);
});

test("English and Chinese copy covers zero, negative, plans, and transactions", async () => {
  const [english, chinese] = await Promise.all([
    readSource("src/i18n/locales/en/messages.json").then(JSON.parse),
    readSource("src/i18n/locales/zh/messages.json").then(JSON.parse),
  ]);
  for (const messages of [english, chinese]) {
    assert.ok(messages.creditAccount.zeroBalanceWarning);
    assert.ok(messages.creditAccount.negativeWarning);
    assert.ok(messages.creditAccount.plan.timezoneDescription);
    assert.ok(messages.creditAccount.transactions.viewRecordCost);
    assert.deepEqual(Object.keys(messages.creditAccount.adjust.operations).sort(), [
      "ADD",
      "DEDUCT",
      "SET_TO",
    ]);
  }
});
