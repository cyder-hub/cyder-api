import { computed, ref, watch, type Ref } from "vue";
import { useI18n } from "vue-i18n";

import * as requestPatchService from "@/services/requestPatch";
import { normalizeError } from "@/utils/error";
import type {
  ModelSourceConfigSummary,
  RequestPatchEvaluation,
  RequestPatchMutationApplyPayload,
  RequestPatchMutationPreview,
  RequestPatchMutationPreviewPayload,
  RequestPatchVariantAggregate,
  UpstreamSource,
} from "@/services/types";

export interface ModelRequestPatchSourceState {
  source: UpstreamSource;
  sourceVariants: RequestPatchVariantAggregate[];
  modelVariants: RequestPatchVariantAggregate[];
  evaluations: Record<string, RequestPatchEvaluation>;
}

export function useModelRequestPatch(
  modelId: Ref<number | null>,
  providerId: Ref<number | null>,
  sources: Ref<UpstreamSource[]>,
  sourceConfig: Ref<ModelSourceConfigSummary | null>,
) {
  const { t } = useI18n();
  const isLoading = ref(false);
  const isRefreshing = ref(false);
  const loadError = ref<string | null>(null);
  const overviewVariants = ref<RequestPatchVariantAggregate[]>([]);
  const sourceStates = ref<ModelRequestPatchSourceState[]>([]);

  const visibleSources = computed(() => {
    return sources.value.filter((source) => source.deleted_at === null);
  });

  const refresh = async () => {
    if (!modelId.value || !providerId.value) {
      sourceStates.value = [];
      overviewVariants.value = [];
      return;
    }

    loadError.value = null;
    if (sourceStates.value.length === 0) isLoading.value = true;
    else isRefreshing.value = true;

    try {
      const overview = await requestPatchService.listModelRequestPatchOverview(modelId.value);
      overviewVariants.value = overview.variants;
      const modelBySource = new Map<number, RequestPatchVariantAggregate[]>();
      for (const item of overview.variants) {
        const sourceId = item.variant.source_id;
        const list = modelBySource.get(sourceId) ?? [];
        list.push(item);
        modelBySource.set(sourceId, list);
      }

      sourceStates.value = await Promise.all(
        visibleSources.value.map(async (source) => {
          const [sourceList, modelList] = await Promise.all([
            requestPatchService.listSourceRequestPatchVariants(providerId.value!, source.id),
            requestPatchService.listModelSourceRequestPatchVariants(modelId.value!, source.id),
          ]);
          const modelVariants = modelBySource.get(source.id) ?? modelList.variants;
          const suffixes = new Set<string>();
          for (const item of [...sourceList.variants, ...modelVariants]) {
            if (item.variant.current_suffix !== null) {
              suffixes.add(item.variant.current_suffix);
            }
          }
          const evaluations: Record<string, RequestPatchEvaluation> = {};
          evaluations.base = (
            await requestPatchService.explainModelSourceRequestPatchVariants(
              modelId.value!,
              source.id,
            )
          ).evaluation;
          await Promise.all(
            [...suffixes].map(async (suffix) => {
              evaluations[suffix] = (
                await requestPatchService.explainModelSourceRequestPatchVariants(
                  modelId.value!,
                  source.id,
                  suffix,
                )
              ).evaluation;
            }),
          );
          return {
            source,
            sourceVariants: sourceList.variants,
            modelVariants,
            evaluations,
          };
        }),
      );
    } catch (error: unknown) {
      loadError.value = normalizeError(error, t("common.unknownError")).message;
    } finally {
      isLoading.value = false;
      isRefreshing.value = false;
    }
  };

  const previewMutation = (
    sourceId: number,
    payload: RequestPatchMutationPreviewPayload,
  ): Promise<RequestPatchMutationPreview> =>
    requestPatchService.previewModelSourceRequestPatchMutation(
      modelId.value!,
      sourceId,
      payload,
    );

  const applyMutation = async (
    sourceId: number,
    intent: RequestPatchMutationPreviewPayload,
    preview: RequestPatchMutationPreview,
    expectedRevision?: number,
  ): Promise<void> => {
    const common = {
      contract_version: preview.impact.contract_version,
      state_fingerprint: preview.state_fingerprint,
    } as const;
    let payload: RequestPatchMutationApplyPayload;
    if (intent.operation === "DELETE") {
      if (expectedRevision === undefined) throw new Error("DELETE apply requires expected_revision");
      payload = { ...intent, expected_revision: expectedRevision, ...common };
    } else {
      payload = {
        ...intent,
        variant_id:
          intent.operation === "CREATE"
            ? preview.impact.root.id
            : intent.variant_id,
        ...common,
      };
    }
    await requestPatchService.applyModelSourceRequestPatchMutation(
      modelId.value!,
      sourceId,
      payload,
    );
    await refresh();
  };

  watch([modelId, providerId, sources, sourceConfig], () => {
    void refresh();
  }, { deep: true, immediate: true });

  return {
    isLoading,
    isRefreshing,
    loadError,
    overviewVariants,
    sourceStates,
    visibleSources,
    refresh,
    previewMutation,
    applyMutation,
  };
}
