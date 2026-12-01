import type { AllowanceMetric, ProviderBalanceItemResult, ProviderBalanceQueryError, ProviderBalanceQueryStatus, ProviderSummaryItem } from "../../../services/types/providers.ts";
import { formatAggregateDecimalAmount, formatExactDecimalAmount } from "../../../utils/exactAmounts.ts";

const errorCodes = ["CREDENTIAL_UNAVAILABLE", "PROXY_NOT_CONFIGURED", "AUTH_FAILED", "QUERY_PERMISSION_DENIED", "RATE_LIMITED", "CONTEXT_CHANGED", "PROVIDER_DISABLED", "NO_ENABLED_CREDENTIALS", "UNSUPPORTED_CHANNEL", "TIMEOUT", "CONNECT_ERROR", "UPSTREAM_HTTP_ERROR", "RESPONSE_TOO_LARGE", "UNSUPPORTED_ENCODING", "INVALID_JSON", "INVALID_RESPONSE", "UPSTREAM_BUSINESS_ERROR", "CANCELLED", "INTERNAL_ERROR", "SUM_OVERFLOW"] as const;
const errorKeys: Record<string, string> = Object.fromEntries(errorCodes.map(code => [code, `providerPage.balance.errors.${code}`]));
export function allowanceErrorKey(error: Pick<ProviderBalanceQueryError, "code"> | null | undefined): string {
  const code = error?.code ?? "";
  return Object.hasOwn(errorKeys, code) ? errorKeys[code]! : "providerPage.balance.errors.INTERNAL_ERROR";
}
export function allowanceStatusKey(status: ProviderBalanceQueryStatus): string {
  const keys = { SUCCESS: "providerPage.balance.status.SUCCESS", PARTIAL: "providerPage.balance.status.PARTIAL", FAILED: "providerPage.balance.status.FAILED" };
  return Object.hasOwn(keys, status) ? keys[status] : keys.FAILED;
}
const states = { UNLIMITED: "providerPage.balance.states.UNLIMITED", NOT_SUBSCRIBED: "providerPage.balance.states.NOT_SUBSCRIBED", UNKNOWN: "providerPage.balance.states.UNKNOWN", FAILED: "providerPage.balance.states.FAILED", AVAILABLE: "providerPage.balance.states.UNKNOWN" };
const windows: Record<string, string> = { rolling: "providerPage.balance.windows.five_hour", five_hour: "providerPage.balance.windows.five_hour", weekly: "providerPage.balance.windows.weekly", monthly: "providerPage.balance.windows.monthly" };
const units: Record<string, string> = { CLINE_CREDITS: "providerPage.balance.units.CLINE_CREDITS", NEW_API_QUOTA: "providerPage.balance.units.NEW_API_QUOTA", COMMAND_CREDITS: "providerPage.balance.units.COMMAND_CREDITS" };
const pools: Record<string, string> = { personal: "providerPage.balance.pools.personal", key: "providerPage.balance.pools.key", account: "providerPage.balance.pools.account", monthly: "providerPage.balance.pools.monthly", purchased: "providerPage.balance.pools.purchased", free: "providerPage.balance.pools.free" };
const moneyPools = new Map([
  ["ollama_cloud.included.USD", "providerPage.balance.includedBalance"],
  ["ollama_cloud.purchased.USD", "providerPage.balance.purchasedBalance"],
]);
export const allowanceScopeKeys = { ACCOUNT: "providerPage.balance.scopes.ACCOUNT", KEY: "providerPage.balance.scopes.KEY", SUBSCRIPTION: "providerPage.balance.scopes.SUBSCRIPTION" };
export function allowanceCategoryKey(category: string): string {
  return ({ granted: "providerPage.balance.categories.granted", topped_up: "providerPage.balance.categories.topped_up" } as Record<string, string>)[category] ?? "providerPage.balance.unknown";
}
export function presentAllowanceMetric(metric: AllowanceMetric, now = Date.now()) {
  const base = { labelKey: "providerPage.balance.unknown", namedMoneyPool: false, unitKey: null as string | null, value: null as string | null, stateKey: states[metric.state] ?? states.UNKNOWN, categories: [] as Array<{ labelKey: string; value: string }>, width: null as number | null, resetKey: null as string | null, resetsAt: null as number | null, expired: false, limited: false };
  if (metric.kind === "MONEY") {
    const poolLabel = moneyPools.get(metric.metric_id);
    base.namedMoneyPool = poolLabel !== undefined;
    base.labelKey = poolLabel ?? (metric.scope === "KEY" ? "providerPage.balance.keyBudget" : "providerPage.balance.accountBalance");
    if (metric.state === "AVAILABLE" && metric.data && /^[A-Z]{3}$/.test(metric.data.currency)) {
      const { currency, remaining, categories } = metric.data;
      base.value = formatAggregateDecimalAmount(remaining, currency);
      base.categories = categories.flatMap(category => {
        const value = formatAggregateDecimalAmount(category.amount, currency);
        return value === null ? [] : [{ labelKey: allowanceCategoryKey(category.category_id), value }];
      });
    }
  } else if (metric.kind === "POINTS") {
    base.labelKey = pools[metric.data?.pool_code ?? ""] ?? "providerPage.balance.points";
    base.unitKey = units[metric.data?.unit_code ?? ""] ?? null;
    if (metric.state === "AVAILABLE" && metric.data) base.value = formatExactDecimalAmount(metric.data.remaining);
  } else if (metric.kind === "WINDOW") {
    const code = metric.data?.window_code ?? metric.metric_id.split(".").at(-1) ?? "";
    base.labelKey = windows[code] ?? "providerPage.balance.window";
    const data = metric.data;
    if (metric.state === "AVAILABLE" && data && /^\d+(?:\.\d{1,3})?$/.test(data.remaining_percent)) {
      // The sole numeric conversion: bounded display percent for a CSS width.
      const width = Number(data.remaining_percent);
      if (width >= 0 && width <= 100) { base.width = width; base.value = `${data.remaining_percent}%`; }
      base.limited = data.upstream_limited === true;
      if (data.reset_state === "KNOWN" && data.resets_at !== null && Number.isSafeInteger(data.resets_at) && data.resets_at > 0 && !Number.isNaN(new Date(data.resets_at).getTime())) {
        base.resetsAt = data.resets_at;
        base.expired = data.resets_at <= now;
      } else base.resetKey = data.reset_state === "INVALID" || data.reset_state === "KNOWN" ? "providerPage.balance.resetInvalid" : "providerPage.balance.resetUnknown";
    }
  }
  return base;
}

