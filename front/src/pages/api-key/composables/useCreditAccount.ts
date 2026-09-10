import { ref } from "vue";

import * as creditService from "@/services/creditAccounts";
import type {
  AccountCurrency,
  CreditAccountDetail,
  CreditAdjustmentPayload,
  CreditReplenishmentPlanPayload,
  CreditTransaction,
} from "@/services/types";
import { normalizeError } from "@/utils/error";
import { isCreditRevisionConflict } from "./creditAccountState";

export function useCreditAccount() {
  const account = ref<CreditAccountDetail | null>(null);
  const accountLoading = ref(false);
  const accountError = ref("");
  const transactions = ref<CreditTransaction[]>([]);
  const transactionsLoading = ref(false);
  const transactionsError = ref("");
  const nextCursor = ref<{ createdAt: number; id: number } | null>(null);
  let generation = 0;

  async function loadAccount(accountId: number) {
    const current = ++generation;
    accountLoading.value = true;
    accountError.value = "";
    try {
      const result = await creditService.getCreditAccount(accountId);
      if (current === generation) account.value = result;
      return result;
    } catch (error: unknown) {
      if (current === generation) {
        account.value = null;
        accountError.value = normalizeError(error).message;
      }
      throw error;
    } finally {
      if (current === generation) accountLoading.value = false;
    }
  }

  async function loadTransactions(accountId: number, append = false) {
    if (transactionsLoading.value) return;
    transactionsLoading.value = true;
    transactionsError.value = "";
    try {
      const page = await creditService.getCreditTransactions(
        accountId,
        append ? nextCursor.value : null,
      );
      transactions.value = append
        ? [...transactions.value, ...page.items]
        : page.items;
      nextCursor.value =
        page.next_cursor_created_at !== null && page.next_cursor_id !== null
          ? {
              createdAt: page.next_cursor_created_at,
              id: page.next_cursor_id,
            }
          : null;
    } catch (error: unknown) {
      transactionsError.value = normalizeError(error).message;
      throw error;
    } finally {
      transactionsLoading.value = false;
    }
  }

  async function load(accountId: number) {
    transactions.value = [];
    nextCursor.value = null;
    await Promise.allSettled([
      loadAccount(accountId),
      loadTransactions(accountId),
    ]);
  }

  async function reconcileAfterMutation(accountId: number) {
    await Promise.all([loadAccount(accountId), loadTransactions(accountId)]);
  }

  async function runMutation<T>(
    accountId: number,
    mutation: () => Promise<T>,
  ): Promise<T> {
    try {
      const result = await mutation();
      if (result && typeof result === "object" && "api_key_id" in result) {
        account.value = result as unknown as CreditAccountDetail;
      }
      await reconcileAfterMutation(accountId);
      return result;
    } catch (error: unknown) {
      if (isCreditRevisionConflict(error)) {
        await loadAccount(accountId).catch(() => undefined);
      }
      throw error;
    }
  }

  async function adjust(accountId: number, payload: CreditAdjustmentPayload) {
    return runMutation(accountId, () =>
      creditService.adjustCreditAccount(accountId, payload),
    );
  }

  async function changeCurrency(
    accountId: number,
    expectedRevision: number,
    currency: AccountCurrency,
  ) {
    return runMutation(accountId, () =>
      creditService.changeCreditAccountCurrency(
        accountId,
        expectedRevision,
        currency,
      ),
    );
  }

  async function replacePlan(
    accountId: number,
    payload: CreditReplenishmentPlanPayload,
  ) {
    return runMutation(accountId, () =>
      creditService.replaceCreditReplenishmentPlan(accountId, payload),
    );
  }

  async function disablePlan(accountId: number, expectedRevision: number) {
    return runMutation(accountId, () =>
      creditService.disableCreditReplenishmentPlan(
        accountId,
        expectedRevision,
      ),
    );
  }

  function reset() {
    generation += 1;
    account.value = null;
    accountLoading.value = false;
    accountError.value = "";
    transactions.value = [];
    transactionsLoading.value = false;
    transactionsError.value = "";
    nextCursor.value = null;
  }

  return {
    account,
    accountLoading,
    accountError,
    transactions,
    transactionsLoading,
    transactionsError,
    nextCursor,
    load,
    loadAccount,
    loadTransactions,
    adjust,
    changeCurrency,
    replacePlan,
    disablePlan,
    reset,
  };
}
