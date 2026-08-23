import { request } from "./http";
import { buildFilteredQueryString } from "./query";
import type {
  CardRevisionPayload,
  CopyRateCardPayload,
  CreateDraftPayload,
  CreateRateCardPayload,
  DeleteRateCardResult,
  DraftRevisionPayload,
  PreviewRateCardRequest,
  PricingPreviewResult,
  RateCardDetail,
  RateCardListPage,
  RateCardListQuery,
  ReplaceDraftPayload,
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

export function restoreRateCard(
  id: number,
  payload: CardRevisionPayload,
): Promise<RateCardDetail> {
  return request.post(`${RATE_CARD_BASE}/${id}/restore`, payload);
}

export function createRateCardDraft(
  id: number,
  payload: CreateDraftPayload,
): Promise<RateCardDetail> {
  return request.post(`${RATE_CARD_BASE}/${id}/draft/from-version`, payload);
}

export function replaceRateCardDraft(
  id: number,
  payload: ReplaceDraftPayload,
): Promise<RateCardDetail> {
  return request.put(`${RATE_CARD_BASE}/${id}/draft`, payload);
}

export function discardRateCardDraft(
  id: number,
  payload: DraftRevisionPayload,
): Promise<RateCardDetail> {
  return request.delete(`${RATE_CARD_BASE}/${id}/draft`, { data: payload });
}

export function publishRateCardDraft(
  id: number,
  payload: DraftRevisionPayload,
): Promise<RateCardDetail> {
  return request.post(`${RATE_CARD_BASE}/${id}/draft/publish`, payload);
}

export function cancelRateCardVersion(
  id: number,
  versionId: number,
  payload: CardRevisionPayload,
): Promise<RateCardDetail> {
  return request.post(
    `${RATE_CARD_BASE}/${id}/version/${versionId}/cancel`,
    payload,
  );
}

export function copyRateCard(
  payload: CopyRateCardPayload,
): Promise<RateCardDetail> {
  return request.post(`${RATE_CARD_BASE}/copy`, payload);
}

export function previewRateCard(
  payload: PreviewRateCardRequest,
  signal?: AbortSignal,
): Promise<PricingPreviewResult> {
  return request.post(`${RATE_CARD_BASE}/preview`, payload, { signal });
}
