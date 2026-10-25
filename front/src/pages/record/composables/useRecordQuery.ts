import { REQUEST_ERROR_CODES, REQUEST_TRANSFORM_STATUSES } from "../../../services/types/records.ts";
import { parsePicoAmount } from "../../rate-card/composables/rateCardNumbers.ts";
import type { LocationQuery, LocationQueryRaw, RouteLocationRaw } from "vue-router";
import type {
  ChannelApiId,
  ChannelType,
  DownstreamProtocol,
  RequestOperation,
  RequestRecordListParams,
  RequestRecordStatus,
  ResponseVisibility,
} from "../../../services/types/index.ts";
import type { PayloadAnalysisMode } from "../payload-analysis/contracts";
import { OPERATIONS_VIEWS, OPERATIONS_GROUPINGS, OPERATIONS_GROUP_KINDS, OPERATIONS_TRAFFIC_SOURCES, OPERATIONS_RESPONSE_MODES, OPERATIONS_FAILURE_CATEGORIES } from "../../../services/types/operationsStatistics.ts";
import type {
  RecordFilters,
  RequestedModelNamespaceFilter,
  RequestedModelVariantFilter,
} from "../types";

export const DEFAULT_RECORD_LIMIT = 50;
export const DEFAULT_RECORD_FILTERS: RecordFilters = {
  money_metric: "VALUATION", amount_min: "", amount_max: "", has_pricing_adjustment: "ALL",
  view: "ALL", grouping: "ALL", group_kind: "ALL", group_id: "", primary_model_id: "",
  response_mode: "ALL", source: "ALL", failure_category: "ALL",
  request_source: "ALL",
  request_transform_status: "ALL",
  response_transform_status: "ALL",
  request_id: "",
  client_request_id: "",
  user_id: "",
  api_key_id: "",
  provider_id: "",
  model_id: "",
  channel_type: "ALL",
  api_id: "ALL",
  provider_credential_id: "",
  logical_model_id: "",
  requested_model_namespace: "ALL",
  requested_model_variant: "ALL",
  operation: "ALL",
  status: "ALL",
  downstream_protocol: "ALL",
  visibility: "ALL",
  error_code: "ALL",
  received_at_from: "",
  received_at_to: "",
  total_duration_ms_min: "",
  total_duration_ms_max: "",
  known_token_lower_bound_min: "",
  known_token_lower_bound_max: "",
};

export const RECORD_ADVANCED_FILTER_KEYS: Array<keyof RecordFilters> = [
  "amount_min", "amount_max", "has_pricing_adjustment",
  "view", "grouping", "group_kind", "group_id", "primary_model_id", "response_mode", "source", "failure_category",
  "request_id",
  "client_request_id",
  "requested_model_namespace",
  "requested_model_variant",
  "channel_type",
  "api_id",
  "provider_credential_id",
  "operation",
  "downstream_protocol",
  "visibility",
  "error_code",
  "received_at_from",
  "received_at_to",
  "total_duration_ms_min",
  "total_duration_ms_max",
  "known_token_lower_bound_min",
  "known_token_lower_bound_max",
];

export const RECORD_TABS = ["overview", "diagnostics", "payload"] as const;
export type RecordTab = (typeof RECORD_TABS)[number];
export const PAYLOAD_ROUTE_STAGES = [
  "downstream_request",
  "upstream_request",
  "upstream_response",
  "downstream_response",
] as const;
export type PayloadRouteStage = (typeof PAYLOAD_ROUTE_STAGES)[number];
export const DEFAULT_PAYLOAD_ROUTE_STAGE: PayloadRouteStage = "downstream_request";
export const PAYLOAD_ROUTE_MODES = ["inspect", "compare", "search", "events"] as const satisfies readonly PayloadAnalysisMode[];
export const DEFAULT_PAYLOAD_ROUTE_MODE: PayloadAnalysisMode = "inspect";

