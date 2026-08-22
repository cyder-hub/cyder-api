<template>
  <div class="space-y-5 p-4 sm:p-6">
    <div class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
      <div class="min-w-0">
        <h2 class="text-base font-semibold text-gray-900">{{ t("recordPage.payload.title") }}</h2>
        <p class="mt-1 max-w-3xl text-sm leading-6 text-gray-500">
          {{ t("recordPage.payload.workbench.description") }}
        </p>
      </div>
      <div v-if="actualMode" class="flex shrink-0 flex-wrap items-center gap-2">
        <Badge variant="outline" class="font-mono text-[10px]">
          {{ t(`recordPage.payload.actual.modes.${actualMode}`) }}
        </Badge>
        <Badge v-if="actualStatus !== null" variant="secondary" class="font-mono text-[10px]">
          HTTP {{ actualStatus }}
        </Badge>
      </div>
    </div>

    <div v-if="detailLoading && record === null" class="flex items-center justify-center py-16" role="status">
      <Loader2 class="h-5 w-5 animate-spin text-gray-500" aria-hidden="true" />
      <span class="ml-2 text-sm text-gray-500">{{ t("recordPage.detail.loading") }}</span>
    </div>
    <div v-else-if="detailError && record === null" class="border-y border-gray-100 py-10 text-center" role="alert">
      <p class="text-sm font-medium text-gray-700">{{ t("recordPage.detail.errorTitle") }}</p>
      <p class="mt-1 text-sm text-gray-500">{{ detailError }}</p>
      <Button variant="outline" size="sm" class="mt-4" @click="$emit('retry-detail')">
        {{ t("common.retry") }}
      </Button>
    </div>
    <div v-else-if="record?.request.operation === 'MODELS_LIST'" class="flex flex-col items-center justify-center border-y border-gray-100 py-16 text-center">
      <FileX2 class="h-10 w-10 stroke-1 text-gray-400" aria-hidden="true" />
      <p class="mt-4 text-sm font-medium text-gray-700">{{ t("recordPage.payload.modelsNotApplicableTitle") }}</p>
      <p class="mt-1 max-w-lg text-sm leading-6 text-gray-500">{{ t("recordPage.payload.modelsNotApplicableDescription") }}</p>
    </div>
    <div v-else-if="record === null || (metadataLoading && !metadataLoaded)" class="flex items-center justify-center py-16" role="status">
      <Loader2 class="h-5 w-5 animate-spin text-gray-500" aria-hidden="true" />
      <span class="ml-2 text-sm text-gray-500">{{ t("recordPage.payload.loading") }}</span>
    </div>
    <div v-else-if="metadataError && !metadata" class="border-y border-gray-100 py-10 text-center" role="alert">
      <p class="text-sm font-medium text-gray-700">{{ t("recordPage.payload.metadataErrorTitle") }}</p>
      <p class="mt-1 text-sm text-gray-500">{{ metadataError }}</p>
      <Button variant="outline" size="sm" class="mt-4" @click="$emit('retry-metadata')">
        {{ t("common.retry") }}
      </Button>
    </div>

    <div v-else class="space-y-6">
      <div v-if="metadataError" class="flex flex-col gap-2 border-y border-red-100 bg-red-50/40 py-3 sm:flex-row sm:items-center sm:justify-between" role="alert">
        <p class="text-xs text-red-600">{{ metadataError }}</p>
        <Button variant="ghost" size="sm" @click="$emit('retry-metadata')">{{ t("common.retry") }}</Button>
      </div>

      <div class="grid grid-cols-1 gap-2 sm:grid-cols-3" :aria-label="t('recordPage.payload.workbench.evidenceAxes')">
        <div class="rounded-md border border-gray-200 bg-gray-50 px-3 py-2">
          <p class="text-[10px] text-gray-400 uppercase">{{ t("recordPage.payload.workbench.captureAxis") }}</p>
          <p class="mt-1 text-xs text-gray-600">{{ t("recordPage.payload.workbench.captureAxisDescription") }}</p>
        </div>
        <div class="rounded-md border border-gray-200 bg-gray-50 px-3 py-2">
          <p class="text-[10px] text-gray-400 uppercase">{{ t("recordPage.payload.workbench.readAxis") }}</p>
          <p class="mt-1 text-xs text-gray-600">{{ t("recordPage.payload.workbench.readAxisDescription") }}</p>
        </div>
        <div class="rounded-md border border-gray-200 bg-gray-50 px-3 py-2">
          <p class="text-[10px] text-gray-400 uppercase">{{ t("recordPage.payload.workbench.analysisAxis") }}</p>
          <p class="mt-1 text-xs text-gray-600">{{ t("recordPage.payload.workbench.analysisAxisDescription") }}</p>
        </div>
      </div>

      <PayloadStageMatrix
        :metadata="metadata"
        :selected-stage="activeStage"
        @select="$emit('update-stage', $event)"
      />
      <PayloadAnalysisWorkbench
        :active-mode="activeMode"
        :active-stage="activeStage"
        :metadata="metadata"
        :record="record"
        :inputs="inputs"
        :active="analysisActive"
        :progress="analysisProgress"
        :outcome="analysisOutcome"
        :build-error="analysisBuildError"
        :result-slot="resultSlot"
        :output-download-active="outputDownloadActive"
        :output-error="outputError"
        :export-error="exportError"
        @update-mode="$emit('update-mode', $event)"
        @update-input="(key, value) => $emit('update-input', key, value)"
        @run="$emit('run-analysis')"
        @cancel="$emit('cancel-analysis')"
        @download="$emit('download-artifact')"
        @export="$emit('export-result')"
      />
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { FileX2, Loader2 } from "lucide-vue-next";
import { useI18n } from "vue-i18n";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import type { RequestArtifactList, RequestRecordDetail } from "@/services/types";
import type {
  PayloadAnalysisBuildError,
  PayloadAnalysisResultSlot,
  PayloadWorkbenchInputs,
} from "../composables/useRecordPayloadAnalysis";
import type { PayloadRouteStage } from "../composables/useRecordQuery";
import type {
  PayloadAnalysisMode,
  PayloadAnalysisProgressMessage,
} from "../payload-analysis/contracts";
import type { PayloadAnalysisActionOutcome } from "../payload-analysis/workerClient";
import PayloadAnalysisWorkbench from "./payload/PayloadAnalysisWorkbench.vue";
import PayloadStageMatrix from "./payload/PayloadStageMatrix.vue";

