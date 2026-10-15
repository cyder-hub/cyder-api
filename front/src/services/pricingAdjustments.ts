import { request } from "./http";
import { buildFilteredQueryString } from "./query";
import type {
  CreatePricingAdjustmentPayload,
  PricingAdjustmentDetail,
  PricingAdjustmentListPage,
  PricingAdjustmentListQuery,
} from "./types";

const PRICING_ADJUSTMENT_BASE = "/api/admin/pricing-adjustment";

export function getPricingAdjustmentList(
  query: PricingAdjustmentListQuery = {},
  signal?: AbortSignal,
): Promise<PricingAdjustmentListPage> {
  const queryString = buildFilteredQueryString(query);
  const url = queryString
    ? `${PRICING_ADJUSTMENT_BASE}/list?${queryString}`
    : `${PRICING_ADJUSTMENT_BASE}/list`;
  return request.get(url, { signal });
}

export function createPricingAdjustment(
  payload: CreatePricingAdjustmentPayload,
): Promise<PricingAdjustmentDetail> {
  return request.post(PRICING_ADJUSTMENT_BASE, payload);
}

export function stopPricingAdjustment(
  id: number,
): Promise<PricingAdjustmentDetail> {
  return request.post(`${PRICING_ADJUSTMENT_BASE}/${id}/stop`, {});
}

export function deletePricingAdjustment(id: number): Promise<void> {
  return request.delete(`${PRICING_ADJUSTMENT_BASE}/${id}`);
}