const OPERATIONS = new Set<RequestOperation>([
  "CONVERSATION", "IMAGE_GENERATION", "IMAGE_EDIT", "EMBEDDING", "RERANK", "COUNT_TOKENS",
]);
const STATUSES = new Set<RequestRecordStatus>(["SUCCESS", "ERROR", "CANCELLED"]);
const REQUEST_SOURCES = new Set<"STANDARD" | "ADMIN_DIAGNOSTIC">(["STANDARD", "ADMIN_DIAGNOSTIC"]);
const PROTOCOLS = new Set<DownstreamProtocol>(["OPENAI", "RESPONSES", "ANTHROPIC", "GEMINI"]);
const CHANNEL_TYPES = new Set<ChannelType>([
  "OPENAI", "ANTHROPIC", "GEMINI", "DEEPSEEK", "CLINEPASS", "CLIPROXYAPI", "SILICONFLOW", "VERTEX_AI",
  "OPENROUTER", "OPENCODE_ZEN", "XAI", "NEW_API",
  "OPENAI_COMPATIBLE", "RESPONSES_COMPATIBLE", "ANTHROPIC_COMPATIBLE", "GEMINI_COMPATIBLE",
]);
const CHANNEL_API_IDS = new Set<ChannelApiId>([
  "responses", "chat_completions", "images_generations", "images_edits", "embeddings",
  "messages", "generate_content", "count_tokens", "openai_chat", "openai_embeddings", "rerank",
]);
const REQUESTED_MODEL_NAMESPACES = new Set<RequestedModelNamespaceFilter>(["DIRECT", "LOGICAL"]);
const REQUESTED_MODEL_VARIANTS = new Set<RequestedModelVariantFilter>(["BASE", "SUFFIX"]);
const VISIBILITIES = new Set<ResponseVisibility>(["not_visible", "headers_committed", "body_started", "unknown"]);
export const RECORD_ERROR_CODES = REQUEST_ERROR_CODES;
const ERROR_CODES = new Set<string>(RECORD_ERROR_CODES);

const ROUTE_FILTER_KEYS: Record<keyof RecordFilters, string> = {
  money_metric: "money_metric", amount_min: "amount_min", amount_max: "amount_max", has_pricing_adjustment: "has_pricing_adjustment",
  view: "view", grouping: "grouping", group_kind: "group_kind", group_id: "group_id", primary_model_id: "primary_model_id",
  response_mode: "response_mode", source: "source", failure_category: "failure_category",
  request_source: "request_source",
  request_transform_status: "request_transform_status",
  response_transform_status: "response_transform_status",
  request_id: "filter_request_id",
  client_request_id: "client_request_id",
  user_id: "user_id",
  api_key_id: "api_key_id",
  provider_id: "provider_id",
  model_id: "model_id",
  channel_type: "channel_type",
  api_id: "api_id",
  provider_credential_id: "provider_credential_id",
  logical_model_id: "logical_model_id",
  requested_model_namespace: "requested_model_namespace",
  requested_model_variant: "requested_model_variant",
  operation: "operation",
  status: "status",
  downstream_protocol: "downstream_protocol",
  visibility: "visibility",
  error_code: "error_code",
  received_at_from: "received_at_from",
  received_at_to: "received_at_to",
  total_duration_ms_min: "total_duration_ms_min",
  total_duration_ms_max: "total_duration_ms_max",
  known_token_lower_bound_min: "known_token_lower_bound_min",
  known_token_lower_bound_max: "known_token_lower_bound_max",
};
export const RECORD_LIST_ROUTE_KEYS = [
  ...Object.values(ROUTE_FILTER_KEYS),
  "cursor",
  "limit",
] as const;

const single = (value: LocationQuery[string]) => {
  const raw = Array.isArray(value) ? value[0] : value;
  return typeof raw === "string" ? raw : "";
};
const enumValue = <T extends string>(raw: string, allowed: Set<T>): T | "ALL" =>
  allowed.has(raw as T) ? raw as T : "ALL";
const nonNegativeNumberString = (raw: string) => {
  const value = Number(raw);
  return raw && Number.isFinite(value) && value >= 0 ? raw : "";
};
const INT64_MAX_DECIMAL = "9223372036854775807";
const nonNegativeInt64String = (raw: string) => {
  if (!/^\d+$/.test(raw)) return "";
  const normalized = raw.replace(/^0+(?=\d)/, "");
  return normalized.length < INT64_MAX_DECIMAL.length ||
    (normalized.length === INT64_MAX_DECIMAL.length && normalized <= INT64_MAX_DECIMAL)
    ? raw
    : "";
};
const historicalKeyId = (raw: string) =>
  /^[1-9]\d*$/.test(raw) && nonNegativeInt64String(raw) ? raw : "";
const recordTabs = new Set<string>(RECORD_TABS);
const payloadStages = new Set<string>(PAYLOAD_ROUTE_STAGES);
const payloadModes = new Set<string>(PAYLOAD_ROUTE_MODES);

const isRetiredRecordFilter = (key: string) => key.startsWith("transform_") ||
  ["stream_mode", "upstream_protocol", "upstream_protocol_is_null", "terminal_stage"].includes(key);

