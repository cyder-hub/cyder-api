import type { AppI18nKey, AppTranslate } from "../../i18n/typed.ts";
import { OPERATION_KINDS, OPERATION_PHASES, OPERATION_RESULTS, TARGET_KINDS, type OperationAuditItem, type OperationAuditFilters, type OperationSummary, type OperationTarget } from "../../services/types/operationAudit.ts";
import type { AccountSubject } from "../../services/accountScope.ts";
import { mayEnterManagementRoute, mayPerformUserOperation } from "../../router/management-permissions.ts";
import { RouteName } from "../../router/route-names.ts";
import { formatPicoAmountString } from "../../utils/exactAmounts.ts";
import type { RouteLocationRaw } from "vue-router";

const categories = {
  kinds: OPERATION_KINDS, phases: OPERATION_PHASES, results: OPERATION_RESULTS, targets: [...TARGET_KINDS, "UNRESOLVED"],
  channels: ["OPENAI", "ANTHROPIC", "GEMINI", "DEEPSEEK", "CLINEPASS", "CLIPROXYAPI", "SILICONFLOW", "VERTEX_AI", "OPENAI_COMPATIBLE", "RESPONSES_COMPATIBLE", "ANTHROPIC_COMPATIBLE", "GEMINI_COMPATIBLE", "OPENROUTER", "OPENCODE_ZEN", "XAI", "NEW_API"],
  scenes: ["CONVERSATION", "IMAGE_GENERATION", "IMAGE_EDIT", "EMBEDDING", "RERANK", "COUNT_TOKENS", "HOSTED_IMAGE_TOOL"],
  artifacts: ["DOWNSTREAM_REQUEST", "UPSTREAM_REQUEST", "UPSTREAM_RESPONSE", "DOWNSTREAM_RESPONSE"],
  roles: ["admin", "manager", "user"], walletOperations: ["ADD", "DEDUCT", "SET_TO"],
};
export function operationLabel(category: keyof typeof categories, value: string, t: AppTranslate): string {
  return (categories[category] as readonly string[]).includes(value)
    ? t(`operationAudit.${category}.${value}` as AppI18nKey, {}) : t("operationAudit.unavailable");
}
export function targetLabel(target: OperationTarget, t: AppTranslate): string {
  const label = operationLabel("targets", target.kind, t);
  if (target.kind === "UNRESOLVED") return `${label} · ${operationLabel("targets", target.target_kind, t)}`;
  if (target.kind === "USER_WALLET" || target.kind === "USER_PLAN") {
    const user = `${operationLabel("targets", "USER", t)} #${target.user_id}`;
    return target.id === undefined ? `${label} · ${user}` : `${label} #${target.id} · ${user}`;
  }
  if ("id" in target) return `${label} #${target.id}`;
  if (target.kind === "DIAGNOSTICS") return `${label} · #${target.provider_id} / #${target.model_id}`;
  if (target.kind === "REQUEST_ARTIFACT") return `${label} · ${operationLabel("artifacts", target.artifact_kind, t)}`;
  return label;
}
export function phaseMeaning(phase: string, t: AppTranslate): string {
  return (OPERATION_PHASES as readonly string[]).includes(phase)
    ? t(`operationAudit.meanings.${phase}` as AppI18nKey, {}) : t("operationAudit.unavailable");
}
export function formatAuditTime(value: number, locale: string): string {
  try { return new Intl.DateTimeFormat(locale, { dateStyle: "medium", timeStyle: "medium" }).format(value); }
  catch { return "—"; }
}
export function auditTimeRange(from: string, to: string): Pick<OperationAuditFilters, "from_ms" | "to_ms"> | null {
  const start = from ? Date.parse(from) : undefined, end = to ? Date.parse(to) : undefined;
  if (start !== undefined && (!Number.isSafeInteger(start) || start < 0) || end !== undefined && (!Number.isSafeInteger(end) || end < 0) || start !== undefined && end !== undefined && start >= end) return null;
  return { from_ms: start, to_ms: end };
}
export function localAuditTime(value: number | undefined): string {
  if (value === undefined) return "";
  const date = new Date(value); if (!Number.isFinite(date.getTime())) return "";
  return new Date(value - date.getTimezoneOffset() * 60_000).toISOString().slice(0, 19);
}
const positiveId = (value: unknown) => typeof value === "string" && /^\d+$/.test(value) && Number.isSafeInteger(Number(value)) && Number(value) > 0 ? Number(value) : undefined;
export function parseAuditRoute(query: Record<string, unknown>): { filters: OperationAuditFilters; selectedId?: number } {
  const filters: OperationAuditFilters = {};
  for (const field of ["from_ms", "to_ms"] as const) {
    const value = query[field]; if (typeof value === "string" && /^\d+$/.test(value) && Number.isSafeInteger(Number(value))) filters[field] = Number(value);
  }
  if (filters.from_ms !== undefined && filters.to_ms !== undefined && filters.from_ms >= filters.to_ms) { delete filters.from_ms; delete filters.to_ms; }
  for (const [field, values] of [["kind", OPERATION_KINDS], ["phase", OPERATION_PHASES], ["result", OPERATION_RESULTS], ["target_kind", TARGET_KINDS]] as const) {
    const value = query[field]; if (typeof value === "string" && (values as readonly string[]).includes(value)) Object.assign(filters, { [field]: value });
  }
  filters.actor_user_id = positiveId(query.actor_user_id); filters.parent_operation_id = positiveId(query.parent_operation_id);
  if (typeof query.target === "string" && /^[A-Za-z0-9_-]{1,1024}$/.test(query.target)) filters.target = query.target;
  if (typeof query.request_id === "string" && /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(query.request_id)) filters.request_id = query.request_id;
  return { filters: Object.fromEntries(Object.entries(filters).filter(([, v]) => v !== undefined)), selectedId: positiveId(query.operation_id) };
}
export function auditRouteQuery(filters: OperationAuditFilters, selectedId?: number): Record<string, string> {
  const entries = Object.entries(filters).filter(([, value]) => value !== undefined).map(([key, value]) => [key, String(value)]);
  if (selectedId !== undefined) entries.push(["operation_id", String(selectedId)]);
  return Object.fromEntries(entries);
}

