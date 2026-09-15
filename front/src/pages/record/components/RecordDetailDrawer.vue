<template>
  <Drawer
    :open="open"
    :direction="isDesktop ? 'right' : 'bottom'"
    @update:open="handleOpenChange"
  >
    <DrawerContent
      class="flex h-[calc(100dvh-0.5rem)] max-h-[calc(100dvh-0.5rem)] flex-col p-0 outline-none data-[vaul-drawer-direction=right]:h-full data-[vaul-drawer-direction=right]:w-[92vw] data-[vaul-drawer-direction=right]:max-w-[96rem] data-[vaul-drawer-direction=right]:sm:w-[92vw] data-[vaul-drawer-direction=right]:md:w-[92vw] data-[vaul-drawer-direction=right]:lg:w-[92vw] data-[vaul-drawer-direction=right]:xl:w-[92vw] data-[vaul-drawer-direction=right]:2xl:w-[92vw]"
    >
      <DrawerHeader class="flex-none border-b border-gray-100 px-4 py-4 text-left sm:px-6">
        <DrawerTitle class="text-base font-semibold text-gray-900 sm:text-lg">
          {{ t("recordPage.detail.workbenchTitle") }}
        </DrawerTitle>
      </DrawerHeader>

      <Tabs
        :model-value="activeTab"
        class="min-h-0 flex-1"
        @update:model-value="changeTab"
      >
        <div class="flex-none border-b border-gray-100 bg-white px-4 py-2.5 sm:px-6">
          <TabsList
            :aria-label="t('recordPage.detail.tabs.label')"
            class="w-full justify-start overflow-x-auto sm:w-auto"
          >
            <TabsTrigger value="overview">
              {{ t("recordPage.detail.tabs.overview") }}
            </TabsTrigger>
            <TabsTrigger value="diagnostics">
              {{ t("recordPage.detail.tabs.diagnostics") }}
            </TabsTrigger>
            <TabsTrigger value="payload">
              {{ t("recordPage.detail.tabs.payload") }}
            </TabsTrigger>
          </TabsList>
        </div>

        <TabsContent value="overview" class="overflow-y-auto" tabindex="0">
          <RecordOverviewPanel
            :loading="detailLoading"
            :error="detailError"
            :record="record"
            :cost-loading="costLoading"
            :cost-error="costError"
            :cost-view="costView"
            @retry="$emit('retry-detail')"
            @retry-cost="$emit('retry-cost')"
            @open-diagnostics="changeTab('diagnostics')"
          />
        </TabsContent>
        <TabsContent value="diagnostics" class="overflow-y-auto" tabindex="0">
          <RecordDiagnosticsPanel
            :detail-loading="detailLoading"
            :detail-error="detailError"
            :record="record"
            :diagnostics-loading="diagnosticsLoading"
            :diagnostics-error="diagnosticsError"
            :diagnostics="diagnostics"
            @retry-detail="$emit('retry-detail')"
            @retry-diagnostics="$emit('retry-diagnostics')"
          />
        </TabsContent>
        <TabsContent value="payload" class="min-h-0 overflow-hidden" tabindex="0">
          <RecordPayloadPanel
            :record="record"
            :detail-loading="detailLoading"
            :detail-error="detailError"
            :metadata-loading="payloadMetadataLoading"
            :metadata-error="payloadMetadataError"
            :metadata-loaded="payloadMetadataLoaded"
            :metadata="payloadMetadata"
            :active-stage="payloadStage"
            :active-mode="payloadMode"
            :inputs="payloadInputs"
            :analysis-active="payloadAnalysisActive"
            :analysis-progress="payloadAnalysisProgress"
            :analysis-outcome="payloadAnalysisOutcome"
            :analysis-build-error="payloadAnalysisBuildError"
            :result-slot="payloadResultSlot"
            :output-download-active="payloadOutputDownloadActive"
            :output-error="payloadOutputError"
            :export-error="payloadExportError"
            @retry-detail="$emit('retry-detail')"
            @retry-metadata="$emit('retry-payload-metadata')"
            @update-stage="$emit('update-payload-stage', $event)"
            @update-mode="$emit('update-payload-mode', $event)"
            @update-input="(key, value) => $emit('update-payload-input', key, value)"
            @run-analysis="$emit('run-payload-analysis')"
            @cancel-analysis="$emit('cancel-payload-analysis')"
            @download-artifact="$emit('download-payload-artifact')"
            @export-result="$emit('export-payload-result')"
          />
        </TabsContent>
      </Tabs>

      <DrawerFooter class="flex-none border-t border-gray-100 px-4 py-3 sm:flex-row sm:justify-end sm:px-6">
        <Button variant="secondary" class="w-full sm:w-auto" @click="requestClose">
          {{ t("common.close") }}
        </Button>
      </DrawerFooter>
    </DrawerContent>
  </Drawer>