export interface ParsedRecordRouteState {
  filters: RecordFilters;
  cursor: string;
  limit: number;
  selectedRequestId: string;
  recordTab: RecordTab;
  invalidRecordTab: boolean;
  retiredFilterKeys: string[];
  payloadStage: PayloadRouteStage;
  payloadMode: PayloadAnalysisMode;
  invalidPayloadParams: boolean;
}

export function parseRecordRouteState(query: LocationQuery): ParsedRecordRouteState {
  const text = (key: keyof RecordFilters) => single(query[ROUTE_FILTER_KEYS[key]]);
  const selectedRequestId = single(query.request_id).trim();
  const rawTab = single(query.record_tab);
  const rawStage = single(query.payload_stage);
  const rawMode = single(query.payload_mode);
  const rawLimit = Number(single(query.limit));
  const tabValid = recordTabs.has(rawTab);
  const stageValid = payloadStages.has(rawStage);
  const modeValid = payloadModes.has(rawMode);
  const mode = selectedRequestId && modeValid ? rawMode as PayloadAnalysisMode : DEFAULT_PAYLOAD_ROUTE_MODE;
  let stage = selectedRequestId && stageValid ? rawStage as PayloadRouteStage : DEFAULT_PAYLOAD_ROUTE_STAGE;
  if (mode === "events" && stage !== "upstream_response" && stage !== "downstream_response") stage = "upstream_response";
  return {
    retiredFilterKeys: Object.keys(query).filter(isRetiredRecordFilter),
    filters: {
      money_metric: text("money_metric") === "COST" || text("money_metric") === "WALLET_DEBIT" ? text("money_metric") as RecordFilters["money_metric"] : "VALUATION",
      amount_min: amountPicos(text("amount_min")) === undefined ? "" : text("amount_min"),
      amount_max: amountPicos(text("amount_max")) === undefined ? "" : text("amount_max"),
      has_pricing_adjustment: text("has_pricing_adjustment") === "true" || text("has_pricing_adjustment") === "false" ? text("has_pricing_adjustment") as RecordFilters["has_pricing_adjustment"] : "ALL",      view: enumValue(text("view"), new Set(OPERATIONS_VIEWS)),
      grouping: enumValue(text("grouping"), new Set(OPERATIONS_GROUPINGS)),
      group_kind: enumValue(text("group_kind"), new Set(OPERATIONS_GROUP_KINDS)),
      group_id: historicalKeyId(text("group_id")), primary_model_id: historicalKeyId(text("primary_model_id")),
      response_mode: enumValue(text("response_mode"), new Set(OPERATIONS_RESPONSE_MODES)),
      source: enumValue(text("source"), new Set(OPERATIONS_TRAFFIC_SOURCES)),
      failure_category: enumValue(text("failure_category"), new Set(OPERATIONS_FAILURE_CATEGORIES)),
      request_source: enumValue(text("request_source"), REQUEST_SOURCES),
      request_transform_status: enumValue(text("request_transform_status"), new Set(REQUEST_TRANSFORM_STATUSES)),
      response_transform_status: enumValue(text("response_transform_status"), new Set(REQUEST_TRANSFORM_STATUSES)),
      request_id: text("request_id").trim(),
      client_request_id: text("client_request_id").trim(),
      user_id: historicalKeyId(text("user_id")),
      api_key_id: historicalKeyId(text("api_key_id")),
      provider_id: historicalKeyId(text("provider_id")),
      model_id: historicalKeyId(text("model_id")),
      channel_type: enumValue(text("channel_type"), CHANNEL_TYPES),
      api_id: enumValue(text("api_id"), CHANNEL_API_IDS),
      provider_credential_id: historicalKeyId(text("provider_credential_id")),
      logical_model_id: historicalKeyId(text("logical_model_id")),
      requested_model_namespace: enumValue(text("requested_model_namespace"), REQUESTED_MODEL_NAMESPACES),
      requested_model_variant: enumValue(text("requested_model_variant"), REQUESTED_MODEL_VARIANTS),
      operation: enumValue(text("operation"), OPERATIONS),
      status: enumValue(text("status"), STATUSES),
      downstream_protocol: enumValue(text("downstream_protocol"), PROTOCOLS),
      visibility: enumValue(text("visibility"), VISIBILITIES),
      error_code: ERROR_CODES.has(text("error_code")) ? text("error_code") as RecordFilters["error_code"] : "ALL",
      received_at_from: text("received_at_from"),
      received_at_to: text("received_at_to"),
      total_duration_ms_min: nonNegativeNumberString(text("total_duration_ms_min")),
      total_duration_ms_max: nonNegativeNumberString(text("total_duration_ms_max")),
      known_token_lower_bound_min: nonNegativeInt64String(text("known_token_lower_bound_min")),
      known_token_lower_bound_max: nonNegativeInt64String(text("known_token_lower_bound_max")),
    },
    cursor: single(query.cursor),
    limit: Number.isInteger(rawLimit) && rawLimit > 0 && rawLimit <= 100 ? rawLimit : DEFAULT_RECORD_LIMIT,
    selectedRequestId,
    recordTab: selectedRequestId && tabValid ? rawTab as RecordTab : "overview",
    invalidRecordTab: rawTab !== "" && (!selectedRequestId || !tabValid),
    payloadStage: stage,
    payloadMode: mode,
    invalidPayloadParams: Boolean(
      (rawStage && (!selectedRequestId || !stageValid)) ||
      (rawMode && (!selectedRequestId || !modeValid)),
    ),
  };
}