/** Related destinations are checked against the current fixed role; no username inference. */
export function operationTargetLocation(record: OperationAuditItem, subject: AccountSubject | null): RouteLocationRaw | null {
  if (!mayPerformUserOperation(subject, "OPERATION_AUDIT_READ")) return null;
  const target = record.target;
  let location: { name: typeof RouteName[keyof typeof RouteName]; params?: Record<string, number>; query?: Record<string, string> } | null = null;
  switch (target.kind) {
    case "PROVIDER": location = { name: RouteName.ProviderEdit, params: { id: target.id } }; break;
    case "PROVIDER_CREDENTIAL": location = { name: RouteName.ProviderEdit, params: { id: target.provider_id } }; break;
    case "PHYSICAL_MODEL": location = { name: RouteName.ModelEdit, params: { id: target.id } }; break;
    case "DIAGNOSTICS": location = { name: RouteName.ModelEdit, params: { id: target.model_id } }; break;
    case "REQUEST_PATCH": location = target.model_id ? { name: RouteName.ModelEdit, params: { id: target.model_id } } : { name: RouteName.ProviderEdit, params: { id: target.provider_id } }; break;
    case "LOGICAL_MODEL": location = { name: RouteName.LogicalModel }; break;
    case "RATE_CARD": location = { name: RouteName.RateCardEdit, params: { id: target.id } }; break;
    case "PRICING_SCHEDULE": location = { name: RouteName.PricingScheduleEdit, params: { id: target.id } }; break;
    case "PRICING_ADJUSTMENT": location = { name: RouteName.PricingAdjustment }; break;
    case "USER":
      if (record.permission.startsWith("SELF_") && target.id === subject?.user_id) return { name: RouteName.AccountProfile };
      if (record.kind === "USER_GROUP_MEMBERS_REPLACE") { location = { name: RouteName.UserGroups }; break; }
      location = { name: RouteName.UserDetail, params: { id: target.id } }; break;
    case "USER_KEY": case "USER_WALLET": case "USER_PLAN": location = { name: RouteName.UserDetail, params: { id: target.user_id } }; break;
    case "USER_GROUP": case "GROUP_POLICY": location = { name: RouteName.UserGroups }; break;
    case "REQUEST_ARTIFACT": location = { name: RouteName.Record, query: { request_id: target.request_id, record_tab: "overview" } }; break;
    case "STATISTICS": case "COST_ANALYSIS": location = { name: RouteName.UsageStatistics }; break;
    case "FX": case "KEY_POLICY": case "DIAGNOSTIC_SETTINGS": location = { name: RouteName.Settings }; break;
    case "NOTIFICATION_SETTINGS": location = { name: RouteName.OperationsSettings }; break;
    case "OPERATIONS_EVENT": location = { name: RouteName.OperationsEventDetail, params: { id: target.id } }; break;
  }
  return location && mayEnterManagementRoute(subject, true, location.name) ? location : null;
}