</template>

<script setup lang="ts">
import { watch } from "vue";
import { useI18n } from "vue-i18n";
import { useMediaQuery } from "@vueuse/core";
import { Button } from "@/components/ui/button";
import {
  Drawer,
  DrawerContent,
  DrawerFooter,
  DrawerHeader,
  DrawerTitle,
} from "@/components/ui/drawer";
import {
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
} from "@/components/ui/tabs";
import type {
  CostFactView,
  RequestArtifactList,
  RequestDiagnosticTimeline,
  RequestRecordDetail,
} from "@/services/types";
import { createRecordDrawerCloseGate } from "../composables/recordDrawer";
import {
  RECORD_TABS,
  type RecordTab,
} from "../composables/useRecordQuery";
import RecordOverviewPanel from "./RecordOverviewPanel.vue";
import RecordDiagnosticsPanel from "./RecordDiagnosticsPanel.vue";
import RecordPayloadPanel from "./RecordPayloadPanel.vue";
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

const props = defineProps<{
  open: boolean;
  requestId: string;
  activeTab: RecordTab;
  detailLoading: boolean;
  detailError: string | null;
  record: RequestRecordDetail | null;
  costLoading: boolean;
  costError: string | null;
  costView: CostFactView | null;
  diagnosticsLoading: boolean;
  diagnosticsError: string | null;
  diagnostics: RequestDiagnosticTimeline | null;
  payloadMetadataLoading: boolean;
  payloadMetadataError: string | null;
  payloadMetadataLoaded: boolean;
  payloadMetadata: RequestArtifactList | null;
  payloadStage: PayloadRouteStage;
  payloadMode: PayloadAnalysisMode;
  payloadInputs: PayloadWorkbenchInputs;
  payloadAnalysisActive: {
    startedAtMs: number;
    artifactIdentities: Array<{ originalSizeBytes: number | null }>;
  } | null;
  payloadAnalysisProgress: PayloadAnalysisProgressMessage | null;
  payloadAnalysisOutcome: PayloadAnalysisActionOutcome | null;
  payloadAnalysisBuildError: PayloadAnalysisBuildError | null;
  payloadResultSlot: PayloadAnalysisResultSlot | null;
  payloadOutputDownloadActive: boolean;
  payloadOutputError: string | null;
  payloadExportError: string | null;
}>();

const emit = defineEmits<{
  close: [];
  "update-tab": [tab: RecordTab];
  "retry-detail": [];
  "retry-cost": [];
  "retry-diagnostics": [];
  "retry-payload-metadata": [];
  "update-payload-stage": [stage: PayloadRouteStage];
  "update-payload-mode": [mode: PayloadAnalysisMode];
  "update-payload-input": [key: keyof PayloadWorkbenchInputs, value: string];
  "run-payload-analysis": [];
  "cancel-payload-analysis": [];
  "download-payload-artifact": [];
  "export-payload-result": [];
}>();

const { t } = useI18n();
const isDesktop = useMediaQuery("(min-width: 768px)");
const closeGate = createRecordDrawerCloseGate(() => emit("close"));

const requestClose = () => {
  if (props.open) closeGate.requestClose();
};
const handleOpenChange = (nextOpen: boolean) => {
  if (!nextOpen) requestClose();
};
const changeTab = (value: string | number) => {
  if (typeof value === "string" && RECORD_TABS.includes(value as RecordTab)) {
    emit("update-tab", value as RecordTab);
  }
};

watch(
  () => props.open,
  (open) => {
    if (open) closeGate.reset();
  },
);
</script>