const props = defineProps<{
  record: RequestRecordDetail | null;
  detailLoading: boolean;
  detailError: string | null;
  metadataLoading: boolean;
  metadataError: string | null;
  metadataLoaded: boolean;
  metadata: RequestArtifactList | null;
  activeStage: PayloadRouteStage;
  activeMode: PayloadAnalysisMode;
  inputs: PayloadWorkbenchInputs;
  analysisActive: { startedAtMs: number; artifactIdentities: Array<{ originalSizeBytes: number | null }> } | null;
  analysisProgress: PayloadAnalysisProgressMessage | null;
  analysisOutcome: PayloadAnalysisActionOutcome | null;
  analysisBuildError: PayloadAnalysisBuildError | null;
  resultSlot: PayloadAnalysisResultSlot | null;
  outputDownloadActive: boolean;
  outputError: string | null;
  exportError: string | null;
}>();

defineEmits<{
  "retry-detail": [];
  "retry-metadata": [];
  "update-stage": [stage: PayloadRouteStage];
  "update-mode": [mode: PayloadAnalysisMode];
  "update-input": [key: keyof PayloadWorkbenchInputs, value: string];
  "run-analysis": [];
  "cancel-analysis": [];
  "download-artifact": [];
  "export-result": [];
}>();

const { t } = useI18n();
const actualMode = computed(() => props.metadata?.actual_response_mode ?? props.record?.outcome.actual_response_mode ?? null);
const actualStatus = computed(() => props.metadata?.downstream_http_status ?? props.record?.outcome.downstream_http_status ?? null);
</script>
