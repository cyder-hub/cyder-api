import { ref } from "vue";
import { currentAccountGeneration, onAccountScopeChange, type AccountSubject } from "../../services/accountScope.ts";
import { mayPerformUserOperation } from "../../router/management-permissions.ts";
import type { ExpectedUserSecurityRevisions, User, UserSecurityMutationResult } from "../../services/types/users.ts";

export type UserSecurityAction = "role" | "totp";
export type UserSecurityNotice = "changed" | "noop" | "conflict" | "verification" | "committed" | "unknown" | "unavailable" | "passwordRequired";
type Target = Pick<User, "id" | "role" | "revision" | "credential_revision" | "has_password">;
interface Dependencies {
  actor: () => AccountSubject | null;
  target: () => Target | null;
  confirm: (action: UserSecurityAction, role?: "manager" | "user") => Promise<boolean>;
  changeRole: (id: number, role: "manager" | "user", expected: ExpectedUserSecurityRevisions) => Promise<UserSecurityMutationResult>;
  clearTotp: (id: number, expected: ExpectedUserSecurityRevisions) => Promise<UserSecurityMutationResult>;
  refresh: (id: number) => Promise<void>;
  clearApproval: () => void;
  cancelled: (cause: unknown) => boolean;
}

function errorCode(cause: unknown): number | null {
  if (typeof cause !== "object" || !cause || !("response" in cause)) return null;
  const value = (cause as { response?: { data?: { code?: unknown } } }).response?.data?.code;
  return typeof value === "number" ? value : null;
}

export function createUserSecurityActions(deps: Dependencies) {
  const busy = ref(false);
  const notice = ref<UserSecurityNotice | null>(null);
  const inspectionRequired = ref(false);
  let disposed = false;
  let incarnation = 0;
  function reset(): void {
    incarnation += 1;
    busy.value = false;
    notice.value = null;
    inspectionRequired.value = false;
    deps.clearApproval();
  }

  async function inspect(): Promise<void> {
    const target = deps.target();
    if (!target || disposed || busy.value || !mayPerformUserOperation(deps.actor(), "USER_MANAGEMENT")) return;
    const generation = currentAccountGeneration();
    const started = incarnation;
    busy.value = true;
    try {
      await deps.refresh(target.id);
      if (!disposed && generation === currentAccountGeneration() && started === incarnation && deps.target()?.id === target.id) {
        inspectionRequired.value = false;
      }
    } catch {
      if (!disposed && generation === currentAccountGeneration() && started === incarnation) {
        notice.value = "unavailable";
        inspectionRequired.value = true;
      }
    } finally {
      if (!disposed && started === incarnation) busy.value = false;
    }
  }

  async function execute(action: UserSecurityAction, role?: "manager" | "user"): Promise<void> {
    const target = deps.target();
    const operation = action === "role" ? "USER_ROLE_CHANGE" : "USER_TOTP_CLEAR";
    if (disposed || busy.value || inspectionRequired.value || !target || target.role === "admin"
      || !mayPerformUserOperation(deps.actor(), operation) || (action === "role" && !role)) return;
    if (action === "role" && role === "manager" && !target.has_password) {
      notice.value = "passwordRequired";
      return;
    }
    const generation = currentAccountGeneration();
    const started = incarnation;
    const id = target.id;
    const expected = { expected_revision: target.revision, expected_credential_revision: target.credential_revision };
    const current = () => !disposed && started === incarnation && generation === currentAccountGeneration()
      && deps.target()?.id === id && mayPerformUserOperation(deps.actor(), operation);
    busy.value = true;
    notice.value = null;
    try {
      if (!(await deps.confirm(action, role)) || !current()) return;
      const result = action === "role"
        ? await deps.changeRole(id, role!, expected) : await deps.clearTotp(id, expected);
      if (!current()) return;
      if (result.user_id !== id) throw new Error("security result owner differs");
      notice.value = result.changed ? "changed" : "noop";
      try { await deps.refresh(id); }
      catch { if (current()) inspectionRequired.value = true; }
    } catch (cause) {
      if (!current() || deps.cancelled(cause)) return;
      const code = errorCode(cause);
      deps.clearApproval();
      if (code === 1541) {
        notice.value = "conflict";
        try { await deps.refresh(id); }
        catch { if (current()) inspectionRequired.value = true; }
      } else if (code !== null && code >= 1400 && code < 1500) {
        notice.value = "verification";
      } else {
        notice.value = code === 1544 ? "committed" : code === 1546 ? "unavailable" : "unknown";
        inspectionRequired.value = true;
      }
    } finally {
      if (current()) busy.value = false;
    }
  }

  function dispose(): void { disposed = true; reset(); stopScope(); }
  const stopScope = onAccountScopeChange(dispose);
  return { busy, notice, inspectionRequired, execute, inspect, reset, dispose };
}