export interface AuditSummaryField { label: string; value: string }
export function operationSummaryFields(summary: OperationSummary, t: AppTranslate, locale: string): AuditSummaryField[] {
  const fields: AuditSummaryField[] = [];
  const add = (key: string, value: string | number | boolean | null | undefined) => {
    if (value == null) return;
    fields.push({ label: t(`operationAudit.fields.${key}` as AppI18nKey, {}), value: typeof value === "boolean" ? t(value ? "operationAudit.yes" : "operationAudit.no") : String(value) });
  };
  // Only these closed fields reach the view. Extra response properties are never rendered.
  switch (summary.kind) {
    case "BATCH": add("item_count", summary.item_count); break;
    case "PROVIDER": add("is_enabled", summary.is_enabled); if (summary.channel) add("channel", operationLabel("channels", summary.channel, t)); add("credential_changed", summary.credential_changed); add("balance_config_changed", summary.balance_config_changed); break;
    case "MODEL": add("is_enabled", summary.is_enabled); add("billing_changed", summary.billing_changed); add("public_names_changed", summary.public_names_changed); if (summary.billing_scene) add("billing_scene", operationLabel("scenes", summary.billing_scene, t)); add("billing_profile_id", summary.billing_profile_id); break;
    case "PATCH": add("rule_count", summary.rule_count); add("public_name_count", summary.public_name_count); break;
    case "PRICING": add("version_id", summary.version_id); if (summary.factor_ppm !== null) add("factor_ppm", `${summary.factor_ppm / 1_000_000}×`); add("currency", summary.currency); if (summary.effective_from !== null) add("effective_from", formatAuditTime(summary.effective_from, locale)); break;
    case "FX": add("base_currency", summary.base_currency); add("quote_currency", summary.quote_currency); if (summary.rate_numerator !== null && summary.rate_denominator !== null) add("rate", `${summary.rate_numerator} / ${summary.rate_denominator}`); add("automatic_enabled", summary.automatic_enabled); break;
    case "USER": add("is_enabled", summary.is_enabled); if (summary.role) add("role", operationLabel("roles", summary.role, t)); add("limits_changed", summary.limits_changed); add("credential_revision", summary.credential_revision); break;
    case "SECURITY": add("password_changed", summary.password_changed); add("totp_changed", summary.totp_changed); add("sessions_invalidated", summary.sessions_invalidated); add("credential_revision", summary.credential_revision); break;
    case "KEY": add("is_enabled", summary.is_enabled); add("credential_changed", summary.credential_changed); break;
    case "WALLET": add("operation", operationLabel("walletOperations", summary.operation, t)); add("requested_amount", formatPicoAmountString(summary.requested_amount_picos, summary.currency)); add("amount", formatPicoAmountString(summary.amount_picos, summary.currency)); break;
    case "PLAN": add("is_enabled", summary.is_enabled); break;
    case "GROUP": add("member_count", summary.member_count); add("rule_count", summary.rule_count); break;
    case "GROUP_POLICY": add("default_group_id", summary.default_group_id === null ? t("operationAudit.none") : summary.default_group_id); break;
    case "KEY_POLICY": add("max_keys", summary.max_keys); break;
    case "DIAGNOSTIC_SETTINGS": add("consumer_key_id", summary.consumer_key_id === null ? t("operationAudit.none") : summary.consumer_key_id); break;
    case "NOTIFICATION_SETTINGS": add("webhook_enabled", summary.webhook_enabled); add("email_enabled", summary.email_enabled); add("secret_changed", summary.secret_changed); break;
    case "EVENT": if (summary.silence_until !== null) add("silence_until", formatAuditTime(summary.silence_until, locale)); break;
  }
  return fields;
}
