import { ref } from "vue";
import { currentAccountGeneration, onAccountScopeChange } from "../../services/accountScope.ts";
import type { GroupUserOption, GroupUserPage } from "../../services/types/userGroups.ts";

export const GROUP_MEMBER_PAGE_SIZE = 25;

export function createGroupMemberPicker(
  list: (limit: number, offset: number, signal: AbortSignal) => Promise<GroupUserPage>,
) {
  const items = ref<GroupUserOption[]>([]);
  const total = ref(0);
  const page = ref(1);
  const selected = ref<GroupUserOption | null>(null);
  const loading = ref(false);
  const error = ref(false);
  const generation = currentAccountGeneration();
  let controller: AbortController | null = null;
  let disposed = false;
  const current = () => !disposed && generation === currentAccountGeneration();

  async function load(nextPage = page.value): Promise<void> {
    if (!current()) return;
    controller?.abort();
    const request = new AbortController();
    controller = request;
    page.value = nextPage;
    selected.value = null;
    items.value = [];
    loading.value = true;
    error.value = false;
    try {
      const result = await list(GROUP_MEMBER_PAGE_SIZE, (nextPage - 1) * GROUP_MEMBER_PAGE_SIZE, request.signal);
      if (!current() || request.signal.aborted) return;
      items.value = result.items;
      total.value = result.total;
    } catch {
      if (current() && !request.signal.aborted) error.value = true;
    } finally {
      if (current() && !request.signal.aborted) loading.value = false;
    }
  }

  function select(value: string): void {
    if (current() && !loading.value) selected.value = items.value.find((item) => String(item.user_id) === value) ?? null;
  }

  function dispose(): void {
    disposed = true;
    controller?.abort();
    items.value = [];
    selected.value = null;
    total.value = 0;
    error.value = false;
    loading.value = false;
    stopScope();
  }
  const stopScope = onAccountScopeChange(dispose);
  return { items, total, page, selected, loading, error, load, select, dispose };
}
