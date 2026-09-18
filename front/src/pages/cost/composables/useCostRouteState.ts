import { computed, watch, type ComputedRef } from "vue";
import { useRoute, useRouter } from "vue-router";

import type {
  CostAnalysisFilter,
  CostAnalysisInterval,
  CostAnalysisQueryRequest,
  CostAnalysisRequestsRequest,
  CostAnalysisScopeRequest,
  CostAnalysisTimeRange,
  CostAnalysisTopN,
} from "@/services/types";

export const COST_ANALYSIS_DEFAULT_RANGE_MS = 30 * 24 * 60 * 60 * 1_000;
export const COST_ANALYSIS_MAX_RANGE_MS = 1_827 * 24 * 60 * 60 * 1_000;
export const COST_ANALYSIS_DEFAULT_TOP_N: CostAnalysisTopN = 5;
export const COST_ANALYSIS_DEFAULT_INTERVAL: CostAnalysisInterval = "AUTO";

export type CostRouteQueryValue =
  | string
  | null
  | undefined
  | (string | null)[];
export type CostRouteQuery = Record<string, CostRouteQueryValue>;
export type CostRouteQueryRaw = Record<string, string | undefined>;

export interface CostRouteState {
  range: CostAnalysisTimeRange;
  timezone?: string;
  filters: CostAnalysisFilter;
  interval: CostAnalysisInterval;
  top_n: CostAnalysisTopN;
  cursor?: string;
}

export interface CostRouteIssues {
  invalid: string[];
  duplicate: string[];
  unknown: string[];
  normalized: string[];
}

export interface ParsedCostRouteState {
  state: CostRouteState;
  query: CostRouteQueryRaw;
  issues: CostRouteIssues;
  used_default_range: boolean;
}

export type CostRoutePatch = Omit<Partial<CostRouteState>, "filters"> & {
  filters?: Partial<CostAnalysisFilter>;
};

const COST_ROUTE_KEYS = [
  "start_time",
  "end_time",
  "timezone",
  "api_key_id",
  "provider_id",
  "model_id",
  "channel_type",
  "api_id",
  "logical_model_id",
  "requested_model_namespace",
  "requested_model_variant",
  "downstream_protocol",
  "upstream_protocol",
  "model_kind",
  "request_status",
  "usage_completeness",
  "usage_finality",
  "rating_status",
  "currency",
  "interval",
  "top_n",
  "cursor",
] as const;

const COST_ROUTE_KEY_SET = new Set<string>(COST_ROUTE_KEYS);
const DOWNSTREAM_PROTOCOLS = new Set(["OPENAI", "RESPONSES", "ANTHROPIC", "GEMINI"]);
const UPSTREAM_PROTOCOLS = new Set(["OPENAI", "RESPONSES", "ANTHROPIC", "GEMINI"]);
const CHANNEL_TYPES = new Set(["OPENAI", "ANTHROPIC", "GEMINI", "DEEPSEEK", "CLINEPASS", "VERTEX_AI", "OPENAI_COMPATIBLE", "RESPONSES_COMPATIBLE", "ANTHROPIC_COMPATIBLE", "GEMINI_COMPATIBLE"]);
const CHANNEL_API_IDS = new Set(["responses", "chat_completions", "embeddings", "messages", "generate_content", "count_tokens", "openai_chat", "openai_embeddings", "rerank"]);
const MODEL_KINDS = new Set(["CHAT", "EMBEDDING", "RERANK"]);
const REQUESTED_MODEL_NAMESPACES = new Set(["DIRECT", "LOGICAL", "UNKNOWN"]);
const REQUESTED_MODEL_VARIANTS = new Set(["BASE", "SUFFIX", "UNKNOWN"]);
const REQUEST_STATUSES = new Set(["SUCCESS", "ERROR", "CANCELLED"]);
const USAGE_COMPLETENESS = new Set(["COMPLETE", "PARTIAL"]);
const USAGE_FINALITY = new Set(["FINAL", "NON_FINAL"]);
const RATING_STATUSES = new Set([
  "RATED",
  "PARTIALLY_RATED",
  "UNRATED",
  "RATING_FAILED",
  "NOT_BILLABLE",
]);
const INTERVALS = new Set(["AUTO", "MINUTE", "HOUR", "DAY", "MONTH"]);
const TOP_N_VALUES = new Set([5, 10, 20]);