function amountPicos(value: string): string | undefined {
  if (!value.trim()) return undefined;
  try { return parsePicoAmount(value); } catch { return undefined; }
}
export function validRecordMoneyFilters(filters: RecordFilters): boolean {
  const min = amountPicos(filters.amount_min), max = amountPicos(filters.amount_max);
  return (!filters.amount_min.trim() || min !== undefined) && (!filters.amount_max.trim() || max !== undefined)
    && (min === undefined || max === undefined || BigInt(min) <= BigInt(max));
}

const numericParam = (value: string) => {
  const parsed = Number(value);
  return value !== "" && Number.isFinite(parsed) ? parsed : undefined;
};
const identityParam = (value: string) => {
  const exact = historicalKeyId(value);
  return exact ? (Number.isSafeInteger(Number(exact)) ? Number(exact) : exact) : undefined;
};
const timestampParam = (value: string) => {
  if (!value) return undefined;
  const numeric = Number(value);
  if (Number.isFinite(numeric) && numeric >= 0) return numeric;
  const parsed = Date.parse(value);
  return Number.isFinite(parsed) ? parsed : undefined;
};
const selected = <T extends string>(value: T | "ALL") => value === "ALL" ? undefined : value;

/** Shared historical identities; extra record-only predicates are outside this selector contract. */
export function buildOperationsHistoryScope(filters:RecordFilters):import('../../../services/types/operationsStatistics').OperationsOptionsRequest {
  const from=timestampParam(filters.received_at_from),to=timestampParam(filters.received_at_to);
  return {
    ...(from!==undefined && to!==undefined ? {range:{start_ms:from,end_ms:to}} : {preset:'LAST_THIRTY_DAYS' as const}),
    view:filters.view==='ALL'?'REQUEST':filters.view,grouping:filters.grouping==='ALL'?'PHYSICAL':filters.grouping,
    filters:{user_id:filters.user_id||undefined,api_key_id:filters.api_key_id||undefined,provider_id:filters.provider_id||undefined,
      physical_model_id:filters.model_id||undefined,primary_model_id:filters.primary_model_id||undefined,logical_model_id:filters.logical_model_id||undefined,
      channel_api:selected(filters.api_id),protocol:selected(filters.downstream_protocol),operation:selected(filters.operation),status:selected(filters.status),
      response_mode:selected(filters.response_mode),source:selected(filters.source),failure_category:selected(filters.failure_category)},
  };
}

export const formatRecordDatetimeLocalValue = (value: string) => {
  if (!value) return "";
  const timestamp = Number(value);
  if (!Number.isFinite(timestamp) || timestamp < 0) return value;
  const date = new Date(timestamp);
  if (Number.isNaN(date.getTime())) return value;
  const localDate = new Date(date.getTime() - date.getTimezoneOffset() * 60_000);
  const formatted = localDate.toISOString();
  return formatted.startsWith("+") || formatted.startsWith("-") ? value : formatted.slice(0, 23);
};

