import type { LocationQuery, LocationQueryRaw } from "vue-router";
import type {
  DownstreamProtocol,
  ExecutionStage,
  RequestOperation,
  RequestRecordListParams,
  RequestRecordStatus,
  RequestStreamMode,
  RequestedModelNamespace,
  RequestedModelVariant,
  ResponseVisibility,
  UpstreamProtocol,
} from "@/services/types";
import type { PayloadAnalysisMode } from "../payload-analysis/contracts.ts";
import type { RecordFilters } from "../types";

export const DEFAULT_RECORD_LIMIT = 50;
export const RECORD_TABS = [
  "overview",
  "cost",
  "timeline",
  "patch",
  "transform",
  "payload",
] as const;
export type RecordTab = (typeof RECORD_TABS)[number];

export const PAYLOAD_ROUTE_STAGES = [
  "downstream_request",
  "upstream_request",
  "upstream_response",
  "downstream_response",
] as const;
export type PayloadRouteStage = (typeof PAYLOAD_ROUTE_STAGES)[number];
export const DEFAULT_PAYLOAD_ROUTE_STAGE: PayloadRouteStage =
  "downstream_request";
export const PAYLOAD_ROUTE_MODES = [
  "inspect",
  "compare",
  "search",
  "events",
] as const satisfies readonly PayloadAnalysisMode[];
export const DEFAULT_PAYLOAD_ROUTE_MODE: PayloadAnalysisMode = "inspect";

const RECORD_TAB_SET = new Set<RecordTab>(RECORD_TABS);
const PAYLOAD_STAGE_SET = new Set<PayloadRouteStage>(PAYLOAD_ROUTE_STAGES);
const PAYLOAD_MODE_SET = new Set<PayloadAnalysisMode>(PAYLOAD_ROUTE_MODES);

export const DEFAULT_RECORD_FILTERS: RecordFilters = {
  request_id: "",
  client_request_id: "",
  api_key_id: "",
  provider_id: "",
  model_id: "",
  source_id: "",
  provider_key_id: "",
  logical_model_id: "",
  requested_model_namespace: "ALL",
  requested_model_variant: "ALL",
  operation: "ALL",
  status: "ALL",
  stream_mode: "ALL",
  downstream_protocol: "ALL",
  upstream_protocol: "ALL",
  terminal_stage: "ALL",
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
  "logical_model_id",
  "requested_model_namespace",
  "requested_model_variant",
  "api_key_id",
  "model_id",
  "source_id",
  "provider_key_id",
  "stream_mode",
  "upstream_protocol",
  "terminal_stage",
  "visibility",
  "error_code",
  "received_at_from",
  "received_at_to",
  "total_duration_ms_min",
  "total_duration_ms_max",
  "known_token_lower_bound_min",
  "known_token_lower_bound_max",
];

const OPERATIONS = new Set<RequestOperation>([
  "GENERATION",
  "EMBEDDING",
  "RERANK",
  "COUNT_TOKENS",
  "MODELS_LIST",
]);
const STATUSES = new Set<RequestRecordStatus>(["SUCCESS", "ERROR", "CANCELLED"]);
const STREAM_MODES = new Set<RequestStreamMode>([
  "STREAMING",
  "NON_STREAMING",
  "UNKNOWN",
]);
const PROTOCOLS = new Set<DownstreamProtocol>([
  "OPENAI",
  "RESPONSES",
  "ANTHROPIC",
  "GEMINI",
]);
const REQUESTED_MODEL_NAMESPACES = new Set<RequestedModelNamespace>([
  "DIRECT",
  "LOGICAL",
  "UNKNOWN",
]);
const REQUESTED_MODEL_VARIANTS = new Set<RequestedModelVariant>([
  "BASE",
  "SUFFIX",
  "UNKNOWN",
]);
const STAGES = new Set<ExecutionStage>([
  "receive",
  "authentication",
  "parse",
  "capability",
  "patch",
  "transform",
  "materialize",
  "governance",
  "connect",
  "upstream_response",
  "downstream_send",
]);
const VISIBILITIES = new Set<ResponseVisibility>([
  "not_visible",
  "headers_committed",
  "body_started",
  "unknown",
]);
const ERROR_CODES = new Set([
  "authentication_error",
  "api_key_disabled_error",
  "api_key_expired_error",
  "invalid_request_error",
  "permission_error",
  "request_body_too_large_error",
  "unsupported_capability_error",
  "request_patch_conflict_error",
  "rate_limit_error",
  "concurrency_limit_error",
  "quota_exhausted_error",
  "client_cancelled_error",
  "server_error",
  "protocol_transform_error",
  "provider_configuration_error",
  "downstream_send_error",
  "upstream_invalid_request_error",
  "upstream_authentication_error",
  "upstream_rate_limit_error",
  "upstream_payload_too_large_error",
  "upstream_timeout_error",
  "upstream_service_error",
  "upstream_unexpected_status_error",
  "upstream_connect_error",
  "upstream_request_error",
  "upstream_response_error",
]);

