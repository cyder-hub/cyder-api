<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { Download, Loader2 } from "lucide-vue-next";

import PageHeader from "@/components/PageHeader.vue";
import { Button } from "@/components/ui/button";
import { useAppI18n } from "@/i18n";
import * as costAnalysisService from "@/services/costAnalysis";
import { saveCostAnalysisCsv } from "@/services/costAnalysisDownload";
import type { CostAnalysisRequestDetail } from "@/services/types";
import CostAnalysisCharts from "./components/CostAnalysisCharts.vue";
import CostAnalysisOverview from "./components/CostAnalysisOverview.vue";
import CostExportDialog from "./components/CostExportDialog.vue";
import CostFilterPanel from "./components/CostFilterPanel.vue";
import CostFreshnessPanel from "./components/CostFreshnessPanel.vue";
import CostRecoveryDialog from "./components/CostRecoveryDialog.vue";
import CostRequestDrawer from "./components/CostRequestDrawer.vue";
import CostRequestList from "./components/CostRequestList.vue";
import {
  buildCostExplorerViewModel,
  type CostAnalysisClientError,
} from "./composables/costViewModel";
import { useCostExplorerData } from "./composables/useCostExplorerData";
import {
  costAnalysisScopeFromRoute,
  useCostRouteState,
  type CostRoutePatch,
  type CostRouteState,
} from "./composables/useCostRouteState";

const { t } = useAppI18n();
const routeState = useCostRouteState();
const explorer = useCostExplorerData({
  api: costAnalysisService,
  fallbackError: t("common.unknownError"),
});

const exportOpen = ref(false);
const exportState = ref<CostRouteState | null>(null);
const browserExportError = ref("");
const recoveryOpen = ref(false);
const selectedRequest = ref<CostAnalysisRequestDetail | null>(null);
let lastAnalysisSignature = "";
let rebuildPoll: ReturnType<typeof setInterval> | null = null;

function analysisSignature(state: CostRouteState): string {
  return JSON.stringify({
    scope: costAnalysisScopeFromRoute(state),
    interval: state.interval,
    top_n: state.top_n,
  });
}

watch(
  routeState.state,
  (state) => {
    const signature = analysisSignature(state);
    if (signature === lastAnalysisSignature && explorer.status.value?.mode === "READY") {
      void explorer.loadRequestPage(state);
    } else {
      lastAnalysisSignature = signature;
      void explorer.load(state);
    }
  },
  { deep: true, immediate: true },
);

watch(
  () => explorer.status.value?.mode,
  (mode) => {
    if (rebuildPoll) {
      clearInterval(rebuildPoll);
      rebuildPoll = null;
    }
    if (mode === "REBUILDING") {
      rebuildPoll = setInterval(() => void explorer.load(routeState.state.value), 3_000);
    }
  },
  { immediate: true },
);

onBeforeUnmount(() => {
  if (rebuildPoll) clearInterval(rebuildPoll);
});

const viewModel = computed(() =>
  explorer.status.value
    ? buildCostExplorerViewModel(explorer.status.value, explorer.query.value)
    : null,
);

const analysisEnabled = computed(
  () => explorer.status.value?.mode === "READY",
);

function errorText(error: CostAnalysisClientError | null): string | null {
  if (!error) return null;
  if (error.scope_too_large) return t("costPage.errors.scopeTooLarge");
  if (error.projection_unavailable) return t("costPage.errors.projectionUnavailable");
  if (error.export_too_large) return t("costPage.errors.exportTooLarge");
  if (error.rebuild_in_progress) return t("costPage.errors.rebuildInProgress");
  if (error.amount_out_of_range) return t("costPage.errors.amountOutOfRange");
  return error.message;
}

async function applyFilters(patch: CostRoutePatch): Promise<void> {
  selectedRequest.value = null;
  await routeState.replace(patch);
}

function selectCurrency(currencyCode: string): void {
  void applyFilters({ filters: { currency_code: currencyCode } });
}

function retryAnalysis(): void {
  lastAnalysisSignature = "";
  void explorer.load(routeState.state.value);
}

function openExport(): void {
  const current = routeState.state.value;
  exportState.value = {
    ...current,
    range: { ...current.range },
    filters: { ...current.filters },
  };
  exportOpen.value = true;
  browserExportError.value = "";
  explorer.clearExport();
  void explorer.previewExport(exportState.value);
}

async function confirmExport(): Promise<void> {
  if (!exportState.value) return;
  const download = await explorer.downloadExport(exportState.value);
  if (!download) return;
  try {
    saveCostAnalysisCsv(download);
    exportOpen.value = false;
    explorer.clearExport();
  } catch {
    browserExportError.value = t("costPage.export.browserSaveFailed");
  }
}

