<template>
  <div
    data-payload-panel
    class="flex h-full min-h-0 flex-col p-4 sm:px-6 sm:py-4"
  >
    <div v-if="detailLoading && record === null" class="flex min-h-0 flex-1 items-center justify-center" role="status">
      <Loader2 class="size-5 animate-spin text-gray-400" aria-hidden="true" />
      <span class="ml-2 text-xs text-gray-500">{{ t("recordPage.detail.loading") }}</span>
    </div>
    <div v-else-if="detailError && record === null" class="flex min-h-0 flex-1 flex-col items-center justify-center text-center" role="alert">
      <p class="text-sm font-medium text-gray-800">{{ t("recordPage.detail.errorTitle") }}</p>
      <p class="mt-1 max-w-md text-xs text-gray-500">{{ detailError }}</p>
      <Button variant="outline" size="sm" class="mt-4" @click="$emit('retry-detail')">
        {{ t("common.retry") }}
      </Button>
    </div>
    <div v-else-if="record === null || (metadataLoading && !metadataLoaded)" class="flex min-h-0 flex-1 items-center justify-center" role="status">
      <Loader2 class="size-5 animate-spin text-gray-400" aria-hidden="true" />
      <span class="ml-2 text-xs text-gray-500">{{ t("recordPage.payload.loading") }}</span>
    </div>
    <div v-else-if="metadataError && !metadata" class="flex min-h-0 flex-1 flex-col items-center justify-center text-center" role="alert">
      <p class="text-sm font-medium text-gray-800">{{ t("recordPage.payload.metadataErrorTitle") }}</p>
      <p class="mt-1 max-w-md text-xs text-gray-500">{{ metadataError }}</p>
      <Button variant="outline" size="sm" class="mt-4" @click="$emit('retry-metadata')">
        {{ t("common.retry") }}
      </Button>
    </div>

    <div v-else class="flex min-h-0 flex-1 flex-col gap-3">
      <div
        v-if="metadataError"
        class="flex flex-none flex-col gap-2 rounded-lg border border-red-200/80 bg-red-50/70 px-3 py-2 sm:flex-row sm:items-center sm:justify-between"
        role="alert"
      >
        <p class="text-xs text-red-700">{{ metadataError }}</p>
        <Button variant="ghost" size="sm" class="h-7 min-h-0 sm:h-7 sm:min-h-0 text-xs text-red-700 hover:bg-red-100" @click="$emit('retry-metadata')">
          {{ t("common.retry") }}
        </Button>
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
import { Loader2 } from "lucide-vue-next";
import { useI18n } from "vue-i18n";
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

defineProps<{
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
</script>