export function supportsAllowanceQuery(provider: Pick<ProviderSummaryItem, "channel_type">): boolean {
  return ["DEEPSEEK", "OPENROUTER", "CLINEPASS", "NEW_API", "OPENCODE_GO", "COMMAND_CODE", "OLLAMA_CLOUD"].includes(provider.channel_type);
}

export function allowanceAvailabilityKey(provider: ProviderSummaryItem): string {
  if (!provider.is_enabled) return "providerPage.balance.errors.PROVIDER_DISABLED";
  if (provider.balance_query_available) return "providerPage.balance.unqueried";
  return supportsAllowanceQuery(provider)
    ? "providerPage.balance.errors.NO_ENABLED_CREDENTIALS" : "providerPage.balance.unsupported";
}
export function allowanceAggregationKey(aggregation: string): string {
  const keys: Record<string, string> = { SINGLE: "providerPage.balance.aggregation.SINGLE", DEDUPLICATED: "providerPage.balance.aggregation.DEDUPLICATED", SUMMED: "providerPage.balance.aggregation.SUMMED" };
  return Object.hasOwn(keys, aggregation) ? keys[aggregation]! : "providerPage.balance.unknown";
}

export function allowanceDetailSections(item: ProviderBalanceItemResult) {
  const keys = new Map(item.keys.map(key => [key.credential_id, key]));
  const sections = new Map<string, { id: string; credentialIds: number[]; metrics: AllowanceMetric[]; errors: ProviderBalanceQueryError[] }>();
  function sectionFor(credentialIds: number[]) {
    const ids = [...credentialIds].sort((a, b) => a - b), id = ids.join(",");
    if (!sections.has(id)) sections.set(id, { id, credentialIds: ids, metrics: [], errors: [] });
    return sections.get(id)!;
  }
  for (const group of item.groups) sectionFor(group.credential_ids).metrics.push(group.metric);
  for (const key of item.keys) {
    const observed = [...sections.values()].filter(section => section.credentialIds.includes(key.credential_id));
    if (!observed.length) {
      const section = sectionFor([key.credential_id]);
      section.metrics.push(...key.metrics);
      if (key.error) section.errors.push(key.error);
    } else if (key.error && !observed.some(source => source.metrics.some(metric => metric.error?.code === key.error?.code))) {
      const section = observed.length === 1 ? observed[0]! : sectionFor([key.credential_id]);
      section.errors.push(key.error);
    }
  }
  return [...sections.values()].map(section => {
    return {
      id: section.id,
      credentials: section.credentialIds.flatMap(id => keys.has(id) ? [keys.get(id)!] : []),
      metrics: section.metrics,
      errors: [...new Map(section.errors.filter(error => !section.metrics.some(metric => metric.error?.code === error.code)).map(error => [error.code, error])).values()],
    };
  });
}
