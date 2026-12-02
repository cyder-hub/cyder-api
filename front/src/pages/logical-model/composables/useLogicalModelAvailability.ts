import { RouteName } from "@/router/route-names";
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { useRoute, useRouter, type LocationQueryRaw } from "vue-router";

import * as logicalModelService from "@/services/logicalModels";
import type { LogicalModelAvailabilityData } from "@/services/types";
import { normalizeLogicalModelError } from "./logicalModelErrors";
import {
  buildClosedLogicalAvailabilityQuery,
  buildLogicalAvailabilityApiKeyQuery,
  buildOpenLogicalAvailabilityQuery,
  parseLogicalAvailabilityRoute,
} from "./logicalAvailabilityRoute";

export function useLogicalModelAvailability(loadFailureMessage: () => string, canSelectKey: () => boolean) {
  const route = useRoute();
  const router = useRouter();
  const data = ref<LogicalModelAvailabilityData | null>(null);
  const loading = ref(false);
  const error = ref<string | null>(null);
  let requestSequence = 0;

  const routeState = computed(() => {
    const parsed = parseLogicalAvailabilityRoute(route.query);
    return canSelectKey() ? parsed : { ...parsed, apiKeyId: null };
  });
  const open = computed(() => routeState.value.logicalModelId !== null);
  const stale = computed(() => loading.value && data.value !== null);

  async function load(): Promise<void> {
    const { logicalModelId, apiKeyId } = routeState.value;
    if (logicalModelId === null) return;
    const sequence = ++requestSequence;
    if (data.value?.logical_model.id !== logicalModelId) data.value = null;
    loading.value = true;
    error.value = null;
    try {
      const next = await logicalModelService.getLogicalModelAvailability(
        logicalModelId,
        apiKeyId,
      );
      if (sequence === requestSequence) data.value = next;
    } catch (loadError) {
      if (sequence === requestSequence) {
        error.value = normalizeLogicalModelError(
          loadError,
          loadFailureMessage(),
        ).message;
      }
    } finally {
      if (sequence === requestSequence) loading.value = false;
    }
  }

  async function openDrawer(logicalModelId: number): Promise<void> {
    await router.push({
      name: RouteName.LogicalModel,
      query: buildOpenLogicalAvailabilityQuery(route.query, logicalModelId) as LocationQueryRaw,
    });
  }

  async function closeDrawer(): Promise<void> {
    ++requestSequence;
    await router.replace({
      name: RouteName.LogicalModel,
      query: buildClosedLogicalAvailabilityQuery(route.query) as LocationQueryRaw,
    });
  }

  async function selectApiKey(apiKeyId: number | null): Promise<void> {
    if (!canSelectKey()) return;
    await router.push({
      name: RouteName.LogicalModel,
      query: buildLogicalAvailabilityApiKeyQuery(route.query, apiKeyId) as LocationQueryRaw,
    });
  }

  watch(
    () => [routeState.value.logicalModelId, routeState.value.apiKeyId] as const,
    ([logicalModelId]) => {
      if (logicalModelId === null) {
        ++requestSequence;
        data.value = null;
        error.value = null;
        loading.value = false;
        return;
      }
      void load();
    },
    { immediate: true },
  );

  onBeforeUnmount(() => {
    ++requestSequence;
  });

  return {
    apiKeyId: computed(() => routeState.value.apiKeyId),
    data,
    error,
    load,
    loading,
    open,
    openDrawer,
    closeDrawer,
    selectApiKey,
    stale,
  };
}
