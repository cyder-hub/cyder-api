import { request } from "./http";
import type {
  AccountCurrency,
  CreditAccountDetail,
  CreditAdjustmentPayload,
  CreditAdjustmentResult,
  CreditConsumptionQueryRequest,
  CreditConsumptionQueryResponse,
  CreditReplenishmentPlanPayload,
  CreditTransactionPage,
} from "./types";

export function queryCreditAccountConsumption(
  payload: CreditConsumptionQueryRequest,
  signal?: AbortSignal,
): Promise<CreditConsumptionQueryResponse> {
  return request.post("/ai/manager/api/credit-accounts/consumption/query", payload, {
    signal,
  });
}

export function getCreditAccount(id: number): Promise<CreditAccountDetail> {
  return request.get(`/ai/manager/api/credit-accounts/${id}`);
}

export function getCreditTransactions(
  id: number,
  cursor: { createdAt: number; id: number } | null = null,
  limit = 50,
): Promise<CreditTransactionPage> {
  return request.get(`/ai/manager/api/credit-accounts/${id}/transactions`, {
    params: {
      ...(cursor
        ? { cursor_created_at: cursor.createdAt, cursor_id: cursor.id }
        : {}),
      limit,
    },
  });
}

export function adjustCreditAccount(
  id: number,
  payload: CreditAdjustmentPayload,
): Promise<CreditAdjustmentResult> {
  return request.post(
    `/ai/manager/api/credit-accounts/${id}/adjustments`,
    payload,
  );
}

export function changeCreditAccountCurrency(
  id: number,
  expectedRevision: number,
  currencyCode: AccountCurrency,
): Promise<CreditAccountDetail> {
  return request.put(`/ai/manager/api/credit-accounts/${id}/currency`, {
    expected_revision: expectedRevision,
    currency_code: currencyCode,
  });
}

export function replaceCreditReplenishmentPlan(
  id: number,
  payload: CreditReplenishmentPlanPayload,
): Promise<CreditAccountDetail> {
  return request.put(
    `/ai/manager/api/credit-accounts/${id}/replenishment-plan`,
    payload,
  );
}

export function disableCreditReplenishmentPlan(
  id: number,
  expectedRevision: number,
): Promise<CreditAccountDetail> {
  return request.delete(
    `/ai/manager/api/credit-accounts/${id}/replenishment-plan`,
    { data: { expected_revision: expectedRevision } },
  );
}
