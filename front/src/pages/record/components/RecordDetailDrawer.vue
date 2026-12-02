<template>
  <Drawer
    :open="open"
    :direction="isDesktop ? 'right' : 'bottom'"
    :handle-only="true"
    @update:open="handleOpenChange"
  >
    <DrawerContent
      data-vaul-no-drag
      class="select-text! flex h-[calc(100dvh-0.5rem)] max-h-[calc(100dvh-0.5rem)] flex-col bg-white p-0 outline-none data-[vaul-drawer-direction=right]:h-full data-[vaul-drawer-direction=right]:w-[92vw] data-[vaul-drawer-direction=right]:max-w-[96rem] data-[vaul-drawer-direction=right]:sm:w-[92vw] data-[vaul-drawer-direction=right]:md:w-[92vw] data-[vaul-drawer-direction=right]:lg:w-[92vw] data-[vaul-drawer-direction=right]:xl:w-[92vw] data-[vaul-drawer-direction=right]:2xl:w-[92vw]"
    >
      <DrawerHeader class="select-text flex-none border-b border-gray-100 bg-white px-4 py-3 text-left sm:px-6">
        <div class="flex min-w-0 items-center justify-between gap-3">
          <div class="flex min-w-0 flex-wrap items-center gap-x-2.5 gap-y-1">
            <DrawerTitle class="text-sm font-semibold text-gray-900 sm:text-base">
              {{ t("recordPage.detail.workbenchTitle") }}
            </DrawerTitle>

            <span
              v-if="headerStatus"
              class="inline-flex items-center gap-1.5 rounded-full px-2 py-0.5 text-[11px] font-medium"
              :class="statusBadgeClass(headerStatus)"
            >
              <span
                class="size-1.5 rounded-full"
                :class="statusDotClass(headerStatus)"
                aria-hidden="true"
              />
              <span>{{ enumLabel(headerStatus) }}</span>
            </span>

            <span
              v-if="record?.requested_model_name"
              class="max-w-60 truncate text-xs font-medium text-gray-700"
            >
              {{ record.requested_model_name }}
            </span>

            <Button
              v-if="requestId"
              type="button"
              variant="ghost"
              size="sm"
              class="h-6 min-h-0 sm:h-6 sm:min-h-0 gap-1 rounded-md bg-gray-100/80 px-2 font-mono text-[11px] font-normal text-gray-600 hover:bg-gray-200/70 hover:text-gray-900"
              @click="copyRequestId"
            >
              <span class="max-w-36 truncate sm:max-w-none">{{ requestId }}</span>
              <Check v-if="copiedId" class="size-3 shrink-0 text-emerald-600" aria-hidden="true" />
              <Copy v-else class="size-3 shrink-0 text-gray-400" aria-hidden="true" />
            </Button>

            <span
              v-if="record"
              class="hidden font-mono text-[11px] text-gray-400 tabular-nums md:inline"
            >
              {{ formatMilliseconds(record.total_duration_ms) }}
            </span>
          </div>

          <Button
            variant="ghost"
            size="sm"
            class="h-8 min-h-0 sm:h-8 sm:min-h-0 shrink-0 gap-1 rounded-lg px-2.5 text-xs font-medium text-gray-600 hover:bg-gray-100 hover:text-gray-900"
            @click="requestClose"
          >
            <X class="size-3.5" aria-hidden="true" />
            <span>{{ t("common.close") }}</span>
          </Button>
        </div>
      </DrawerHeader>

      <Tabs
        :model-value="activeTab"
        class="select-text flex min-h-0 flex-1 flex-col gap-0"
        @update:model-value="changeTab"
      >
        <div class="flex flex-none items-center justify-between gap-3 border-b border-gray-100 bg-gray-50/50 px-4 py-2 sm:px-6">
          <TabsList
            :aria-label="t('recordPage.detail.tabs.label')"
            class="h-auto w-full justify-start overflow-visible bg-gray-200/60 p-0.5 sm:w-auto"
          >
            <TabsTrigger value="overview" class="h-7 min-h-0 sm:min-h-0 px-3 text-xs">
              {{ t("recordPage.detail.tabs.overview") }}
            </TabsTrigger>
            <TabsTrigger value="diagnostics" class="h-7 min-h-0 sm:min-h-0 px-3 text-xs">
              {{ t("recordPage.detail.tabs.diagnostics") }}
            </TabsTrigger>
            <TabsTrigger value="payload" class="h-7 min-h-0 sm:min-h-0 px-3 text-xs">
              {{ t("recordPage.detail.tabs.payload") }}
            </TabsTrigger>
          </TabsList>

          <div
            v-if="activeTab === 'payload' && payloadMetadata?.actual_response_mode"
            class="hidden shrink-0 items-center gap-1.5 sm:flex"
          >
            <span class="rounded-md border border-gray-200/80 bg-white px-2 py-0.5 font-mono text-[10px] font-medium text-gray-600">
              {{ t(`recordPage.payload.actual.modes.${payloadMetadata.actual_response_mode}`) }}
            </span>
            <span
              v-if="payloadMetadata.downstream_http_status !== null"
              class="rounded-md border border-gray-200/80 bg-white px-2 py-0.5 font-mono text-[10px] font-medium text-gray-700"
            >
              HTTP {{ payloadMetadata.downstream_http_status }}
            </span>
          </div>
        </div>

        <TabsContent value="overview" class="min-h-0 flex-1 overflow-y-auto overscroll-contain bg-gray-50/30" tabindex="0">
          <RecordOverviewPanel
            :loading="detailLoading"
            :error="detailError"
            :record="record"
            @retry="$emit('retry-detail')"
            @open-diagnostics="changeTab('diagnostics')"
          />
        </TabsContent>
        <TabsContent value="diagnostics" class="min-h-0 flex-1 overflow-y-auto overscroll-contain bg-gray-50/30" tabindex="0">
          <RecordDiagnosticsPanel
            :loading="diagnosticsLoading"
            :error="diagnosticsError"
            :facts="diagnostics"
            @retry="$emit('retry-diagnostics')"
          />
        </TabsContent>
        <TabsContent value="payload" class="min-h-0 overflow-hidden flex-1 bg-white" tabindex="0">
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
    </DrawerContent>
  </Drawer>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { useMediaQuery } from "@vueuse/core";