const ROUTE_FILTER_KEYS: Record<keyof RecordFilters, string> = {
  request_id: "filter_request_id",
  client_request_id: "client_request_id",
  api_key_id: "api_key_id",
  provider_id: "provider_id",
  model_id: "model_id",
  source_id: "source_id",
  provider_key_id: "provider_key_id",
  logical_model_id: "logical_model_id",
  requested_model_namespace: "requested_model_namespace",
  requested_model_variant: "requested_model_variant",
  operation: "operation",
  status: "status",
  stream_mode: "stream_mode",
  downstream_protocol: "downstream_protocol",
  upstream_protocol: "upstream_protocol",
  terminal_stage: "terminal_stage",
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

export const getSingleRecordQueryValue = (value: LocationQuery[string]) => {
  const raw = Array.isArray(value) ? value[0] : value;
  return typeof raw === "string" ? raw : "";
};

const enumValue = <T extends string>(raw: string, allowed: Set<T>): T | "ALL" =>
  allowed.has(raw as T) ? (raw as T) : "ALL";

const positiveIntegerString = (raw: string) => {
  if (!raw) return "";
  const value = Number(raw);
  return Number.isInteger(value) && value > 0 ? String(value) : "";
};

const nonNegativeNumberString = (raw: string) => {
  if (!raw) return "";
  const value = Number(raw);
  return Number.isFinite(value) && value >= 0 ? raw : "";
};

const INT64_MAX_DECIMAL = "9223372036854775807";

const nonNegativeInt64String = (raw: string) => {
  if (!/^\d+$/.test(raw)) return "";
  const normalized = raw.replace(/^0+(?=\d)/, "");
  return normalized.length < INT64_MAX_DECIMAL.length ||
    (normalized.length === INT64_MAX_DECIMAL.length &&
      normalized <= INT64_MAX_DECIMAL)
    ? raw
    : "";
};

export interface ParsedRecordRouteState {
  filters: RecordFilters;
  cursor: string;
  limit: number;
  selectedRequestId: string;
  recordTab: RecordTab;
  invalidRecordTab: boolean;
  payloadStage: PayloadRouteStage;
  payloadMode: PayloadAnalysisMode;
  invalidPayloadParams: boolean;
}

export const parseRecordRouteState = (query: LocationQuery): ParsedRecordRouteState => {
  const text = (key: keyof RecordFilters) =>
    getSingleRecordQueryValue(query[ROUTE_FILTER_KEYS[key]]);
  const rawLimit = Number(getSingleRecordQueryValue(query.limit));
  const rawTab = getSingleRecordQueryValue(query.record_tab);
  const selectedRequestId = getSingleRecordQueryValue(query.request_id).trim();
  const validRecordTab = RECORD_TAB_SET.has(rawTab as RecordTab);
  const rawPayloadStage = getSingleRecordQueryValue(query.payload_stage);
  const rawPayloadMode = getSingleRecordQueryValue(query.payload_mode);
  const validPayloadStage = PAYLOAD_STAGE_SET.has(
    rawPayloadStage as PayloadRouteStage,
  );
  const validPayloadMode = PAYLOAD_MODE_SET.has(
    rawPayloadMode as PayloadAnalysisMode,
  );

  return {
    filters: {
      request_id: text("request_id").trim(),
      client_request_id: text("client_request_id").trim(),
      api_key_id: positiveIntegerString(text("api_key_id")),
      provider_id: positiveIntegerString(text("provider_id")),
      model_id: positiveIntegerString(text("model_id")),
      source_id: positiveIntegerString(text("source_id")),
      provider_key_id: positiveIntegerString(text("provider_key_id")),
      logical_model_id: positiveIntegerString(text("logical_model_id")),
      requested_model_namespace: enumValue(
        text("requested_model_namespace"),
        REQUESTED_MODEL_NAMESPACES,
      ),
      requested_model_variant: enumValue(
        text("requested_model_variant"),
        REQUESTED_MODEL_VARIANTS,
      ),
      operation: enumValue(text("operation"), OPERATIONS),
      status: enumValue(text("status"), STATUSES),
      stream_mode: enumValue(text("stream_mode"), STREAM_MODES),
      downstream_protocol: enumValue(text("downstream_protocol"), PROTOCOLS),
      upstream_protocol: enumValue(
        text("upstream_protocol"),
        PROTOCOLS as Set<UpstreamProtocol>,
      ),
      terminal_stage: enumValue(text("terminal_stage"), STAGES),
      visibility: enumValue(text("visibility"), VISIBILITIES),
      error_code: ERROR_CODES.has(text("error_code")) ? text("error_code") : "ALL",
      received_at_from: text("received_at_from"),
      received_at_to: text("received_at_to"),
      total_duration_ms_min: nonNegativeNumberString(text("total_duration_ms_min")),
      total_duration_ms_max: nonNegativeNumberString(text("total_duration_ms_max")),
      known_token_lower_bound_min: nonNegativeInt64String(
        text("known_token_lower_bound_min"),
      ),
      known_token_lower_bound_max: nonNegativeInt64String(
        text("known_token_lower_bound_max"),
      ),
    },
    cursor: getSingleRecordQueryValue(query.cursor),
    limit:
      Number.isInteger(rawLimit) && rawLimit > 0 && rawLimit <= 200
        ? rawLimit
        : DEFAULT_RECORD_LIMIT,
    selectedRequestId,
    recordTab:
      selectedRequestId && validRecordTab ? (rawTab as RecordTab) : "overview",
    invalidRecordTab:
      rawTab !== "" && (!selectedRequestId || !validRecordTab),
    payloadStage:
      selectedRequestId && validPayloadStage
        ? (rawPayloadStage as PayloadRouteStage)
        : DEFAULT_PAYLOAD_ROUTE_STAGE,
    payloadMode:
      selectedRequestId && validPayloadMode
        ? (rawPayloadMode as PayloadAnalysisMode)
        : DEFAULT_PAYLOAD_ROUTE_MODE,
    invalidPayloadParams:
      Boolean(
        (!selectedRequestId &&
          (rawPayloadStage !== "" || rawPayloadMode !== "")) ||
          (selectedRequestId &&
            ((rawPayloadStage !== "" && !validPayloadStage) ||
              (rawPayloadMode !== "" && !validPayloadMode))),
      ),
  };
};

const numericParam = (value: string) => {
  const parsed = Number(value);
  return value !== "" && Number.isFinite(parsed) ? parsed : undefined;
};

const int64Param = (value: string) => value || undefined;

const timestampParam = (value: string) => {
  if (!value) return undefined;
  const numeric = Number(value);
  if (Number.isFinite(numeric) && numeric >= 0) return numeric;
  const parsed = Date.parse(value);
  return Number.isFinite(parsed) ? parsed : undefined;
};

const selected = <T extends string>(value: T | "ALL") =>
  value === "ALL" ? undefined : value;

export const buildRecordListParams = (
  filters: RecordFilters,
  cursor = "",
  limit = DEFAULT_RECORD_LIMIT,
): RequestRecordListParams => ({
  request_id: filters.request_id || undefined,
  client_request_id: filters.client_request_id || undefined,
  api_key_id: numericParam(filters.api_key_id),
  provider_id: numericParam(filters.provider_id),
  model_id: numericParam(filters.model_id),
  source_id: numericParam(filters.source_id),
  provider_key_id: numericParam(filters.provider_key_id),
  logical_model_id: numericParam(filters.logical_model_id),
  requested_model_namespace: selected(filters.requested_model_namespace),
  requested_model_variant: selected(filters.requested_model_variant),
  operation: selected(filters.operation),
  status: selected(filters.status),
  stream_mode: selected(filters.stream_mode),
  downstream_protocol: selected(filters.downstream_protocol),
  upstream_protocol: selected(filters.upstream_protocol),
  terminal_stage: selected(filters.terminal_stage),
  visibility: selected(filters.visibility),
  error_code: filters.error_code === "ALL" ? undefined : filters.error_code,
  received_at_from: timestampParam(filters.received_at_from),
  received_at_to: timestampParam(filters.received_at_to),
  total_duration_ms_min: numericParam(filters.total_duration_ms_min),
  total_duration_ms_max: numericParam(filters.total_duration_ms_max),
  known_token_lower_bound_min: int64Param(filters.known_token_lower_bound_min),
  known_token_lower_bound_max: int64Param(filters.known_token_lower_bound_max),
  cursor: cursor || undefined,
  limit,
});

export const recordFilterSignature = (
  filters: RecordFilters,
  initialCursor = "",
  limit = DEFAULT_RECORD_LIMIT,
) => JSON.stringify(buildRecordListParams(filters, initialCursor, limit));

export const recordListRouteMatches = (
  query: LocationQuery,
  filters: RecordFilters,
  initialCursor = "",
  limit = DEFAULT_RECORD_LIMIT,
) => {
  const parsed = parseRecordRouteState(query);
  return (
    recordFilterSignature(parsed.filters, parsed.cursor, parsed.limit) ===
    recordFilterSignature(filters, initialCursor, limit)
  );
};

export const mergeRecordFiltersIntoQuery = (
  current: LocationQuery,
  filters: RecordFilters,
  cursor = "",
  limit = DEFAULT_RECORD_LIMIT,
): LocationQueryRaw => {
  const query: LocationQueryRaw = { ...current };
  for (const key of RECORD_LIST_ROUTE_KEYS) delete query[key];
  for (const [filterKey, routeKey] of Object.entries(ROUTE_FILTER_KEYS) as Array<
    [keyof RecordFilters, string]
  >) {
    const value = filters[filterKey];
    if (value !== "" && value !== "ALL") query[routeKey] = value;
  }
  if (cursor) query.cursor = cursor;
  if (limit !== DEFAULT_RECORD_LIMIT) query.limit = String(limit);
  return query;
};

export const buildOpenRecordLocation = (
  current: LocationQuery,
  requestId: string,
  currentHistoryState: Record<string, unknown> = {},
) => {
  const query: LocationQueryRaw = {
    ...current,
    request_id: requestId,
    record_tab: "overview",
  };
  delete query.payload_stage;
  delete query.payload_mode;
  return {
    query,
    state: {
      ...currentHistoryState,
      requestRecordDrawerFromList: true,
    },
  };
};

export const buildClosedRecordQuery = (current: LocationQuery): LocationQueryRaw => {
  const query: LocationQueryRaw = { ...current };
  delete query.request_id;
  delete query.record_tab;
  delete query.payload_stage;
  delete query.payload_mode;
  return query;
};

export const buildRecordTabQuery = (
  current: LocationQuery,
  tab: RecordTab,
): LocationQueryRaw => {
  const query: LocationQueryRaw = { ...current };
  if (getSingleRecordQueryValue(current.request_id).trim()) {
    query.record_tab = tab;
    if (tab === "payload") {
      const parsed = parseRecordRouteState(current);
      query.payload_stage = parsed.payloadStage;
      query.payload_mode = parsed.payloadMode;
    }
  } else {
    delete query.record_tab;
    delete query.payload_stage;
    delete query.payload_mode;
  }
  return query;
};

export const buildPayloadAnalysisQuery = (
  current: LocationQuery,
  stage: PayloadRouteStage,
  mode: PayloadAnalysisMode,
): LocationQueryRaw => {
  const query: LocationQueryRaw = { ...current };
  if (getSingleRecordQueryValue(current.request_id).trim()) {
    query.payload_stage = PAYLOAD_STAGE_SET.has(stage)
      ? stage
      : DEFAULT_PAYLOAD_ROUTE_STAGE;
    query.payload_mode = PAYLOAD_MODE_SET.has(mode)
      ? mode
      : DEFAULT_PAYLOAD_ROUTE_MODE;
  } else {
    delete query.payload_stage;
    delete query.payload_mode;
  }
  return query;
};

export const recordTabRequiresDiagnostics = (tab: RecordTab) =>
  tab === "timeline" || tab === "patch" || tab === "transform";
