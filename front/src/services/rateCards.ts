import { request } from "./http";
import { buildFilteredQueryString } from "./query";
import type {
  CancelRateCardVersionPayload,
  CreateRateCardPayload,
  CreateRateCardVersionPayload,
  RateCardDetail,
  RateCardListPage,
  RateCardListQuery,
  LegacyScheduleCheck,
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

export function createRateCard(
  payload: CreateRateCardPayload,
): Promise<RateCardDetail> {
  return request.post(RATE_CARD_BASE, payload);
}

export function getRateCard(
  id: number,
  signal?: AbortSignal,
): Promise<RateCardDetail> {
  return request.get(`${RATE_CARD_BASE}/${id}`, { signal });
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
  return request.post(
    `${RATE_CARD_BASE}/${id}/version/${versionId}/cancel`,
    payload,
  );
}

export function getLegacyScheduleCheck(signal?: AbortSignal): Promise<LegacyScheduleCheck> {
  return request.get(`${RATE_CARD_BASE}/legacy-schedule-check`, { signal });
}
