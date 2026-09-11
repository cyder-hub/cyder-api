import { request } from "./http";
import { buildFilteredQueryString } from "./query";
import type {
  CancelRateCardVersionPayload,
  CardRevisionPayload,
  CreateRateCardPayload,
  CreateRateCardWithVersionPayload,
  CreateRateCardVersionPayload,
  DeleteRateCardResult,
  PreviewRateCardRequest,
  PricingPreviewResult,
  RateCardDetail,
  RateCardListPage,
  RateCardListQuery,
  UpdateRateCardPayload,
} from "./types";

const RATE_CARD_BASE = "/ai/manager/api/rate-card";

export function buildRateCardListQuery(query: RateCardListQuery = {}): string {
  return buildFilteredQueryString(query);
}

export function getRateCardList(
  query: RateCardListQuery = {},
  signal?: AbortSignal,
): Promise<RateCardListPage> {
  const queryString = buildRateCardListQuery(query);
  const url = queryString
    ? `${RATE_CARD_BASE}/list?${queryString}`
    : `${RATE_CARD_BASE}/list`;
  return request.get(url, { signal });
}

export function createRateCard(payload: CreateRateCardPayload): Promise<RateCardDetail> {
  return request.post(RATE_CARD_BASE, payload);
}

export function createRateCardWithVersion(
  payload: CreateRateCardWithVersionPayload,
): Promise<RateCardDetail> {
  return request.post(`${RATE_CARD_BASE}/with-version`, payload);
}

export function getRateCard(id: number, signal?: AbortSignal): Promise<RateCardDetail> {
  return request.get(`${RATE_CARD_BASE}/${id}`, { signal });
}

export function updateRateCard(
  id: number,
  payload: UpdateRateCardPayload,
): Promise<RateCardDetail> {
  return request.put(`${RATE_CARD_BASE}/${id}`, payload);
}

export function deleteRateCard(
  id: number,
  payload: CardRevisionPayload,
): Promise<DeleteRateCardResult> {
  return request.delete(`${RATE_CARD_BASE}/${id}`, { data: payload });
}

export function archiveRateCard(
  id: number,
  payload: CardRevisionPayload,
): Promise<RateCardDetail> {
  return request.post(`${RATE_CARD_BASE}/${id}/archive`, payload);
}

export function createRateCardVersion(
  id: number,
  payload: CreateRateCardVersionPayload,
): Promise<RateCardDetail> {
  return request.post(`${RATE_CARD_BASE}/${id}/version`, payload);
}

export function cancelRateCardVersion(
  id: number,
  versionId: number,
  payload: CancelRateCardVersionPayload,
): Promise<RateCardDetail> {
  return request.post(`${RATE_CARD_BASE}/${id}/version/${versionId}/cancel`, payload);
}

export function previewRateCard(
  payload: PreviewRateCardRequest,
  signal?: AbortSignal,
): Promise<PricingPreviewResult> {
  return request.post(`${RATE_CARD_BASE}/preview`, payload, { signal });
}
