import type {
  CardState,
  RateCardBindingState,
  RateCardListQuery,
  RateCardSummary,
  RateCardVersionFeature,
} from "../../../services/types/rateCards";
import type { ModelKind } from "../../../services/types/models";

export type RouteQueryValue = string | string[] | null | undefined;
export type RateCardRouteQuery = Record<string, RouteQueryValue>;

const MODEL_KINDS = new Set<ModelKind>(["CHAT", "EMBEDDING", "RERANK"]);
const CARD_STATES = new Set<CardState>(["ACTIVE", "ARCHIVED"]);
const BINDING_STATES = new Set<RateCardBindingState>(["BOUND", "UNBOUND"]);
const VERSION_FEATURES = new Set<RateCardVersionFeature>([
  "HAS_DRAFT",
  "HAS_CURRENT",
  "HAS_FUTURE",
  "HAS_HISTORY",
  "NO_PUBLISHED",
]);

function first(value: RouteQueryValue): string | undefined {
  if (Array.isArray(value)) return value[0];
  return value ?? undefined;
}

function all(value: RouteQueryValue): string[] {
  if (Array.isArray(value)) return value;
  return value ? [value] : [];
}

function positiveInteger(value: string | undefined): number | undefined {
  if (!value || !/^\d+$/.test(value)) return undefined;
  const parsed = Number(value);
  return Number.isSafeInteger(parsed) && parsed > 0 ? parsed : undefined;
}

export function parseRateCardRouteQuery(
  query: RateCardRouteQuery,
): RateCardListQuery {
  const name = first(query.name)?.trim();
  const modelKind = first(query.model_kind);
  const currency = first(query.currency)?.trim();
  const state = first(query.state);
  const bindingState = first(query.binding_state);
  const versionFeature = [
    ...new Set(
      all(query.version_feature).filter((value) =>
        VERSION_FEATURES.has(value as RateCardVersionFeature),
      ) as RateCardVersionFeature[],
    ),
  ];
  const pageSize = positiveInteger(first(query.page_size));

  return {
    ...(name ? { name } : {}),
    ...(modelKind && MODEL_KINDS.has(modelKind as ModelKind)
      ? { model_kind: modelKind as ModelKind }
      : {}),
    ...(currency && /^[A-Z]{3}$/.test(currency) ? { currency } : {}),
    ...(state && CARD_STATES.has(state as CardState)
      ? { state: state as CardState }
      : {}),
    ...(versionFeature.length ? { version_feature: versionFeature } : {}),
    ...(bindingState && BINDING_STATES.has(bindingState as RateCardBindingState)
      ? { binding_state: bindingState as RateCardBindingState }
      : {}),
    ...(positiveInteger(first(query.model_id))
      ? { model_id: positiveInteger(first(query.model_id)) }
      : {}),
    page: positiveInteger(first(query.page)) ?? 1,
    page_size: pageSize && pageSize <= 100 ? pageSize : 20,
  };
}

export function buildRateCardRouteQuery(
  filters: RateCardListQuery,
): RateCardRouteQuery {
  return {
    ...(filters.name?.trim() ? { name: filters.name.trim() } : {}),
    ...(filters.model_kind ? { model_kind: filters.model_kind } : {}),
    ...(filters.currency?.trim()
      ? { currency: filters.currency.trim() }
      : {}),
    ...(filters.state ? { state: filters.state } : {}),
    ...(filters.version_feature?.length
      ? { version_feature: [...new Set(filters.version_feature)] }
      : {}),
    ...(filters.binding_state
      ? { binding_state: filters.binding_state }
      : {}),
    ...(filters.model_id ? { model_id: String(filters.model_id) } : {}),
    page: String(filters.page ?? 1),
    page_size: String(filters.page_size ?? 20),
  };
}

export interface RateCardStatusToken {
  key: string;
  tone: "neutral" | "warning" | "danger" | "success";
}

export function buildRateCardStatusTokens(
  card: RateCardSummary,
): RateCardStatusToken[] {
  const tokens: RateCardStatusToken[] = [
    {
      key: card.state === "ARCHIVED" ? "archived" : "active",
      tone: card.state === "ARCHIVED" ? "danger" : "success",
    },
  ];
  if (card.current_version) tokens.push({ key: "current", tone: "success" });
  if (card.next_future_version) tokens.push({ key: "future", tone: "neutral" });
  if (card.draft) tokens.push({ key: "draft", tone: "warning" });
  for (const warning of card.warnings) {
    const key = `warning.${warning}`;
    if (!tokens.some((token) => token.key === key)) {
      tokens.push({ key, tone: warning === "ARCHIVED" ? "danger" : "warning" });
    }
  }
  return tokens;
}

export function createDebouncedRateCardSearch(
  callback: (value: string) => void,
  delay = 300,
) {
  let timer: ReturnType<typeof setTimeout> | null = null;
  let latest = "";
  const schedule = (value: string): void => {
    latest = value;
    if (timer) clearTimeout(timer);
    timer = setTimeout(() => {
      timer = null;
      callback(latest);
    }, delay);
  };
  const flush = (): void => {
    if (!timer) return;
    clearTimeout(timer);
    timer = null;
    callback(latest);
  };
  const cancel = (): void => {
    if (timer) clearTimeout(timer);
    timer = null;
  };
  return { schedule, flush, cancel };
}