function isValidIanaTimezone(value: string): boolean {
  if (value !== "UTC" && !value.includes("/")) return false;
  try {
    new Intl.DateTimeFormat("en-US", { timeZone: value }).format(0);
    return true;
  } catch {
    return false;
  }
}

export function resolveBrowserCostTimezone(
  candidate?: string | null,
): string | undefined {
  let value = candidate;
  if (value === undefined) {
    try {
      value = Intl.DateTimeFormat().resolvedOptions().timeZone;
    } catch {
      value = undefined;
    }
  }
  if (!value || value.trim() !== value || !isValidIanaTimezone(value)) {
    return undefined;
  }
  return value;
}

function defaultRange(now: number): CostAnalysisTimeRange {
  const end = Math.max(1, Math.trunc(now));
  return {
    start_time: Math.max(0, end - COST_ANALYSIS_DEFAULT_RANGE_MS),
    end_time: end,
  };
}

function uniquePush(values: string[], value: string): void {
  if (!values.includes(value)) values.push(value);
}

function singleValue(
  query: CostRouteQuery,
  key: string,
  issues: CostRouteIssues,
): string | undefined {
  const value = query[key];
  if (Array.isArray(value)) {
    uniquePush(issues.duplicate, key);
    uniquePush(issues.invalid, key);
    return undefined;
  }
  if (value === null || value === undefined) return undefined;
  return value;
}

function normalizedValue(
  query: CostRouteQuery,
  key: string,
  issues: CostRouteIssues,
): string | undefined {
  const raw = singleValue(query, key, issues);
  if (raw === undefined) return undefined;
  const normalized = raw.trim().toUpperCase();
  if (raw !== normalized) uniquePush(issues.normalized, key);
  return normalized;
}

function positiveId(
  query: CostRouteQuery,
  key: string,
  issues: CostRouteIssues,
): number | undefined {
  const raw = singleValue(query, key, issues);
  if (raw === undefined || !/^[1-9][0-9]*$/.test(raw)) {
    if (raw !== undefined) uniquePush(issues.invalid, key);
    return undefined;
  }
  const parsed = Number(raw);
  if (!Number.isSafeInteger(parsed)) {
    uniquePush(issues.invalid, key);
    return undefined;
  }
  return parsed;
}

function closedValue<T extends string>(
  query: CostRouteQuery,
  key: string,
  allowed: ReadonlySet<string>,
  issues: CostRouteIssues,
): T | undefined {
  const value = normalizedValue(query, key, issues);
  if (value === undefined || value === "") return undefined;
  if (!allowed.has(value)) {
    uniquePush(issues.invalid, key);
    return undefined;
  }
  return value as T;
}

function exactClosedValue<T extends string>(
  query: CostRouteQuery,
  key: string,
  allowed: ReadonlySet<string>,
  issues: CostRouteIssues,
): T | undefined {
  const value = singleValue(query, key, issues);
  if (value === undefined || value === "") return undefined;
  if (!allowed.has(value)) {
    uniquePush(issues.invalid, key);
    return undefined;
  }
  return value as T;
}

function parseRange(
  query: CostRouteQuery,
  now: number,
  issues: CostRouteIssues,
): { range: CostAnalysisTimeRange; usedDefault: boolean } {
  const startRaw = singleValue(query, "start_time", issues);
  const endRaw = singleValue(query, "end_time", issues);
  const parseUtcMillis = (raw: string | undefined) => {
    if (raw === undefined || !/^(?:0|[1-9][0-9]*)$/.test(raw)) return null;
    const value = Number(raw);
    return Number.isSafeInteger(value) ? value : null;
  };
  const start = parseUtcMillis(startRaw);
  const end = parseUtcMillis(endRaw);
  if (
    start === null ||
    end === null ||
    end <= start ||
    end - start > COST_ANALYSIS_MAX_RANGE_MS
  ) {
    if (startRaw !== undefined || endRaw !== undefined) {
      uniquePush(issues.invalid, "range");
    }
    return { range: defaultRange(now), usedDefault: true };
  }
  return { range: { start_time: start, end_time: end }, usedDefault: false };
}

