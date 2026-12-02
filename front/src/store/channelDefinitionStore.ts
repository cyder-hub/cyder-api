import { defineStore } from "pinia";
import { computed, ref } from "vue";

import * as providerService from "@/services/providers";
import type { ChannelDefinition, ChannelType } from "@/services/types";
import { normalizeError } from "@/utils/error";
import { currentAccountGeneration } from "@/services/accountScope";

export const useChannelDefinitionStore = defineStore("channel-definitions", () => {
  const definitions = ref<ChannelDefinition[]>([]);
  const loading = ref(false);
  const loaded = ref(false);
  const error = ref<string | null>(null);

  const byType = computed(
    () =>
      new Map<ChannelType, ChannelDefinition>(
        definitions.value.map((definition) => [definition.channel_type, definition]),
      ),
  );

  async function fetchDefinitions(force = false): Promise<ChannelDefinition[]> {
    if (loaded.value && !force) return definitions.value;
    const generation = currentAccountGeneration();
    loading.value = true;
    error.value = null;
    try {
      const result = await providerService.getChannelDefinitions();
      if (generation === currentAccountGeneration()) {
        definitions.value = result;
        loaded.value = true;
      }
      return result;
    } catch (caught) {
      const normalized = normalizeError(caught);
      if (generation === currentAccountGeneration()) error.value = normalized.message;
      throw normalized;
    } finally {
      if (generation === currentAccountGeneration()) loading.value = false;
    }
  }

  function clearSession() {
    definitions.value = [];
    loading.value = false;
    loaded.value = false;
    error.value = null;
  }

  return { definitions, byType, loading, loaded, error, fetchDefinitions, clearSession };
});