function closeExport(): void {
  exportOpen.value = false;
  exportState.value = null;
  browserExportError.value = "";
  explorer.clearExport();
}

function openRecovery(): void {
  recoveryOpen.value = true;
  explorer.clearRecovery();
  void explorer.previewReconciliation(routeState.state.value);
}

function closeRecovery(): void {
  recoveryOpen.value = false;
  explorer.clearRecovery();
}

async function runReconciliation(): Promise<void> {
  if (await explorer.runReconciliation(routeState.state.value)) {
    lastAnalysisSignature = analysisSignature(routeState.state.value);
  }
}

async function startRebuild(): Promise<void> {
  if (await explorer.startRebuild(routeState.state.value)) {
    recoveryOpen.value = false;
  }
}
</script>

<template>
  <div class="app-page overflow-x-hidden">
    <div class="app-page-shell">
      <PageHeader :title="t('costPage.title')">
        <template #meta>
          <p class="mt-1 max-w-3xl text-sm leading-6 text-gray-500">
            {{ t("costPage.description") }}
          </p>
        </template>
        <template #actions>
          <Button class="w-full sm:w-auto" :disabled="!analysisEnabled || explorer.queryLoading.value || !explorer.query.value" @click="openExport">
            <Loader2 v-if="explorer.exportLoading.value" class="h-4 w-4 animate-spin" />
            <Download v-else class="h-4 w-4" />
            {{ t("costPage.export.action") }}
          </Button>
        </template>
      </PageHeader>

      <CostFreshnessPanel
        :status="explorer.status.value"
        :loading="explorer.statusLoading.value"
        :error="errorText(explorer.statusError.value)"
        @refresh="retryAnalysis"
        @recovery="openRecovery"
      />

      <template v-if="analysisEnabled">
        <CostFilterPanel
          :state="routeState.state.value"
          :facets="explorer.facets.value"
          :loading="explorer.facetsLoading.value"
          :disabled="explorer.statusLoading.value"
          @apply="applyFilters"
        />
        <p v-if="explorer.facetsError.value" class="rounded-lg border border-amber-200 bg-amber-50 px-4 py-3 text-sm text-amber-800" role="alert">
          {{ errorText(explorer.facetsError.value) }}
        </p>

        <CostAnalysisOverview
          :query="explorer.query.value"
          :view-model="viewModel"
          :loading="explorer.queryLoading.value"
          :error="errorText(explorer.queryError.value)"
          @retry="retryAnalysis"
          @currency="selectCurrency"
        />

        <CostAnalysisCharts
          v-if="explorer.query.value && !viewModel?.empty"
          :query="explorer.query.value"
        />

        <CostRequestList
          :response="explorer.requests.value"
          :loading="explorer.requestsLoading.value"
          :error="errorText(explorer.requestsError.value)"
          :current-cursor="routeState.state.value.cursor"
          @retry="explorer.loadRequestPage(routeState.state.value)"
          @open="selectedRequest = $event"
          @first="routeState.replace({ cursor: undefined })"
          @next="routeState.replace({ cursor: $event })"
        />
      </template>

      <div
        v-else-if="explorer.status.value && !explorer.statusLoading.value"
        class="rounded-xl border border-dashed border-gray-200 bg-gray-50 px-5 py-12 text-center text-sm text-gray-600"
      >
        {{ explorer.status.value.mode === "REBUILDING" ? t("costPage.projection.analysisHiddenRebuilding") : t("costPage.projection.analysisHiddenFailed") }}
      </div>
    </div>

    <CostRequestDrawer
      :open="selectedRequest !== null"
      :request="selectedRequest"
      @close="selectedRequest = null"
    />
    <CostExportDialog
      :open="exportOpen"
      :filters="exportState?.filters ?? routeState.state.value.filters"
      :preview="explorer.exportPreview.value"
      :loading="explorer.exportLoading.value"
      :error="browserExportError || errorText(explorer.exportError.value)"
      @close="closeExport"
      @confirm="confirmExport"
    />
    <CostRecoveryDialog
      :open="recoveryOpen"
      :status="explorer.status.value"
      :reconciliation="explorer.reconciliation.value"
      :reconciliation-loading="explorer.reconciliationLoading.value"
      :reconciliation-error="errorText(explorer.reconciliationError.value)"
      :rebuild-loading="explorer.rebuildLoading.value"
      :rebuild-error="errorText(explorer.rebuildError.value)"
      @close="closeRecovery"
      @preview="explorer.previewReconciliation(routeState.state.value)"
      @run="runReconciliation"
      @rebuild="startRebuild"
    />
  </div>
</template>
