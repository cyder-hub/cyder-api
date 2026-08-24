import { request } from "./http";
import { buildFilteredQueryString } from "./query";
import type {
  CreatePromotionPayload,
  EffectivePromotion,
  EffectivePromotionQuery,
  PromotionDetail,
  PromotionListPage,
  PromotionListQuery,
  PromotionRevisionPayload,
  UpdatePromotionPayload,
} from "./types";

const PROMOTION_BASE = "/ai/manager/api/promotion";

export function buildPromotionListQuery(query: PromotionListQuery = {}): string {
  return buildFilteredQueryString(query);
}

export function getPromotionList(
  query: PromotionListQuery = {},
  signal?: AbortSignal,
): Promise<PromotionListPage> {
  const queryString = buildPromotionListQuery(query);
  const url = queryString
    ? `${PROMOTION_BASE}/list?${queryString}`
    : `${PROMOTION_BASE}/list`;
  return request.get(url, { signal });
}

export function createPromotion(
  payload: CreatePromotionPayload,
): Promise<PromotionDetail> {
  return request.post(PROMOTION_BASE, payload);
}

export function getPromotion(
  id: number,
  signal?: AbortSignal,
): Promise<PromotionDetail> {
  return request.get(`${PROMOTION_BASE}/${id}`, { signal });
}

export function updatePromotion(
  id: number,
  payload: UpdatePromotionPayload,
): Promise<PromotionDetail> {
  return request.put(`${PROMOTION_BASE}/${id}`, payload);
}

export function cancelPromotion(
  id: number,
  payload: PromotionRevisionPayload,
): Promise<PromotionDetail> {
  return request.post(`${PROMOTION_BASE}/${id}/cancel`, payload);
}

export function terminatePromotion(
  id: number,
  payload: PromotionRevisionPayload,
): Promise<PromotionDetail> {
  return request.post(`${PROMOTION_BASE}/${id}/terminate`, payload);
}

export function previewEffectivePromotion(
  query: EffectivePromotionQuery,
  signal?: AbortSignal,
): Promise<EffectivePromotion> {
  const queryString = buildFilteredQueryString(query);
  return request.get(`${PROMOTION_BASE}/effective?${queryString}`, { signal });
}
