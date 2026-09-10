import { computed, reactive, ref, watch, type Ref } from "vue";
import { useI18n } from "vue-i18n";

import * as providerService from "@/services/providers";
import { confirm, toastController } from "@/services/uiFeedback";
import type { SourceImpactAction, SourceImpactReport, UpstreamSource } from "@/services/types";
import type { EditingProviderData, EditingProviderSource } from "../types";
import { summarizeSourceImpact } from "./sourceImpactViewModel";
import { usePublicNameDialog } from "@/composables/usePublicNameDialog";
import {
  applySourceProfileDefaults,
  buildSourceCreatePayload,
  buildSourceUpdatePayload,
  createProviderSourceDraft,
  normalizeSourceReportedCostProfile,
  sourceBaseUrlMayBeEmpty,
  type ProviderSourceDraft,
} from "./sourceProfileContract";

export { providerProfileTypes } from "./sourceProfileContract";

const mapSource = (source: UpstreamSource): EditingProviderSource => ({ ...source });

export function useProviderSources(editingData: Ref<EditingProviderData>) {
  const { t } = useI18n();
  const isDrawerOpen = ref(false);
  const editingSourceId = ref<number | null>(null);
  const isSaving = ref(false);
  const saveError = ref("");
  const busySourceId = ref<number | null>(null);
  const draft = reactive<ProviderSourceDraft>(createProviderSourceDraft());

  const isEditing = computed(() => editingSourceId.value !== null);
  const editingSource = computed(() =>
    editingSourceId.value === null
      ? null
      : editingData.value.upstream_sources.find(
          (source) => source.id === editingSourceId.value,
        ) ?? null,
  );

  const sourceTarget = (source: Pick<UpstreamSource, "id" | "profile_type">) =>
    `${source.profile_type} · #${source.id}`;

  const confirmSourceAction = async (
    source: EditingProviderSource,
    action: SourceImpactAction,
    titleKey: string,
    fallbackDescriptionKey: string,
  ) => {
    const target = sourceTarget(source);
    try {
      const report: SourceImpactReport = await providerService.previewProviderSourceImpact(
        editingData.value.id as number,
        source.id,
        action,
      );
      const summary = summarizeSourceImpact(report);
      const protocolDetails = summary.protocolLines
        .map(
          (protocol) =>
            `${protocol.downstream_protocol}: ${protocol.selection_changed_count}/${protocol.would_become_unselectable_count}`,
        )
        .join(" · ");
      return confirm({
        title: t(titleKey, { target }),
        description: t("providerEditPage.sources.impactDescription", {
          changed: summary.selectionChangedCount,
          unselectable: summary.wouldBecomeUnselectableCount,
          inheritAll: report.inherit_all_model_count,
          explicit: report.explicit_binding_model_count,
          defaults: report.explicit_default_model_count,
          protocols: protocolDetails,
        }),
      });
    } catch (error) {
      toastController.warn(
        t("providerEditPage.sources.impactUnavailable", {
          error: (error as Error).message || t("common.unknownError"),
        }),
      );
      return confirm({
        title: t(titleKey, { target }),
        description: t(fallbackDescriptionKey, { target }),
      });
    }
  };

  const syncSources = (sources: UpstreamSource[]) => {
    editingData.value.upstream_sources = sources.map(mapSource);
  };

  const refreshSources = async () => {
    if (!editingData.value.id) return;
    const detail = await providerService.getProviderDetail(editingData.value.id);
    editingData.value.is_enabled = detail.provider.is_enabled;
    editingData.value.revision = detail.provider.revision;
    editingData.value.credential_selection_mode = detail.provider.credential_selection_mode;
    syncSources(detail.provider.upstream_sources);

    const sourceSummaries = new Map(
      detail.models.map((model) => [model.model.id, model.source_config]),
    );
    for (const model of editingData.value.models) {
      if (model.id === null) continue;
      const sourceConfig = sourceSummaries.get(model.id);
      if (sourceConfig) {
        model.source_config = sourceConfig;
      }
    }
  };

  const recoverAfterMutationFailure = () => refreshSources().catch(() => undefined);
  const sourceDeletionMutation = usePublicNameDialog(refreshSources);

  const closeDrawer = () => {
    isDrawerOpen.value = false;
    editingSourceId.value = null;
    saveError.value = "";
    Object.assign(draft, createProviderSourceDraft());
  };

  const openCreate = () => {
    editingSourceId.value = null;
    saveError.value = "";
    Object.assign(draft, createProviderSourceDraft());
    isDrawerOpen.value = true;
  };

  const openEdit = (source: EditingProviderSource) => {
    editingSourceId.value = source.id;
    saveError.value = "";
    Object.assign(draft, createProviderSourceDraft(source));
    isDrawerOpen.value = true;
  };

  watch(
    () => draft.profile_type,
    (profile, previous) => {
      if (profile !== previous && editingSourceId.value === null) {
        applySourceProfileDefaults(draft, profile);
      }
      normalizeSourceReportedCostProfile(draft);
    },
  );

  const save = async () => {
    const providerId = editingData.value.id;
    if (!providerId) return;
    saveError.value = "";
    if (!sourceBaseUrlMayBeEmpty(draft.profile_type) && !draft.base_url.trim()) {
      saveError.value = t("providerEditPage.sources.baseUrlRequired");
      toastController.warn(saveError.value);
      return;
    }

    const currentSource = editingSource.value;
    const nextIsEnabled = draft.is_default ? true : draft.is_enabled;
    if (currentSource) {
      if (currentSource.is_enabled && !nextIsEnabled) {
        const confirmed = await confirmSourceAction(
          currentSource,
          "DISABLE",
          "providerEditPage.sources.confirmDisable",
          "providerEditPage.sources.confirmDisableFallback",
        );
        if (!confirmed) return;
      }
      if (currentSource.is_default !== draft.is_default) {
        const action: SourceImpactAction = draft.is_default
          ? "SET_DEFAULT"
          : "UNSET_DEFAULT";
        const confirmed = await confirmSourceAction(
          currentSource,
          action,
          draft.is_default
            ? "providerEditPage.sources.confirmSetDefault"
            : "providerEditPage.sources.confirmUnsetDefault",
          draft.is_default
            ? "providerEditPage.sources.confirmSetDefaultFallback"
            : "providerEditPage.sources.confirmUnsetDefaultFallback",
        );
        if (!confirmed) return;
      }
    }

    isSaving.value = true;
    try {
      if (editingSourceId.value === null) {
        const createdSource = await providerService.createProviderSource(providerId, {
          ...buildSourceCreatePayload(draft),
          is_enabled: nextIsEnabled,
          // A newly-created Source has no stable ID until the create commits.
          // Keep it non-default so the default mutation can be previewed against
          // the committed Source before it can demote the current default.
          is_default: false,
        });
        await refreshSources();

        if (draft.is_default) {
          const confirmed = await confirmSourceAction(
            createdSource,
            "SET_DEFAULT",
            "providerEditPage.sources.confirmSetDefault",
            "providerEditPage.sources.confirmSetDefaultFallback",
          );
          if (confirmed) {
            await providerService.updateProvider(providerId, {
              expected_revision: editingData.value.revision,
              name: editingData.value.name,
              is_enabled: editingData.value.is_enabled,
              credential_selection_mode: editingData.value.credential_selection_mode,
              default_source_id: createdSource.id,
            });
            await refreshSources();
          }
        }
      } else {
        if (!currentSource) {
          throw new Error("Source disappeared before update");
        }
        await providerService.updateProviderSource(providerId, editingSourceId.value, {
          expected_revision: currentSource.revision,
          ...buildSourceUpdatePayload(draft),
          is_enabled: nextIsEnabled,
        });
        await refreshSources();
      }
      toastController.success(
        t(
          editingSourceId.value === null
            ? "providerEditPage.sources.createSuccess"
            : "providerEditPage.sources.updateSuccess",
        ),
      );
      closeDrawer();
    } catch (error) {
      await recoverAfterMutationFailure();
      saveError.value = t("providerEditPage.sources.saveFailed", {
        error: (error as Error).message || t("common.unknownError"),
      });
      toastController.error(
        saveError.value,
      );
    } finally {
      isSaving.value = false;
    }
  };

  const updateSourceState = async (
    source: EditingProviderSource,
    payload: { is_enabled?: boolean },
  ) => {
    const providerId = editingData.value.id;
    if (!providerId || busySourceId.value !== null) return;
    if (payload.is_enabled === false) {
      const confirmed = await confirmSourceAction(
        source,
        "DISABLE",
        "providerEditPage.sources.confirmDisable",
        "providerEditPage.sources.confirmDisableFallback",
      );
      if (!confirmed) return;
    }
    busySourceId.value = source.id;
    try {
      await providerService.updateProviderSource(providerId, source.id, {
        expected_revision: source.revision,
        ...payload,
      });
      await refreshSources();
    } catch (error) {
      await recoverAfterMutationFailure();
      toastController.error(
        t("providerEditPage.sources.saveFailed", {
          error: (error as Error).message || t("common.unknownError"),
        }),
      );
    } finally {
      busySourceId.value = null;
    }
  };

  const toggleEnabled = (source: EditingProviderSource) =>
    updateSourceState(source, { is_enabled: !source.is_enabled });

  const toggleDefault = async (source: EditingProviderSource) => {
    const action: SourceImpactAction = source.is_default ? "UNSET_DEFAULT" : "SET_DEFAULT";
    const confirmed = await confirmSourceAction(
      source,
      action,
      source.is_default
        ? "providerEditPage.sources.confirmUnsetDefault"
        : "providerEditPage.sources.confirmSetDefault",
      source.is_default
        ? "providerEditPage.sources.confirmUnsetDefaultFallback"
        : "providerEditPage.sources.confirmSetDefaultFallback",
    );
    if (!confirmed) return;
    if (!source.is_default && !source.is_enabled) {
      await updateSourceState(source, { is_enabled: true });
      await refreshSources();
    }
    await providerService.updateProvider(editingData.value.id as number, {
      expected_revision: editingData.value.revision,
      name: editingData.value.name,
      is_enabled: editingData.value.is_enabled,
      credential_selection_mode: editingData.value.credential_selection_mode,
      default_source_id: source.is_default ? null : source.id,
    });
    await refreshSources();
  };

  const deleteSource = async (source: EditingProviderSource) => {
    const providerId = editingData.value.id;
    if (!providerId || busySourceId.value !== null) return;
    await sourceDeletionMutation.show({
      title: t("providerEditPage.sources.confirmDelete", {
        target: sourceTarget(source),
      }),
      description: t("providerEditPage.sources.deleteImpactDescription"),
      confirmLabel: t("providerEditPage.sources.deleteAction"),
      classification: "DESTRUCTIVE",
      preview: async () => {
        const report = await providerService.previewProviderSourceDeletion(
          providerId,
          source.id,
        );
        if (!report.public_name_impact || !report.state_fingerprint) {
          throw new Error(t("providerEditPage.sources.deletePreviewInvalid"));
        }
        return {
          impact: report.public_name_impact,
          state_fingerprint: report.state_fingerprint,
        };
      },
      apply: (preview) =>
        providerService.applyProviderSourceDeletion(providerId, source.id, {
          contract_version: preview.impact.contract_version,
          state_fingerprint: preview.state_fingerprint,
        }),
      onApplied: () => {
        toastController.success(t("providerEditPage.sources.deleteSuccess"));
      },
      onCommitted: () => {
        toastController.warn(
          t("publicNameImpact.committedTitle"),
          t("publicNameImpact.committedDescription"),
        );
      },
    });
  };

  return {
    draft,
    editingSource,
    editingSourceId,
    isDrawerOpen,
    isEditing,
    isSaving,
    saveError,
    sourceDeletionMutation,
    busySourceId,
    closeDrawer,
    deleteSource,
    openCreate,
    openEdit,
    save,
    sourceTarget,
    toggleDefault,
    toggleEnabled,
  };
}