function compactFilters(filters: CostAnalysisFilter): CostAnalysisFilter {
  return Object.fromEntries(
    Object.entries(filters).filter(([, value]) => value !== null && value !== undefined),
  ) as CostAnalysisFilter;
}

function parseFilters(
  query: CostRouteQuery,
  issues: CostRouteIssues,
): CostAnalysisFilter {
  const currency = normalizedValue(query, "currency", issues);
  let currencyCode: string | undefined;
  if (currency) {
    if (/^[A-Z]{3}$/.test(currency) && currency !== "XTS" && currency !== "XXX") {
      currencyCode = currency;
    } else {
      uniquePush(issues.invalid, "currency");
    }
  }
  return compactFilters({
    api_key_id: positiveId(query, "api_key_id", issues),
    provider_id: positiveId(query, "provider_id", issues),
    model_id: positiveId(query, "model_id", issues),
    channel_type: closedValue(query, "channel_type", CHANNEL_TYPES, issues),
    api_id: exactClosedValue(query, "api_id", CHANNEL_API_IDS, issues),
    logical_model_id: positiveId(query, "logical_model_id", issues),
    requested_model_namespace: closedValue(
      query,
      "requested_model_namespace",
      REQUESTED_MODEL_NAMESPACES,
      issues,
    ),
    requested_model_variant: closedValue(
      query,
      "requested_model_variant",
      REQUESTED_MODEL_VARIANTS,
      issues,
    ),
    downstream_protocol: closedValue(
      query,
      "downstream_protocol",
      DOWNSTREAM_PROTOCOLS,
      issues,
    ),
    upstream_protocol: closedValue(
      query,
      "upstream_protocol",
      UPSTREAM_PROTOCOLS,
      issues,
    ),
    model_kind: closedValue(query, "model_kind", MODEL_KINDS, issues),
    request_status: closedValue(
      query,
      "request_status",
      REQUEST_STATUSES,
      issues,
    ),
    usage_completeness: closedValue(
      query,
      "usage_completeness",
      USAGE_COMPLETENESS,
      issues,
    ),
    usage_finality: closedValue(
      query,
      "usage_finality",
      USAGE_FINALITY,
      issues,
    ),
    rating_status: closedValue(
      query,
      "rating_status",
      RATING_STATUSES,
      issues,
    ),
    currency_code: currencyCode,
  });
}

function parseTimezone(
  query: CostRouteQuery,
  issues: CostRouteIssues,
  browserTimezone: string | undefined,
): string | undefined {
  const hasTimezone = Object.hasOwn(query, "timezone");
  const raw = singleValue(query, "timezone", issues);
  if (raw === undefined) {
    return hasTimezone ? undefined : resolveBrowserCostTimezone(browserTimezone);
  }
  if (!resolveBrowserCostTimezone(raw)) {
    uniquePush(issues.invalid, "timezone");
    return undefined;
  }
  return raw;
}

function parseCursor(
  query: CostRouteQuery,
  issues: CostRouteIssues,
): string | undefined {
  const raw = singleValue(query, "cursor", issues);
  if (raw === undefined || raw === "") return undefined;
  if (raw.length > 4_096 || raw.trim() !== raw || /[\u0000-\u001f\u007f]/.test(raw)) {
    uniquePush(issues.invalid, "cursor");
    return undefined;
  }
  return raw;
}

export function buildCostRouteQuery(state: CostRouteState): CostRouteQueryRaw {
  const query: CostRouteQueryRaw = {
    start_time: String(state.range.start_time),
    end_time: String(state.range.end_time),
    interval: state.interval,
    top_n: String(state.top_n),
  };
  if (state.timezone) query.timezone = state.timezone;
  const filters = compactFilters(state.filters);
  for (const key of [
    "api_key_id",
    "provider_id",
    "model_id",
    "logical_model_id",
  ] as const) {
    const value = filters[key];
    if (value !== undefined && value !== null) query[key] = String(value);
  }
  for (const key of [
    "channel_type",
    "api_id",
    "downstream_protocol",
    "upstream_protocol",
    "model_kind",
    "request_status",
    "usage_completeness",
    "usage_finality",
    "rating_status",
    "requested_model_namespace",
    "requested_model_variant",
  ] as const) {
    const value = filters[key];
    if (value) query[key] = value;
  }
  if (filters.currency_code) query.currency = filters.currency_code;
  if (state.cursor) query.cursor = state.cursor;
  return query;
}

