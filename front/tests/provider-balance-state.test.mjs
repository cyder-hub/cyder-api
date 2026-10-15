import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import { createPinia, setActivePinia } from "pinia";

import { useAuthStore } from "../src/store/authStore.ts";
import { useProviderBalanceStore } from "../src/store/providerBalanceStore.ts";
import { useProviderStore } from "../src/store/providerStore.ts";

const ROOT = new URL("../", import.meta.url);

function deferred() {
  let resolve;
  let reject;
  const promise = new Promise((resolvePromise, rejectPromise) => {
    resolve = resolvePromise;
    reject = rejectPromise;
  });
  return { promise, resolve, reject };
}

function balanceItem(providerId, balance, status = "SUCCESS") {
  const successful = balance === null ? 0 : 1;
  return {
    provider_id: providerId,
    provider_revision: 4,
    currency: "USD",
    status,
    balance,
    success_count: successful,
    failure_count: status === "SUCCESS" ? 0 : 1,
    keys: [],
    error: status === "FAILED"
      ? { code: "AUTH_FAILED", message: "must not be rendered", http_status: 401 }
      : null,
  };
}

function batch(items, startedAt = 100, completedAt = 200) {
  return {
    started_at: startedAt,
    completed_at: completedAt,
    items,
  };
}

test("all consumers share one in-flight batch and exact zero survives", async () => {
  setActivePinia(createPinia());
  const store = useProviderBalanceStore();
  const pending = deferred();
  let calls = 0;
  const loader = () => {
    calls += 1;
    return pending.promise;
  };

  const first = store.queryBalances(loader);
  const second = store.queryBalances(loader);
  assert.equal(calls, 1);
  assert.equal(store.loading, true);

  pending.resolve(batch([balanceItem(7, "0")]));
  await Promise.all([first, second]);
  assert.equal(store.loading, false);
  assert.equal(store.itemsByProviderId[7].balance, "0");
  assert.equal(store.batchCompletedAt, 200);
  store.$dispose();
});

test("refresh failure preserves the previous snapshot and success fully replaces it", async () => {
  setActivePinia(createPinia());
  const store = useProviderBalanceStore();

  await store.queryBalances(async () =>
    batch([balanceItem(1, "12.3400"), balanceItem(2, "4")], 10, 20),
  );
  const previous = store.itemsByProviderId;
  const pending = deferred();
  const refresh = store.queryBalances(() => pending.promise);
  assert.equal(store.loading, true);
  assert.equal(store.itemsByProviderId[1].balance, "12.3400");
  pending.reject(new Error("network body must not replace the snapshot"));
  await refresh;
  assert.equal(store.itemsByProviderId, previous);
  assert.equal(store.batchStartedAt, 10);
  assert.equal(store.batchCompletedAt, 20);
  assert.match(store.error, /network body/);

  await store.queryBalances(async () =>
    batch([balanceItem(2, "-1.25", "PARTIAL")], 30, 40),
  );
  assert.deepEqual(Object.keys(store.itemsByProviderId), ["2"]);
  assert.equal(store.itemsByProviderId[2].balance, "-1.25");
  assert.equal(store.batchCompletedAt, 40);
  assert.equal(store.error, null);
  store.$dispose();
});

test("Provider invalidation removes cached data and rejects stale items from a late batch", async () => {
  setActivePinia(createPinia());
  const store = useProviderBalanceStore();
  await store.queryBalances(async () =>
    batch([balanceItem(1, "5"), balanceItem(2, "6")]),
  );

  const pending = deferred();
  const refresh = store.queryBalances(() => pending.promise);
  store.invalidateProvider(1);
  assert.equal(store.itemsByProviderId[1], undefined);
  assert.equal(store.itemsByProviderId[2].balance, "6");

  pending.resolve(batch([balanceItem(1, "50"), balanceItem(2, "60")], 300, 400));
  await refresh;
  assert.equal(store.itemsByProviderId[1], undefined);
  assert.equal(store.itemsByProviderId[2].balance, "60");
  store.$dispose();
});

test("Provider configuration notifications invalidate only the changed Provider", async () => {
  setActivePinia(createPinia());
  const providerStore = useProviderStore();
  const balanceStore = useProviderBalanceStore();
  await balanceStore.queryBalances(async () =>
    batch([balanceItem(1, "5"), balanceItem(2, "6")]),
  );

  providerStore.notifyBalanceConfigurationChanged(2);
  assert.equal(balanceStore.itemsByProviderId[1].balance, "5");
  assert.equal(balanceStore.itemsByProviderId[2], undefined);
  balanceStore.$dispose();
});

test("logout aborts the request, clears memory, and blocks late response refill", async () => {
  setActivePinia(createPinia());
  const authStore = useAuthStore();
  const store = useProviderBalanceStore();
  await store.queryBalances(async () => batch([balanceItem(1, "5")]));

  const pending = deferred();
  let capturedSignal;
  const refresh = store.queryBalances((signal) => {
    capturedSignal = signal;
    return pending.promise;
  });
  authStore.setAnonymous();
  assert.equal(capturedSignal.aborted, true);
  assert.equal(store.loading, false);
  assert.deepEqual(store.itemsByProviderId, {});
  assert.equal(store.batchCompletedAt, null);

  pending.resolve(batch([balanceItem(1, "999")], 500, 600));
  await refresh;
  assert.deepEqual(store.itemsByProviderId, {});
  assert.equal(store.batchCompletedAt, null);
  store.$dispose();
});

