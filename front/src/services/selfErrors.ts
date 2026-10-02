import type { SelfErrorAction, SelfErrorCategory, SelfQueryReason } from "./types/selfErrors.ts";
import { RouteName } from "../router/route-names.ts";

const actions: Record<SelfErrorCategory, readonly SelfErrorAction[]> = {
  CREDENTIAL: ["CHECK_KEYS", "CONTACT_ADMIN"], ACCESS: ["VIEW_MODELS", "CONTACT_ADMIN"],
  LIMIT: ["WAIT_AND_RETRY", "CONTACT_ADMIN"], BALANCE: ["VIEW_CREDIT", "CONTACT_ADMIN"],
  REQUEST: ["CHECK_REQUEST", "VIEW_MODELS", "CONTACT_ADMIN"],
  UPSTREAM_TIMEOUT: ["WAIT_AND_RETRY", "CONTACT_ADMIN"], UPSTREAM_LIMIT: ["WAIT_AND_RETRY", "CONTACT_ADMIN"],
  UPSTREAM: ["CONTACT_ADMIN"], GATEWAY: ["CONTACT_ADMIN"], CANCELLED: ["CHECK_REQUEST", "CONTACT_ADMIN"],
};
const categories = Object.keys(actions) as SelfErrorCategory[];

/** Use only codes in the retained, owned DTO. Never read its description. */
export function selfHistoricalError(value: unknown): { category: SelfErrorCategory; actions: SelfErrorAction[] } {
  if (!value || typeof value !== "object") return { category: "GATEWAY", actions: ["CONTACT_ADMIN"] };
  const raw = value as { category?: unknown; actions?: unknown };
  const category = categories.includes(raw.category as SelfErrorCategory) ? raw.category as SelfErrorCategory : "GATEWAY";
  const allowed = actions[category];
  const rawActions = raw.actions;
  const selected = Array.isArray(rawActions) ? allowed.filter((code) => rawActions.includes(code)) : [];
  return { category, actions: selected.length ? selected : ["CONTACT_ADMIN"] };
}

/** A browser-session failure does not imply that the User's proxy Key failed. */
export function selfQueryReason(value: unknown): SelfQueryReason {
  if (!value || typeof value !== "object") return "UNAVAILABLE";
  const raw = value as { code?: unknown; status?: unknown; response?: { status?: unknown; data?: { code?: unknown } } };
  const code = raw.response ? raw.response.data?.code : raw.code;
  switch (code) {
    case 1400: case 1412: return "INVALID";
    case 1410: return "CREDENTIAL";
    case 1411: return "ACCESS";
    case 1424: return "NOT_FOUND";
    case 1413: case 1426: return "BUSY";
    case 1427: return "TIMEOUT";
    default: break;
  }
  // Known unknown envelopes stay generic even if their text resembles a code.
  if (code !== undefined) return "UNAVAILABLE";
  const status = raw.response?.status ?? raw.status;
  if (status === 401) return "CREDENTIAL";
  if (status === 403) return "ACCESS";
  if (status === 404) return "NOT_FOUND";
  if (status === 429) return "BUSY";
  return "UNAVAILABLE";
}

export function selfQueryActions(reason: SelfQueryReason): readonly SelfErrorAction[] {
  return reason === "BUSY" || reason === "TIMEOUT" ? ["WAIT_AND_RETRY", "CONTACT_ADMIN"] : ["CONTACT_ADMIN"];
}

/** Routes are local constants, never server-supplied URLs or commands. */
export function selfErrorDestination(action: SelfErrorAction): string | null {
  if (action === "CHECK_KEYS") return RouteName.SelfKeys;
  if (action === "VIEW_MODELS") return RouteName.SelfModels;
  if (action === "VIEW_CREDIT") return RouteName.SelfCredit;
  return null;
}

/** Callers must supply an associated owned summary ID, not a URL guess. */
export function selfAssociatedRequestId(value: unknown): string | null {
  return typeof value === "string" && /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(value)
    ? value : null;
}
