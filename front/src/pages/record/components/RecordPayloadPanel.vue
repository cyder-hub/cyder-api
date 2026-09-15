<template>
  <div
    data-payload-panel
    class="flex h-full min-h-0 flex-col gap-5 p-4 sm:p-6"
  >
    <div class="flex flex-none flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
      <div class="min-w-0">
        <h2 class="text-base font-semibold text-gray-900">{{ t("recordPage.payload.title") }}</h2>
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

    <div v-if="detailLoading && record === null" class="flex min-h-0 flex-1 items-center justify-center" role="status">
      <Loader2 class="h-5 w-5 animate-spin text-gray-500" aria-hidden="true" />
      <span class="ml-2 text-sm text-gray-500">{{ t("recordPage.detail.loading") }}</span>
    </div>
    <div v-else-if="detailError && record === null" class="flex min-h-0 flex-1 flex-col items-center justify-center border-y border-gray-100 text-center" role="alert">
      <p class="text-sm font-medium text-gray-700">{{ t("recordPage.detail.errorTitle") }}</p>
      <p class="mt-1 text-sm text-gray-500">{{ detailError }}</p>
      <Button variant="outline" size="sm" class="mt-4" @click="$emit('retry-detail')">
        {{ t("common.retry") }}
      </Button>
    </div>
    <div v-else-if="record?.request.operation === 'MODELS_LIST'" class="flex min-h-0 flex-1 flex-col items-center justify-center border-y border-gray-100 text-center">
      <FileX2 class="h-10 w-10 stroke-1 text-gray-400" aria-hidden="true" />
      <p class="mt-4 text-sm font-medium text-gray-700">{{ t("recordPage.payload.modelsNotApplicableTitle") }}</p>
      <p class="mt-1 max-w-lg text-sm leading-6 text-gray-500">{{ t("recordPage.payload.modelsNotApplicableDescription") }}</p>
    </div>
    <div v-else-if="record === null || (metadataLoading && !metadataLoaded)" class="flex min-h-0 flex-1 items-center justify-center" role="status">
      <Loader2 class="h-5 w-5 animate-spin text-gray-500" aria-hidden="true" />
      <span class="ml-2 text-sm text-gray-500">{{ t("recordPage.payload.loading") }}</span>
    </div>
    <div v-else-if="metadataError && !metadata" class="flex min-h-0 flex-1 flex-col items-center justify-center border-y border-gray-100 text-center" role="alert">
      <p class="text-sm font-medium text-gray-700">{{ t("recordPage.payload.metadataErrorTitle") }}</p>
      <p class="mt-1 text-sm text-gray-500">{{ metadataError }}</p>
      <Button variant="outline" size="sm" class="mt-4" @click="$emit('retry-metadata')">
        {{ t("common.retry") }}
      </Button>
    </div>

    <div v-else class="flex min-h-0 flex-1 flex-col gap-4">
      <div v-if="metadataError" class="flex flex-none flex-col gap-2 border-y border-red-100 bg-red-50/40 py-3 sm:flex-row sm:items-center sm:justify-between" role="alert">
        <p class="text-xs text-red-600">{{ metadataError }}</p>
        <Button variant="ghost" size="sm" @click="$emit('retry-metadata')">{{ t("common.retry") }}</Button>
      </div>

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
        @select-stage="$emit('update-stage', $event)"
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
