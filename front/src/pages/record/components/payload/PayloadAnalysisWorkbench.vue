<template>
  <section class="space-y-4" :aria-labelledby="headingId">
    <div class="flex flex-col gap-3 border-b border-gray-200 pb-3 lg:flex-row lg:items-end lg:justify-between">
      <div>
        <h3 :id="headingId" class="text-sm font-semibold text-gray-900">
          {{ t("recordPage.payload.workbench.analysisTitle") }}
        </h3>
      </div>
      <Tabs :model-value="activeMode" @update:model-value="$emit('update-mode', $event as PayloadAnalysisMode)">
        <TabsList class="grid h-auto w-full grid-cols-2 sm:grid-cols-4 lg:w-auto">
          <TabsTrigger v-for="mode in modes" :key="mode" :value="mode" class="text-xs">
            {{ t(`recordPage.payload.workbench.modes.${mode}`) }}
          </TabsTrigger>
        </TabsList>
      </Tabs>
    </div>

    <div v-if="activeMode === 'search'" class="grid grid-cols-1 gap-3 md:grid-cols-[12rem_minmax(0,1fr)_12rem]">
      <Label class="flex-col items-stretch space-y-1.5 text-xs font-medium text-gray-600">
        {{ t("recordPage.payload.workbench.searchScope") }}
        <Select :model-value="inputs.searchScope" @update:model-value="update('searchScope', String($event))">
          <SelectTrigger class="w-full"><SelectValue /></SelectTrigger>
          <SelectContent><SelectGroup><SelectItem value="stage">{{ t("recordPage.payload.workbench.currentStage") }}</SelectItem><SelectItem value="all">{{ t("recordPage.payload.workbench.allStages") }}</SelectItem></SelectGroup></SelectContent>
        </Select>
      </Label>
      <Label class="flex-col items-stretch space-y-1.5 text-xs font-medium text-gray-600">
        {{ t("recordPage.payload.workbench.searchLiteral") }}
        <Input
          :model-value="inputs.searchLiteral"
          :placeholder="t('recordPage.payload.workbench.searchPlaceholder')"
          @update:model-value="update('searchLiteral', String($event))"
        />
      </Label>
      <Label class="flex-col items-stretch space-y-1.5 text-xs font-medium text-gray-600">
        {{ t("recordPage.payload.workbench.caseMode") }}
        <Select :model-value="inputs.searchCaseMode" @update:model-value="update('searchCaseMode', String($event))">
          <SelectTrigger class="w-full"><SelectValue /></SelectTrigger>
          <SelectContent><SelectGroup><SelectItem value="exact">{{ t("recordPage.payload.workbench.exact") }}</SelectItem><SelectItem value="ascii-insensitive">{{ t("recordPage.payload.workbench.asciiInsensitive") }}</SelectItem></SelectGroup></SelectContent>
        </Select>
      </Label>
    </div>

    <div v-if="activeMode === 'events'" class="grid grid-cols-1 gap-3 md:grid-cols-2 xl:grid-cols-5">
      <Label v-for="control in eventControls" :key="control.key" class="flex-col items-stretch space-y-1.5 text-xs font-medium text-gray-600">
        {{ control.label }}
        <Select
          v-if="control.options"
          :model-value="inputs[control.key]"
          @update:model-value="update(control.key, String($event))"
        >
          <SelectTrigger class="w-full"><SelectValue /></SelectTrigger>
          <SelectContent><SelectGroup><SelectItem v-for="option in control.options" :key="option.value" :value="option.value">{{ option.label }}</SelectItem></SelectGroup></SelectContent>
        </Select>
        <Input
          v-else
          :model-value="inputs[control.key]"
          @update:model-value="update(control.key, String($event))"
        />
      </Label>
    </div>

    <div
      v-if="activeMode === 'compare'"
      class="grid grid-cols-1 gap-2 rounded-md border border-gray-200 bg-gray-50 p-3 text-xs sm:grid-cols-2"
    >
      <p class="text-gray-600">
        {{ t("recordPage.payload.workbench.downstreamWire") }}:
        <span class="font-mono text-gray-900">{{ record?.request.downstream_protocol ?? "/" }}</span>
      </p>
      <p class="text-gray-600">
        {{ t("recordPage.payload.workbench.upstreamWire") }}:
        <span class="font-mono text-gray-900">{{ record?.target?.source?.upstream_protocol ?? "/" }}</span>
      </p>
      <p class="sm:col-span-2 text-gray-500">
        {{ compareHint }}
      </p>
    </div>

    <div class="flex flex-col gap-3 border-y border-gray-100 py-3 sm:flex-row sm:items-center sm:justify-between">
      <p v-if="unavailableReason" class="text-xs leading-5 text-amber-700">
        {{ actionExplanation }}
      </p>
      <div class="grid w-full shrink-0 grid-cols-1 gap-2 sm:flex sm:w-auto">
        <Button v-if="active" variant="outline" size="sm" @click="$emit('cancel')">
          {{ t("common.cancel") }}
        </Button>
        <Button size="sm" :disabled="active !== null || unavailableReason !== null" @click="$emit('run')">
          <Loader2 v-if="active" class="mr-1.5 h-4 w-4 animate-spin" aria-hidden="true" />
          {{ actionLabel }}
        </Button>
        <DropdownMenu>
          <DropdownMenuTrigger as-child><Button variant="outline" size="sm"><MoreHorizontal class="h-4 w-4" />{{ t("common.more") }}</Button></DropdownMenuTrigger>
          <DropdownMenuContent align="end">
            <DropdownMenuItem :disabled="active !== null || outputDownloadActive || !downloadable" @select="$emit('download')"><Download class="h-4 w-4" />{{ outputDownloadActive ? t("recordPage.payload.output.downloading") : t("recordPage.payload.output.download") }}</DropdownMenuItem>
            <DropdownMenuItem :disabled="!resultSlot" @select="$emit('export')">{{ t("recordPage.payload.output.export") }}</DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      </div>
    </div>

    <div v-if="active" class="space-y-2" role="status" aria-live="polite">
      <div class="flex flex-wrap justify-between gap-2 text-xs text-gray-600">
        <span>{{ t("recordPage.payload.workbench.scanned", { current: processedBytes, total: expectedBytes }) }}</span>
        <span>{{ t("recordPage.payload.workbench.elapsed", { seconds: elapsedSeconds }) }}</span>
      </div>
      <div class="h-1.5 overflow-hidden rounded-full bg-gray-100">
        <div class="h-full bg-gray-800 transition-[width]" :style="{ width: `${progressPercent}%` }" />
      </div>
      <p class="text-xs text-gray-500">
        {{ t("recordPage.payload.workbench.retained", { bytes: progress?.retainedInputBytes ?? 0 }) }}
      </p>
    </div>

    <div v-if="errorText || outputError" class="rounded-md border border-red-100 bg-red-50/50 p-3" role="alert">
      <p class="text-sm font-medium text-red-700">{{ t("recordPage.payload.workbench.actionFailed") }}</p>
      <p class="mt-1 break-all font-mono text-xs text-red-600">{{ errorText || outputError }}</p>
    </div>

    <PayloadAnalysisResult
      v-if="resultSlot"
      :slot="resultSlot"
      :export-error="exportError"
      @export="$emit('export')"
    />
  </section>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { Download, Loader2, MoreHorizontal } from "lucide-vue-next";
