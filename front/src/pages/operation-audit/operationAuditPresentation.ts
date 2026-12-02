import type { AppI18nKey, AppTranslate } from "../../i18n/typed.ts";
import { OPERATION_KINDS, OPERATION_RESULTS, TARGET_KINDS, ITEM_OUTCOMES, FAILURE_REASONS, UNKNOWN_REASONS, POST_COMMIT_FAILURES, LIFECYCLE_CHANGES, SECRET_FIELDS, SECRET_ACTIONS, isAuditEntityId, type OperationAuditFilters, type OperationTarget, type OperationAssociation, type Changes, type FieldChange, type VersionKind, type VersionReference, type FinancialReference, type RecordContent, type BatchItemOutcome, type BatchCounts } from "../../services/types/operationAudit.ts";
import type { AccountSubject } from "../../services/accountScope.ts";
import { mayPerformUserOperation, type UserOperation } from "../../router/management-permissions.ts";

export const FIELD_KEYS = ["NAME", "NICKNAME", "PROVIDER_KEY", "PUBLIC_NAME", "PATCH_SUFFIX", "ENABLED", "ROLE", "ADMISSION_RPM", "ADMISSION_CONCURRENCY", "KEY_EXPIRES_AT", "DEFAULT_GROUP", "MAX_KEYS", "DIAGNOSTIC_CONSUMER_KEY", "FX_AUTOMATIC_ENABLED", "GROUP_DEFAULT_ACTION", "ADJUSTMENT_FACTOR_PERMILLE", "STARTS_AT", "ENDS_AT", "DESCRIPTION_EDITED"] as const;
export const SET_KEYS = ["MODEL_CAPABILITIES", "USER_GROUPS", "GROUP_RULES"] as const;
const categories = {
  kinds: OPERATION_KINDS, results: OPERATION_RESULTS, targets: TARGET_KINDS, outcomes: ITEM_OUTCOMES,
  failures: FAILURE_REASONS, unknown: UNKNOWN_REASONS, postCommit: POST_COMMIT_FAILURES,
  lifecycle: LIFECYCLE_CHANGES, secretFields: SECRET_FIELDS, secretActions: SECRET_ACTIONS,
  fields: FIELD_KEYS, sets: SET_KEYS,
  roles: ["admin", "manager", "user"], effects: ["ALLOW", "DENY"],
  scenes: ["CONVERSATION", "IMAGE_GENERATION", "IMAGE_EDIT", "EMBEDDING", "RERANK", "COUNT_TOKENS", "HOSTED_IMAGE_TOOL"],
  capabilities: ["CONVERSATION", "IMAGE_GENERATION", "IMAGE_EDIT", "EMBEDDING", "RERANK", "COUNT_TOKENS", "CONVERSATION_IMAGE_OUTPUT", "HOSTED_IMAGE_TOOL"],
  versions: ["PROVIDER", "PHYSICAL_MODEL", "MODEL_BILLING_PROFILE", "LOGICAL_MODEL", "REQUEST_PATCH", "RATE_CARD", "PRICING_SCHEDULE", "USER_PLAN"],
  financial: ["WALLET_ADJUSTMENT", "MANUAL_FX", "PLAN_GRANT"],
};
export function operationLabel(category: keyof typeof categories, value: string, t: AppTranslate): string {
  return (categories[category] as readonly string[]).includes(value) ? t(`operationAudit.${category}.${value}` as AppI18nKey, {}) : t("operationAudit.unavailable");
}
export function resultMeaning(value: string, t: AppTranslate): string {
  return (OPERATION_RESULTS as readonly string[]).includes(value) ? t(`operationAudit.meanings.${value}` as AppI18nKey, {}) : t("operationAudit.unavailable");
}
export function targetLabel(target: OperationTarget, t: AppTranslate): string {
  return `${operationLabel("targets", target.kind, t)}${target.id ? ` #${target.id}` : ""}`;
}
export function associationLabel(value: OperationAssociation, t: AppTranslate): string {
  return `${value.available && value.name ? `${value.name} · ` : ""}${targetLabel(value.target, t)}${value.available ? "" : ` · ${t("operationAudit.unavailable")}`}`;
}
export function targetFilterLabel(encoded: string, choices: Array<{ value: string; association: OperationAssociation }>, t: AppTranslate): string {
  const selected = choices.find(value => value.value === encoded);
  if (selected) return associationLabel(selected.association, t);
  try {
    const bytes = Uint8Array.from(atob(encoded.replaceAll("-", "+").replaceAll("_", "/")), value => value.charCodeAt(0));
    const target = JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(bytes));
    if (!target || typeof target !== "object" || Array.isArray(target) || Object.keys(target).some(key => key !== "kind" && key !== "id") || !(TARGET_KINDS as readonly string[]).includes(target.kind) || target.id != null && !isAuditEntityId(target.id)) return t("operationAudit.unavailable");
    if (["FX", "GROUP_POLICY", "KEY_POLICY", "DIAGNOSTIC_SETTINGS", "MODEL_BATCH"].includes(target.kind) && target.id != null) return t("operationAudit.unavailable");
    return targetLabel({ kind: target.kind, id: target.id ?? null }, t);
  } catch { return t("operationAudit.unavailable"); }
}
export function formatAuditTime(value: number, locale: string): string {
  try { return new Intl.DateTimeFormat(locale, { dateStyle: "medium", timeStyle: "medium" }).format(value); } catch { return "—"; }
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
export function parseAuditRoute(query: Record<string, unknown>): { filters: OperationAuditFilters; selectedId?: string } {
  const filters: OperationAuditFilters = {};
  for (const field of ["from_ms", "to_ms"] as const) {
    const value = query[field]; if (typeof value === "string" && /^\d+$/.test(value) && Number.isSafeInteger(Number(value))) filters[field] = Number(value);
  }
  if (filters.from_ms !== undefined && filters.to_ms !== undefined && filters.from_ms >= filters.to_ms) { delete filters.from_ms; delete filters.to_ms; }
  for (const [field, values] of [["kind", OPERATION_KINDS], ["result", OPERATION_RESULTS], ["target_kind", TARGET_KINDS]] as const) {
    const value = query[field]; if (typeof value === "string" && (values as readonly string[]).includes(value)) Object.assign(filters, { [field]: value });
  }
  if (isAuditEntityId(query.actor_user_id)) filters.actor_user_id = query.actor_user_id;
  if (typeof query.target === "string" && /^[A-Za-z0-9_-]{1,1024}$/.test(query.target)) filters.target = query.target;
  return { filters, selectedId: isAuditEntityId(query.operation_id) ? query.operation_id : undefined };
}
export function auditRouteQuery(filters: OperationAuditFilters, selectedId?: string): Record<string, string> {
  const entries = Object.entries(filters).filter(([, value]) => value !== undefined).map(([key, value]) => [key, String(value)]);
  if (selectedId !== undefined) entries.push(["operation_id", selectedId]);
  return Object.fromEntries(entries);
}
const targetPermission: Record<OperationTarget["kind"], UserOperation> = {
  PROVIDER: "PROVIDER_MANAGEMENT", PROVIDER_CREDENTIAL: "PROVIDER_MANAGEMENT", PHYSICAL_MODEL: "MODEL_MANAGEMENT", LOGICAL_MODEL: "MODEL_MANAGEMENT",
  REQUEST_PATCH: "REQUEST_PATCH_MANAGEMENT", RATE_CARD: "PRICING_MANAGEMENT", PRICING_SCHEDULE: "PRICING_MANAGEMENT", PRICING_ADJUSTMENT: "PRICING_MANAGEMENT", FX: "PRICING_MANAGEMENT",
  USER: "USER_MANAGEMENT", USER_KEY: "USER_MANAGEMENT", USER_WALLET: "WALLET_MANAGEMENT", USER_PLAN: "WALLET_MANAGEMENT",
  USER_GROUP: "GROUP_MANAGEMENT", GROUP_POLICY: "GROUP_MANAGEMENT", KEY_POLICY: "KEY_POLICY_MANAGEMENT", DIAGNOSTIC_SETTINGS: "DIAGNOSTICS_SETTINGS_READ", MODEL_BATCH: "MODEL_MANAGEMENT",
};
/** Both the resolved server association and the current browser identity must allow the fixed destination. */
export function operationTargetLocation(value: OperationAssociation, subject: AccountSubject | null): string | null {
  if (!value.available || !value.href || !["ROOT", "RELATED"].includes(value.reference.kind) || !mayPerformUserOperation(subject, "OPERATION_AUDIT_READ") || !mayPerformUserOperation(subject, targetPermission[value.target.kind])) return null;
  const id = value.target.id; if (id !== null && !isAuditEntityId(id)) return null;
  const own = (path: string) => id !== null && value.href === `/app/admin/${path}`;
  const owner = (path: string, anchor = "") => { const match = value.href!.match(new RegExp(`^/app/admin/${path}/([1-9][0-9]*)${anchor}$`)); return match !== null && match[0] === value.href && isAuditEntityId(match[1]); };
  let valid = false;
  switch (value.target.kind) {
    case "PROVIDER": valid = own(`provider/${id}`); break;
    case "PROVIDER_CREDENTIAL": valid = owner("provider", "#credentials"); break;
    case "REQUEST_PATCH": valid = owner("provider", "#request-patch"); break;
    case "PHYSICAL_MODEL": valid = own(`model/edit/${id}`); break;
    case "LOGICAL_MODEL": valid = own(`logical-model?edit=${id}`); break;
    case "RATE_CARD": valid = own(`rate-card/edit/${id}`); break;
    case "PRICING_SCHEDULE": valid = own(`pricing-schedule/${id}/edit`); break;
    case "USER": case "USER_WALLET": case "USER_PLAN": valid = own(`user/${id}`); break;
    case "USER_KEY": valid = owner("user"); break;
    case "USER_GROUP": case "GROUP_POLICY": valid = value.href === "/app/admin/user-groups"; break;
    case "PRICING_ADJUSTMENT": valid = value.href === "/app/admin/pricing-adjustment"; break;
    case "FX": valid = value.href === "/app/admin/fx-rate"; break;
    case "KEY_POLICY": valid = value.href === "/app/admin/settings#user-key-policy"; break;
    case "DIAGNOSTIC_SETTINGS": valid = value.href === "/app/admin/settings#model-diagnostics"; break;
    case "MODEL_BATCH": valid = value.href === "/app/admin/model"; break;
  }
  return valid ? value.href.slice("/app".length) : null;
}
export function relatedAssociation(target: OperationTarget, values: OperationAssociation[]): OperationAssociation | undefined {
  return values.find(value => ["ROOT", "RELATED"].includes(value.reference.kind) && value.target.kind === target.kind && value.target.id === target.id);
}
export interface AuditChangeRow { label: string; before?: string; after?: string; value?: string }
function fieldValue(field: FieldChange["field"], value: unknown, associations: OperationAssociation[], t: AppTranslate, locale: string): string {
  if (value === null) return t("operationAudit.none");
  switch (field) {
    case "NAME": case "NICKNAME": case "PROVIDER_KEY": case "PUBLIC_NAME": case "PATCH_SUFFIX": return typeof value === "string" ? value : t("operationAudit.unavailable");
    case "ENABLED": case "FX_AUTOMATIC_ENABLED": return typeof value === "boolean" ? t(value ? "operationAudit.yes" : "operationAudit.no") : t("operationAudit.unavailable");
    case "ROLE": return operationLabel("roles", String(value), t);
    case "GROUP_DEFAULT_ACTION": return operationLabel("effects", String(value), t);
    case "KEY_EXPIRES_AT": case "STARTS_AT": case "ENDS_AT": return typeof value === "number" ? formatAuditTime(value, locale) : t("operationAudit.unavailable");
    case "DEFAULT_GROUP": case "DIAGNOSTIC_CONSUMER_KEY": {
      if (!isAuditEntityId(value)) return t("operationAudit.unavailable");
      const target: OperationTarget = { kind: field === "DEFAULT_GROUP" ? "USER_GROUP" : "USER_KEY", id: value };
      const association = relatedAssociation(target, associations); return association ? associationLabel(association, t) : targetLabel(target, t);
    }
    case "ADJUSTMENT_FACTOR_PERMILLE": return typeof value === "number" && Number.isInteger(value) && value >= 0 && value <= 1_000_000 ? `${new Intl.NumberFormat(locale, { maximumFractionDigits: 3 }).format(value / 1_000)}×` : t("operationAudit.unavailable");
    case "ADMISSION_RPM": case "ADMISSION_CONCURRENCY": case "MAX_KEYS": return typeof value === "number" ? new Intl.NumberFormat(locale).format(value) : t("operationAudit.unavailable");
    default: return t("operationAudit.unavailable");
  }
}
export function operationChangeRows(changes: Changes, associations: OperationAssociation[], t: AppTranslate, locale: string): AuditChangeRow[] {
  const rows: AuditChangeRow[] = [];
  for (const field of changes.fields ?? []) {
    if (!(FIELD_KEYS as readonly string[]).includes(field.field)) continue;
    const label = operationLabel("fields", field.field, t);
    if (field.field === "DESCRIPTION_EDITED") rows.push({ label, value: t("operationAudit.edited") });
    else rows.push({ label, before: fieldValue(field.field, field.change.before, associations, t, locale), after: fieldValue(field.field, field.change.after, associations, t, locale) });
  }
  for (const value of changes.lifecycle ?? []) rows.push({ label: t("operationAudit.lifecycleTitle"), value: operationLabel("lifecycle", value, t) });
  for (const secret of changes.secrets ?? []) rows.push({ label: operationLabel("secretFields", secret.field, t), value: operationLabel("secretActions", secret.action, t) });
  return rows;
}
export function versionLabel(kind: VersionKind, t: AppTranslate): string {
  return `${operationLabel("versions", kind.kind, t)}${kind.kind === "MODEL_BILLING_PROFILE" ? ` · ${operationLabel("scenes", kind.scene, t)}` : ""}`;
}
export function versionAssociation(target: OperationTarget, kind: VersionKind, id: string, values: OperationAssociation[]): OperationAssociation | undefined {
  return values.find(value => value.target.kind === target.kind && value.target.id === target.id && value.reference.kind === "VERSION" && value.reference.id === id && value.reference.version_kind.kind === kind.kind && (kind.kind !== "MODEL_BILLING_PROFILE" || value.reference.version_kind.kind === "MODEL_BILLING_PROFILE" && value.reference.version_kind.scene === kind.scene));
}
export function versionValue(target: OperationTarget, kind: VersionKind, id: string, values: OperationAssociation[], t: AppTranslate): string {
  const value = versionAssociation(target, kind, id, values);
  return `#${id}${value?.available && value.name ? ` · ${value.name}` : ""}${value?.available ? "" : ` · ${t("operationAudit.unavailable")}`}`;
}
export function versionRows(target: OperationTarget, versions: VersionReference[], values: OperationAssociation[], t: AppTranslate): AuditChangeRow[] {
  return versions.map(version => version.change === "ADVANCED" ? { label: versionLabel(version.version_kind, t), before: version.before ? versionValue(target, version.version_kind, version.before, values, t) : t("operationAudit.none"), after: versionValue(target, version.version_kind, version.after, values, t) } : { label: versionLabel(version.version_kind, t), value: versionValue(target, version.version_kind, version.id, values, t) });
}
export function financialRows(financial: FinancialReference[], t: AppTranslate, target?: OperationTarget, associations: OperationAssociation[] = []): AuditChangeRow[] {
  return financial.flatMap(value => {
    const association = associations.find(item => item.target.kind === target?.kind && item.target.id === target?.id && item.reference.kind === value.kind && (
      value.kind === "WALLET_ADJUSTMENT" && item.reference.kind === "WALLET_ADJUSTMENT" && item.reference.adjustment_receipt_id === value.adjustment_receipt_id && item.reference.transaction_id === value.transaction_id ||
      value.kind === "MANUAL_FX" && item.reference.kind === "MANUAL_FX" && item.reference.fact_id === value.fact_id ||
      value.kind === "PLAN_GRANT" && item.reference.kind === "PLAN_GRANT" && item.reference.cycle_id === value.cycle_id && item.reference.transaction_id === value.transaction_id));
    const suffix = target && !association?.available ? ` · ${t("operationAudit.unavailable")}` : "";
    const exact = (id: string) => `${id}${suffix}`;
    switch (value.kind) {
      case "WALLET_ADJUSTMENT": return [{ label: operationLabel("financial", value.kind, t), value: exact(value.adjustment_receipt_id) }, ...(value.transaction_id ? [{ label: t("operationAudit.transaction"), value: exact(`#${value.transaction_id}`) }] : [])];
      case "MANUAL_FX": return [{ label: operationLabel("financial", value.kind, t), value: exact(`#${value.fact_id}`) }];
      case "PLAN_GRANT": return isAuditEntityId(value.cycle_id) && isAuditEntityId(value.transaction_id)
        ? [{ label: operationLabel("financial", value.kind, t), value: exact(`#${value.cycle_id}`) }, { label: t("operationAudit.transaction"), value: exact(`#${value.transaction_id}`) }]
        : [{ label: operationLabel("financial", value.kind, t), value: t("operationAudit.unavailable") }];
      default: return [];
    }
  });
}
export function appliedChanges(value: RecordContent | BatchItemOutcome): Changes | null {
  return value.kind === "APPLIED" ? value.changes : null;
}

export function batchCountLabel(counts: BatchCounts, t: AppTranslate): string {
  return [t("operationAudit.modified", { count: counts.modified }), ...(counts.noop ? [t("operationAudit.noop", { count: counts.noop })] : []), ...(counts.failed ? [t("operationAudit.failed", { count: counts.failed })] : []), ...(counts.unknown ? [t("operationAudit.unknownCount", { count: counts.unknown })] : [])].join(" · ");
}

export function operationSetRows(changes: Changes, associations: OperationAssociation[], t: AppTranslate): Array<{ label: string; added: string[]; removed: string[] }> {
  const target = (value: OperationTarget) => { const association = relatedAssociation(value, associations); return association ? associationLabel(association, t) : `${targetLabel(value, t)} · ${t("operationAudit.unavailable")}`; };
  return (changes.sets ?? []).flatMap(set => {
    const label = operationLabel("sets", set.field, t);
    switch (set.field) {
      case "MODEL_CAPABILITIES": return [{ label, added: set.change.added.map(value => operationLabel("capabilities", value, t)), removed: set.change.removed.map(value => operationLabel("capabilities", value, t)) }];
      case "USER_GROUPS": return [{ label, added: set.change.added.map(id => target({ kind: "USER_GROUP", id })), removed: set.change.removed.map(id => target({ kind: "USER_GROUP", id })) }];
      case "GROUP_RULES": { const rule = (value: typeof set.change.added[number]) => `${operationLabel("effects", value.effect, t)} · ${target(value.target)}`; return [{ label, added: set.change.added.map(rule), removed: set.change.removed.map(rule) }]; }
      default: return [];
    }
  });
}