test("Pinia navigation reuses the session snapshot while a fresh app starts empty", async () => {
  const firstPinia = createPinia();
  setActivePinia(firstPinia);
  const first = useProviderBalanceStore();
  await first.queryBalances(async () => batch([balanceItem(9, "8.75")]));
  assert.equal(useProviderBalanceStore().itemsByProviderId[9].balance, "8.75");

  setActivePinia(createPinia());
  const afterRefresh = useProviderBalanceStore();
  assert.deepEqual(afterRefresh.itemsByProviderId, {});
  afterRefresh.$dispose();
  first.$dispose();
});

test("balance UI is responsive, accessible, string-exact, and maps every safe error", async () => {
  const [cell, details, page, table, cards, service, credentials, baseForm, en, zh] =
    await Promise.all([
      readFile(new URL("src/pages/provider/components/ProviderBalanceCell.vue", ROOT), "utf8"),
      readFile(new URL("src/pages/provider/components/ProviderBalanceDetails.vue", ROOT), "utf8"),
      readFile(new URL("src/pages/provider/ProviderPage.vue", ROOT), "utf8"),
      readFile(new URL("src/pages/provider/components/ProviderTable.vue", ROOT), "utf8"),
      readFile(new URL("src/pages/provider/components/ProviderCards.vue", ROOT), "utf8"),
      readFile(new URL("src/services/providers.ts", ROOT), "utf8"),
      readFile(new URL("src/pages/provider-edit/components/ProviderCredentialList.vue", ROOT), "utf8"),
      readFile(new URL("src/pages/provider-edit/components/ProviderBaseInfoForm.vue", ROOT), "utf8"),
      readFile(new URL("src/i18n/locales/en/messages.json", ROOT), "utf8"),
      readFile(new URL("src/i18n/locales/zh/messages.json", ROOT), "utf8"),
    ]);

  assert.match(cell, /CircleCheck/);
  assert.match(cell, /TriangleAlert/);
  assert.match(cell, /CircleX/);
  assert.match(cell, /:aria-label="buttonLabel"/);
  assert.match(cell, /amountLabel \|\| statusLabel/);
  assert.match(cell, /provider\.balance_query_available && result/);
  assert.doesNotMatch(`${cell}\n${details}`, /parseFloat|parseInt|Number\(|\.toFixed\(|\.reduce\(/);

  assert.match(details, /DialogTitle/);
  assert.match(details, /ScrollArea/);
  assert.match(details, /md:hidden/);
  assert.match(details, /hidden min-w-\[58rem\] md:block/);
  assert.match(details, /key\.key_mask/);
  assert.doesNotMatch(details, /key_prefix|key_last4/);
  assert.doesNotMatch(details, /error\.message|item\.error\.message|key\.error\.message/);
  assert.match(page, /queryBalances/);
  assert.match(page, /aria-live="polite"/);
  assert.match(table, /ProviderBalanceCell/);
  assert.match(cards, /ProviderBalanceCell/);
  assert.match(credentials, /invalidateProviderBalance/);
  assert.match(baseForm, /notifyBalanceConfigurationChanged/);

  const queryFunction = service.slice(
    service.indexOf("export function queryProviderBalances"),
    service.indexOf("export function bootstrapProvider"),
  );
  assert.match(queryFunction, /provider\/balances\/query/);
  assert.match(queryFunction, /\{\}/);
  assert.match(queryFunction, /signal/);
  assert.doesNotMatch(queryFunction, /timeout|setTimeout/);

  const enBalance = JSON.parse(en).providerPage.balance;
  const zhBalance = JSON.parse(zh).providerPage.balance;
  const errorCodes = [
    "CREDENTIAL_UNAVAILABLE",
    "PROXY_NOT_CONFIGURED",
    "AUTH_FAILED",
    "TIMEOUT",
    "CONNECT_ERROR",
    "UPSTREAM_HTTP_ERROR",
    "RESPONSE_TOO_LARGE",
    "UNSUPPORTED_ENCODING",
    "INVALID_JSON",
    "INVALID_RESPONSE",
    "UPSTREAM_BUSINESS_ERROR",
    "CANCELLED",
    "INTERNAL_ERROR",
    "SUM_OVERFLOW",
  ];
  assert.deepEqual(Object.keys(enBalance.errors).sort(), errorCodes.sort());
  assert.deepEqual(Object.keys(zhBalance.errors).sort(), errorCodes.sort());
  assert.deepEqual(Object.keys(enBalance.status).sort(), ["FAILED", "PARTIAL", "SUCCESS"]);
  assert.deepEqual(Object.keys(zhBalance.status).sort(), ["FAILED", "PARTIAL", "SUCCESS"]);
});
