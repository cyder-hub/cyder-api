import { ref } from "vue";
import { currentAccountGeneration, onAccountScopeChange } from "../../services/accountScope.ts";
import type { UserGroupMembership, UserGroupState } from "../../services/types/userGroups.ts";
import { isRevisionConflict } from "./groupState.ts";

interface Dependencies {
  membership: (id: number, signal: AbortSignal) => Promise<UserGroupMembership>;
  groups: (signal: AbortSignal) => Promise<UserGroupState[]>;
  patch: (id: number, addIds: number[], removeIds: number[]) => Promise<UserGroupMembership>;
  confirm: () => Promise<boolean>;
  notify: (outcome: "saved" | "conflict" | "failed") => void;
}

export function createGroupMembershipState(userId: () => number, deps: Dependencies) {
  const membership = ref<UserGroupMembership | null>(null);
  const groups = ref<UserGroupState[]>([]);
  const selected = ref<number[]>([]);
  const open = ref(false);
  const busy = ref(false);
  const loading = ref(true);
  const error = ref(false);
  let controller: AbortController | null = null;
  let disposed = false;
  let incarnation = 0;
  let editBaseline: number[] | null = null;

  function reset(): void {
    incarnation += 1;
    controller?.abort();
    membership.value = null;
    editBaseline = null;
    groups.value = [];
    selected.value = [];
    open.value = false;
    busy.value = false;
    loading.value = false;
    error.value = false;
  }

  async function load(): Promise<void> {
    if (disposed) return;
    controller?.abort();
    const request = new AbortController();
    controller = request;
    const target = userId();
    const generation = currentAccountGeneration();
    loading.value = true;
    error.value = false;
    const current = () => !disposed && !request.signal.aborted && target === userId()
      && generation === currentAccountGeneration();
    try {
      const [next, nextGroups] = await Promise.all([deps.membership(target, request.signal), deps.groups(request.signal)]);
      if (!current()) return;
      if (next.user_id !== target) throw new Error("membership owner differs");
      membership.value = next;
      groups.value = nextGroups;
    } catch {
      if (current()) error.value = true;
    } finally {
      if (current()) loading.value = false;
    }
  }

  function beginEdit(): void {
    if (!membership.value || loading.value || error.value) return;
    editBaseline = [...membership.value.group_ids];
    selected.value = [...editBaseline];
    open.value = true;
  }

  async function save(): Promise<void> {
    const target = membership.value;
    if (disposed || !target || busy.value || loading.value || error.value) return;
    const ids = [...selected.value];
    const generation = currentAccountGeneration();
    const started = incarnation;
    const current = () => !disposed && started === incarnation && target.user_id === userId()
      && generation === currentAccountGeneration();
    busy.value = true;
    try {
      if (!(await deps.confirm()) || !current()) return;
      const original = new Set(editBaseline ?? target.group_ids);
      const requested = new Set(ids);
      const updated = await deps.patch(target.user_id, ids.filter(id => !original.has(id)), [...original].filter(id => !requested.has(id)));
      if (!current()) return;
      if (updated.user_id !== target.user_id) throw new Error("membership owner differs");
      membership.value = updated;
      editBaseline = [...updated.group_ids];
      selected.value = [...updated.group_ids];
      open.value = false;
      deps.notify("saved");
    } catch (cause) {
      if (!current()) return;
      if (isRevisionConflict(cause)) {
        open.value = false;
        await load();
        if (current()) deps.notify("conflict");
      } else deps.notify("failed");
    } finally {
      if (current()) busy.value = false;
    }
  }

  function dispose(): void { disposed = true; reset(); stopScope(); }
  const stopScope = onAccountScopeChange(dispose);
  return { membership, groups, selected, open, busy, loading, error, load, beginEdit, save, reset, dispose };
}