import { useI18n } from "vue-i18n";
import { Button } from "@/components/ui/button";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectGroup, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import type { RequestArtifactList, RequestRecordDetail } from "@/services/types";
import type {
  PayloadAnalysisBuildError,
  PayloadAnalysisResultSlot,
  PayloadWorkbenchInputs,
} from "../../composables/useRecordPayloadAnalysis";
import type { PayloadRouteStage } from "../../composables/useRecordQuery";
import type {
  PayloadAnalysisMode,
  PayloadAnalysisProgressMessage,
} from "../../payload-analysis/contracts";
import type { PayloadAnalysisActionOutcome } from "../../payload-analysis/workerClient";
import {
  PAYLOAD_STAGE_DEFINITIONS,
  payloadArtifactFor,
  payloadModeUnavailableReason,
} from "../../payload-analysis/workbench";
import PayloadAnalysisResult from "./PayloadAnalysisResult.vue";

const props = defineProps<{
  activeMode: PayloadAnalysisMode;
  activeStage: PayloadRouteStage;
  metadata: RequestArtifactList | null;
  record: RequestRecordDetail | null;
  inputs: PayloadWorkbenchInputs;
  active: { startedAtMs: number; artifactIdentities: Array<{ originalSizeBytes: number | null }> } | null;
  progress: PayloadAnalysisProgressMessage | null;
  outcome: PayloadAnalysisActionOutcome | null;
  buildError: PayloadAnalysisBuildError | null;
  resultSlot: PayloadAnalysisResultSlot | null;
  outputDownloadActive: boolean;
  outputError: string | null;
  exportError: string | null;
}>();