export function parseCostRouteState(
  query: CostRouteQuery,
  now = Date.now(),
  browserTimezone = resolveBrowserCostTimezone(),
): ParsedCostRouteState {
  const issues: CostRouteIssues = {
    invalid: [],
    duplicate: [],
    unknown: Object.keys(query).filter((key) => !COST_ROUTE_KEY_SET.has(key)),
    normalized: [],
  };
  const { range, usedDefault } = parseRange(query, now, issues);
  const interval =
    closedValue<CostAnalysisInterval>(query, "interval", INTERVALS, issues) ??
    COST_ANALYSIS_DEFAULT_INTERVAL;
  const topNRaw = singleValue(query, "top_n", issues);
  const topNNumber = topNRaw && /^[0-9]+$/.test(topNRaw) ? Number(topNRaw) : 0;
  const topN = TOP_N_VALUES.has(topNNumber)
    ? (topNNumber as CostAnalysisTopN)
    : COST_ANALYSIS_DEFAULT_TOP_N;
  if (topNRaw !== undefined && !TOP_N_VALUES.has(topNNumber)) {
    uniquePush(issues.invalid, "top_n");
  }
  const state: CostRouteState = {
    range,
    timezone: parseTimezone(query, issues, browserTimezone),
    filters: parseFilters(query, issues),
    interval,
    top_n: topN,
    cursor: parseCursor(query, issues),
  };
  return {
    state,
    query: buildCostRouteQuery(state),
    issues,
    used_default_range: usedDefault,
  };
}

function scopeSignature(state: CostRouteState): string {
  return JSON.stringify({
    range: state.range,
    timezone: state.timezone ?? null,
    filters: compactFilters(state.filters),
  });
}

export function applyCostRoutePatch(
  current: CostRouteState,
  patch: CostRoutePatch,
): CostRouteState {
  const next: CostRouteState = {
    ...current,
    ...patch,
    filters: compactFilters({ ...current.filters, ...patch.filters }),
  };
  if (scopeSignature(current) !== scopeSignature(next)) next.cursor = undefined;
  return next;
}

export function costAnalysisScopeFromRoute(
  state: CostRouteState,
): CostAnalysisScopeRequest {
  return {
    range: state.range,
    ...(state.timezone ? { timezone: state.timezone } : {}),
    filters: compactFilters(state.filters),
  };
}

export function costAnalysisQueryFromRoute(
  state: CostRouteState,
): CostAnalysisQueryRequest {
  return {
    scope: costAnalysisScopeFromRoute(state),
    interval: state.interval,
    top_n: state.top_n,
  };
}

export function costAnalysisRequestsFromRoute(
  state: CostRouteState,
  limit = 50,
): CostAnalysisRequestsRequest {
  return {
    scope: costAnalysisScopeFromRoute(state),
    ...(state.cursor ? { cursor: state.cursor } : {}),
    limit,
  };
}

function querySignature(query: CostRouteQuery): string {
  return JSON.stringify(
    Object.entries(query)
      .filter(([, value]) => value !== undefined)
      .sort(([left], [right]) => left.localeCompare(right)),
  );
}

export interface CostRouteController {
  parsed: ComputedRef<ParsedCostRouteState>;
  state: ComputedRef<CostRouteState>;
  replace: (patch: CostRoutePatch) => Promise<void>;
}

export function useCostRouteState(): CostRouteController {
  const route = useRoute();
  const router = useRouter();
  const browserTimezone = resolveBrowserCostTimezone();
  const parsed = computed(() =>
    parseCostRouteState(route.query as CostRouteQuery, Date.now(), browserTimezone),
  );
  const state = computed(() => parsed.value.state);

  watch(
    () => route.query,
    () => {
      const canonical = parsed.value.query;
      if (querySignature(route.query as CostRouteQuery) !== querySignature(canonical)) {
        void router.replace({ name: "Cost", query: canonical });
      }
    },
    { deep: true, immediate: true },
  );

  return {
    parsed,
    state,
    replace: async (patch) => {
      const next = applyCostRoutePatch(state.value, patch);
      await router.replace({ name: "Cost", query: buildCostRouteQuery(next) });
    },
  };
}