import { Check, Copy, X } from "lucide-vue-next";
import { Button } from "@/components/ui/button";
import {
  Drawer,
  DrawerContent,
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
  RequestArtifactList,
  RequestDiagnosticFacts,
  RequestRecordDetail,
} from "@/services/types";
import { copyText } from "@/utils/clipboard";
import { formatMilliseconds } from "../composables/recordFormat";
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
  diagnostics: RequestDiagnosticFacts | null;
  diagnosticsLoading: boolean;
  diagnosticsError: string | null;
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

const { t, te } = useI18n();
const isDesktop = useMediaQuery("(min-width: 768px)");
const closeGate = createRecordDrawerCloseGate(() => emit("close"));
const copiedId = ref(false);
let copyTimer: ReturnType<typeof setTimeout> | undefined;
onBeforeUnmount(() => clearTimeout(copyTimer));

const headerStatus = computed(() => props.record?.status ?? props.diagnostics?.status ?? null);
const enumLabel = (value: string | null) => {
  if (!value) return t("common.notAvailable");
  const key = `recordPage.diagnostics.enum.${value}`;
  return te(key) ? t(key) : value;
};
const statusBadgeClass = (status: string) => {
  if (status === "SUCCESS") return "bg-emerald-50 text-emerald-700";
  if (status === "ERROR") return "bg-red-50 text-red-700";
  return "bg-amber-50 text-amber-700";
};
const statusDotClass = (status: string) => {
  if (status === "SUCCESS") return "bg-emerald-500";
  if (status === "ERROR") return "bg-red-500";
  return "bg-amber-500";
};
const copyRequestId = async () => {
  if (!props.requestId) return;
  if (await copyText(props.requestId)) {
    copiedId.value = true;
    clearTimeout(copyTimer);
    copyTimer = setTimeout(() => { copiedId.value = false; }, 1500);
  }
};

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
    else copiedId.value = false;
  },
);
</script>