export function buildRecordListParams(
  filters: RecordFilters,
  _cursor = "",
  limit = DEFAULT_RECORD_LIMIT,
  page = 1,
  snapshotAt?: number | null,
): RequestRecordListParams {
  return {
    money_metric: filters.money_metric, amount_picos_min: amountPicos(filters.amount_min), amount_picos_max: amountPicos(filters.amount_max),
    has_pricing_adjustment: filters.has_pricing_adjustment === "ALL" ? undefined : filters.has_pricing_adjustment === "true",
    view: selected(filters.view), grouping: selected(filters.grouping), group_kind: selected(filters.group_kind),
    group_id: historicalKeyId(filters.group_id) || undefined, primary_model_id: historicalKeyId(filters.primary_model_id) || undefined,
    response_mode: selected(filters.response_mode), source: selected(filters.source), failure_category: selected(filters.failure_category),
    request_source: selected(filters.request_source),
    request_transform_status: selected(filters.request_transform_status),
    response_transform_status: selected(filters.response_transform_status),
    request_id: filters.request_id || undefined,
    client_request_id: filters.client_request_id || undefined,
    user_id: identityParam(filters.user_id),
    api_key_id: historicalKeyId(filters.api_key_id) || undefined,
    provider_id: identityParam(filters.provider_id),
    model_id: identityParam(filters.model_id),
    channel_type: selected(filters.channel_type),
    api_id: selected(filters.api_id),
    provider_credential_id: identityParam(filters.provider_credential_id),
    logical_model_id: identityParam(filters.logical_model_id),
    requested_model_namespace: selected(filters.requested_model_namespace),
    requested_model_variant: selected(filters.requested_model_variant),
    operation: selected(filters.operation),
    status: selected(filters.status),
    downstream_protocol: selected(filters.downstream_protocol),
    visibility: selected(filters.visibility),
    error_code: filters.error_code === "ALL" ? undefined : filters.error_code,
    received_at_from: timestampParam(filters.received_at_from),
    received_at_to: timestampParam(filters.received_at_to),
    total_duration_ms_min: numericParam(filters.total_duration_ms_min),
    total_duration_ms_max: numericParam(filters.total_duration_ms_max),
    known_token_lower_bound_min: filters.known_token_lower_bound_min || undefined,
    known_token_lower_bound_max: filters.known_token_lower_bound_max || undefined,
    page,
    page_size: limit,
    snapshot_at: snapshotAt ?? undefined,
  };
}

export const recordFilterSignature = (filters: RecordFilters, cursor = "", limit = DEFAULT_RECORD_LIMIT) =>
  JSON.stringify(buildRecordListParams(filters, cursor, limit));

export function mergeRecordFiltersIntoQuery(
  current: LocationQuery,
  filters: RecordFilters,
  cursor = "",
  limit = DEFAULT_RECORD_LIMIT,
): LocationQueryRaw {
  const next: LocationQueryRaw = { ...current };
  for (const key of Object.keys(next)) if (isRetiredRecordFilter(key)) delete next[key];
  for (const key of RECORD_LIST_ROUTE_KEYS) delete next[key];
  for (const [filterKey, routeKey] of Object.entries(ROUTE_FILTER_KEYS) as Array<[keyof RecordFilters, string]>) {
    const value = filters[filterKey];
    if (value === "" || value === "ALL") continue;
    if (filterKey === "received_at_from" || filterKey === "received_at_to") {
      const timestamp = timestampParam(value);
      if (timestamp !== undefined) next[routeKey] = String(timestamp);
    } else {
      next[routeKey] = value;
    }
  }
  if (cursor) next.cursor = cursor;
  if (limit !== DEFAULT_RECORD_LIMIT) next.limit = String(limit);
  return next;
}

export const recordListRouteMatches = (
  query: LocationQuery,
  filters: RecordFilters,
  cursor = "",
  limit = DEFAULT_RECORD_LIMIT,
) => {
  const parsed = parseRecordRouteState(query);
  return parsed.retiredFilterKeys.length === 0 && recordFilterSignature(parsed.filters, parsed.cursor, parsed.limit) ===
    recordFilterSignature(filters, cursor, limit);
};

export function buildOpenRecordLocation(query: LocationQuery, requestId: string, state: Record<string, unknown>): RouteLocationRaw {
  const next: LocationQueryRaw = { ...query, request_id: requestId, record_tab: "overview" };
  delete next.payload_stage;
  delete next.payload_mode;
  return { query: next, state: { ...state, requestRecordDrawerFromList: true } };
}

export function buildClosedRecordQuery(query: LocationQuery): LocationQueryRaw {
  const next: LocationQueryRaw = { ...query };
  delete next.request_id;
  delete next.record_tab;
  delete next.payload_stage;
  delete next.payload_mode;
  return next;
}

export const buildRecordTabQuery = (query: LocationQuery, tab: RecordTab): LocationQueryRaw => ({ ...query, record_tab: tab });
export const buildPayloadAnalysisQuery = (
  query: LocationQuery,
  stage: PayloadRouteStage,
  mode: PayloadAnalysisMode,
): LocationQueryRaw => ({ ...query, payload_stage: stage, payload_mode: mode });
export const recordTabRequiresDiagnostics = (tab: RecordTab) => tab === "diagnostics";