const emit = defineEmits<{
  "update-mode": [mode: PayloadAnalysisMode];
  "update-input": [key: keyof PayloadWorkbenchInputs, value: string];
  run: [];
  cancel: [];
  download: [];
  export: [];
}>();
const { t } = useI18n();
const modes = ["inspect", "compare", "search", "events"] as const;
const headingId = "payload-analysis-workbench-heading";
const now = ref(Date.now());
let clock: ReturnType<typeof setInterval> | null = null;
onMounted(() => {
  clock = setInterval(() => {
    now.value = Date.now();
  }, 1_000);
});
onBeforeUnmount(() => {
  if (clock) clearInterval(clock);
});

const update = (key: keyof PayloadWorkbenchInputs, value: string) =>
  emit("update-input", key, value);
const unavailableReason = computed(() =>
  payloadModeUnavailableReason({
    mode: props.activeMode,
    stage: props.activeStage,
    metadata: props.metadata,
    record: props.record,
    searchLiteral: props.inputs.searchLiteral,
    searchScope: props.inputs.searchScope,
    eventDirection: props.inputs.eventDirection,
  }),
);
const actionExplanation = computed(() =>
  unavailableReason.value
    ? t(`recordPage.payload.workbench.unavailable.${unavailableReason.value}`)
    : t(`recordPage.payload.workbench.ready.${props.activeMode}`),
);
const actionLabel = computed(() =>
  t(`recordPage.payload.workbench.actions.${props.activeMode}`),
);
const selectedArtifact = computed(() => {
  const kind = PAYLOAD_STAGE_DEFINITIONS.find(
    (entry) => entry.route === props.activeStage,
  )!.kind;
  return payloadArtifactFor(props.metadata, kind);
});
const downloadable = computed(
  () =>
    selectedArtifact.value !== null &&
    (selectedArtifact.value.capture_outcome === "COMPLETE" ||
      selectedArtifact.value.capture_outcome === "PARTIAL") &&
    selectedArtifact.value.object_state === "PRESENT",
);
const expectedBytes = computed(() =>
  props.active?.artifactIdentities.reduce(
    (total, identity) => total + (identity.originalSizeBytes ?? 0),
    0,
  ) ?? 0,
);
const processedBytes = computed(() => props.progress?.totalApplicationBytesProcessed ?? 0);
const progressPercent = computed(() =>
  expectedBytes.value > 0
    ? Math.min(100, (processedBytes.value / expectedBytes.value) * 100)
    : 0,
);
const elapsedSeconds = computed(() =>
  props.active ? Math.max(0, Math.floor((now.value - props.active.startedAtMs) / 1_000)) : 0,
);
const errorText = computed(() => {
  if (props.buildError) return props.buildError;
  if (!props.outcome) return "";
  if (props.outcome.status === "error") {
    return [
      props.outcome.errorKind,
      props.outcome.transportErrorKind,
      props.outcome.transportErrorCode,
      props.outcome.metadataRefreshRequired ? "metadata-refresh-required" : null,
    ]
      .filter((value) => value !== null && value !== undefined)
      .join(" · ");
  }
  if (props.outcome.status === "unsupported") return props.outcome.unsupportedReason;
  if (props.outcome.status === "deadline" || props.outcome.status === "resource-stop") {
    return props.outcome.stopReason;
  }
  return "";
});
const compareHint = computed(() => {
  const downstream = props.record?.request.downstream_protocol;
  const upstream = props.record?.target?.source?.upstream_protocol;
  return downstream && upstream && downstream !== upstream
    ? t("recordPage.payload.workbench.crossWireHint")
    : t("recordPage.payload.workbench.sameWireHint");
});
const eventControls = computed(() => [
  {
    key: "eventDirection" as const,
    label: t("recordPage.payload.workbench.direction"),
    options: ["upstream", "downstream", "both"].map((value) => ({
      value,
      label: t(`recordPage.payload.workbench.directions.${value}`),
    })),
  },
  {
    key: "eventDispatch" as const,
    label: t("recordPage.payload.workbench.dispatch"),
    options: ["all", "dispatched", "non-dispatched"].map((value) => ({
      value,
      label: t(`recordPage.payload.workbench.dispatches.${value}`),
    })),
  },
  { key: "event" as const, label: "event", options: null },
  { key: "eventId" as const, label: "id", options: null },
  { key: "eventData" as const, label: "data", options: null },
]);
</script>
