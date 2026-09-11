import { computed, onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";

import { useModelStore } from "@/store/modelStore";
import { useLogicalModelStore } from "@/store/logicalModelStore";
import { useProviderStore } from "@/store/providerStore";
import type { ModelSummaryCard } from "../types";
import { buildModelPageState } from "./modelViewModel";

export { buildModelPageState } from "./modelViewModel";

export function useModelList() {
  const { t } = useI18n();
  const modelStore = useModelStore();
  const logicalModelStore = useLogicalModelStore();
  const providerStore = useProviderStore();
  const query = ref("");
  const providerFilter = ref("ALL");
  const kindFilter = ref("ALL");
  const billingFilter = ref("ALL");
  const sourceFilter = ref("ALL");
  const enabledFilter = ref("ALL");
  const sourceTypesForModel = (model: (typeof modelStore.models)[number]) =>
    model.source_config.source_selection_mode === "INHERIT_ALL"
      ? providerStore.sources
          .filter((source) => source.provider_id === model.provider_id)
          .map((source) => source.profile_type)
      : model.source_config.bindings.map((source) => source.profile_type);

  const modelPageState = computed(() => {
    const base = buildModelPageState(modelStore.models, query.value);
    const filteredItems = base.filteredItems.filter((model) => {
      if (providerFilter.value !== "ALL" && String(model.provider_id) !== providerFilter.value) return false;
      if (kindFilter.value !== "ALL" && model.model_kind !== kindFilter.value) return false;
      if (billingFilter.value !== "ALL" && model.billing_mode !== billingFilter.value) return false;
      if (enabledFilter.value === "ENABLED" && !model.is_enabled) return false;
      if (enabledFilter.value === "DISABLED" && model.is_enabled) return false;
      if (
        sourceFilter.value !== "ALL" &&
        !sourceTypesForModel(model).includes(sourceFilter.value)
      ) return false;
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
  const sourceOptions = computed(() =>
    Array.from(
      new Set(
        providerStore.sources.map((source) => source.profile_type),
      ),
    ).sort(),
  );
  const logicalNamesByModelId = computed(() => {
    const map = new Map<number, string[]>();
    for (const logical of logicalModelStore.items) {
      const names = map.get(logical.target.id) ?? [];
      names.push(logical.logical_model.public_name);
      map.set(logical.target.id, names);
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

  const loadData = async () => {
    try {
      await Promise.all([
        modelStore.fetchModels(),
        logicalModelStore.fetchList(),
        providerStore.fetchProviderSources(),
      ]);
    } catch (err: unknown) {
      console.error("Failed to load model summaries:", err);
    }
  };

  onMounted(() => {
    void loadData();
  });

  return {
    query,
    providerFilter,
    kindFilter,
    billingFilter,
    sourceFilter,
    enabledFilter,
    providerOptions,
    sourceOptions,
    logicalNamesByModelId,
    modelStore,
    modelPageState,
    summaryCards,
    loadData,
  };
}
