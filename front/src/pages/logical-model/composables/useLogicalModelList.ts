import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";

import { useLogicalModelStore } from "@/store/logicalModelStore";
import { buildLogicalModelPageState } from "./logicalModelViewModel";

export function useLogicalModelList() {
  const logicalModelStore = useLogicalModelStore();
  const query = ref("");
  let searchTimer: ReturnType<typeof setTimeout> | null = null;

  const pageState = computed(() =>
    buildLogicalModelPageState(logicalModelStore.items, query.value),
  );

  async function loadList(): Promise<void> {
    try {
      await logicalModelStore.fetchList({ q: query.value.trim() || undefined });
    } catch (error) {
      console.error("Failed to load Logical Models:", error);
    }
  }

  async function loadTargets(): Promise<void> {
    try {
      await logicalModelStore.fetchTargets();
    } catch (error) {
      console.error("Failed to load Logical Model targets:", error);
    }
  }

  async function refresh(): Promise<void> {
    await Promise.all([loadList(), loadTargets()]);
  }

  watch(query, () => {
    if (searchTimer) clearTimeout(searchTimer);
    searchTimer = setTimeout(() => {
      void loadList();
    }, 250);
  });

  onMounted(() => {
    void refresh();
  });

  onBeforeUnmount(() => {
    if (searchTimer) clearTimeout(searchTimer);
  });

  return {
    logicalModelStore,
    query,
    pageState,
    loadList,
    loadTargets,
    refresh,
  };
}
