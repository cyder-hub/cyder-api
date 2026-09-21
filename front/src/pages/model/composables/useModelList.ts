import { computed, onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";

import { getRateCardList } from "@/services/rateCards";
import { useModelStore } from "@/store/modelStore";
import { useLogicalModelStore } from "@/store/logicalModelStore";
import type { ModelSummaryCard } from "../types";
import { buildModelPageState } from "./modelViewModel";

export { buildModelPageState } from "./modelViewModel";

export function useModelList() {
  const { t } = useI18n();
  const modelStore = useModelStore();
  const logicalModelStore = useLogicalModelStore();
  const query = ref("");
  const providerFilter = ref("ALL");
  const capabilityFilter = ref("ALL");
  const enabledFilter = ref("ALL");
  const modelPageState = computed(() => {
    const base = buildModelPageState(modelStore.models, query.value);
    const filteredItems = base.filteredItems.filter((model) => {
      if (providerFilter.value !== "ALL" && String(model.provider_id) !== providerFilter.value) return false;
      if (
        capabilityFilter.value !== "ALL" &&
        !model.capabilities.includes(capabilityFilter.value as never)
      ) return false;
      if (enabledFilter.value === "ENABLED" && !model.is_enabled) return false;
      if (enabledFilter.value === "DISABLED" && model.is_enabled) return false;
      return true;
    });
    return {
      filteredItems,
      isPageEmpty: base.isPageEmpty,
      isSearchEmpty: !base.isPageEmpty && filteredItems.length === 0,
    };
  });

  const providerOptions = computed(() =>
    Array.from(
      new Map(
        modelStore.models.map((model) => [
          model.provider_id,
          { value: String(model.provider_id), label: model.provider_name },
        ]),
      ).values(),
    ).sort((left, right) => left.label.localeCompare(right.label)),
  );
  const rateCardNameById = ref(new Map<number, string>());
  const logicalNamesByModelId = computed(() => {
    const map = new Map<number, string[]>();
    for (const logical of logicalModelStore.items) {
      const names = map.get(logical.target_model_id) ?? [];
      names.push(logical.public_name);
      map.set(logical.target_model_id, names);
    }
    return map;
  });

  const summaryCards = computed<ModelSummaryCard[]>(() => {
    const total = modelStore.models.length;
    const enabled = modelStore.models.filter((item) => item.is_enabled).length;
    const providers = new Set(modelStore.models.map((item) => item.provider_id)).size;
    const mapped = modelStore.models.filter((item) => item.upstream_model_name).length;

    return [
      { key: "total", label: t("modelPage.summary.total"), value: total },
      { key: "enabled", label: t("modelPage.summary.enabled"), value: enabled },
      { key: "providers", label: t("modelPage.summary.providers"), value: providers },
      { key: "mapped", label: t("modelPage.summary.mapped"), value: mapped },
    ];
  });

  const loadRateCardNames = async () => {
    try {
      const cards = await getRateCardList();
      rateCardNameById.value = new Map(
        cards.map((card) => [card.id, card.name]),
      );
    } catch (err: unknown) {
      console.error("Failed to load Rate Card names:", err);
    }
  };

  const loadData = async () => {
    await Promise.all([
      (async () => {
        try {
          await Promise.all([
            modelStore.fetchModels(),
            logicalModelStore.fetchList(),
          ]);
        } catch (err: unknown) {
          console.error("Failed to load model summaries:", err);
        }
      })(),
      loadRateCardNames(),
    ]);
  };

  onMounted(() => {
    void loadData();
  });

  return {
    query,
    providerFilter,
    capabilityFilter,
    enabledFilter,
    providerOptions,
    logicalNamesByModelId,
    rateCardNameById,
    modelStore,
    modelPageState,
    summaryCards,
    loadData,
  };
}
