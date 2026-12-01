<template>
  <section
    class="flex min-h-0 flex-1 flex-col gap-3"
    :aria-labelledby="headingId"
    data-payload-workbench
  >
    <div
      class="min-h-0 flex-1 space-y-3 overflow-y-auto overscroll-y-contain pr-0.5 md:contents"
      data-payload-controls-scroll
      tabindex="0"
    >
      <!-- Streamlined Mode & Secondary Actions Header -->
      <div class="flex flex-none flex-col gap-2.5 border-b border-gray-100 pb-3 sm:flex-row sm:items-center sm:justify-between">
        <h3 :id="headingId" class="sr-only">
          {{ t("recordPage.payload.workbench.analysisTitle") }}
        </h3>

        <Tabs
          data-payload-mode-tabs
          :model-value="activeMode"
          class="w-full sm:w-auto"
          @update:model-value="emit('update-mode', $event as PayloadAnalysisMode)"
        >
          <TabsList
            class="grid h-auto w-full overflow-visible bg-gray-100/90 p-0.5 sm:inline-flex sm:w-auto"
            :class="visibleModes.length === 2 ? 'grid-cols-2' : visibleModes.length === 3 ? 'grid-cols-3' : 'grid-cols-4'"
          >
            <TabsTrigger
              v-for="mode in visibleModes"
              :key="mode"
              :value="mode"
              class="h-7 min-h-0 sm:min-h-0 gap-1.5 px-3 text-xs"
            >
              <component :is="modeIcons[mode]" class="hidden size-3.5 sm:inline" aria-hidden="true" />
              <span>{{ t(`recordPage.payload.workbench.modes.${mode}`) }}</span>
            </TabsTrigger>
          </TabsList>
        </Tabs>

        <div class="grid w-full shrink-0 grid-cols-1 gap-2 sm:flex sm:w-auto sm:items-center">
          <Button
            v-if="active"
            variant="outline"
            size="sm"
            class="h-8 min-h-0 sm:h-8 sm:min-h-0 rounded-lg border-gray-200 bg-white px-3 text-xs font-medium text-gray-700 shadow-none hover:bg-gray-50"
            @click="$emit('cancel')"
          >
            {{ t("common.cancel") }}
          </Button>
          <DropdownMenu>
            <DropdownMenuTrigger as-child>
              <Button
                variant="outline"
                size="sm"
                class="h-8 min-h-0 sm:h-8 sm:min-h-0 gap-1 rounded-lg border-gray-200 bg-white px-2.5 text-xs font-medium text-gray-700 shadow-none hover:bg-gray-50"
              >
                <MoreHorizontal class="size-3.5" aria-hidden="true" />
                <span>{{ t("common.more") }}</span>
              </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" class="rounded-lg border-gray-200/90 bg-white p-1 shadow-md">
              <DropdownMenuItem
                :disabled="active !== null || outputDownloadActive || !downloadable"
                class="rounded-md text-xs"
                @select="$emit('download')"
              >
                <Download class="size-3.5" aria-hidden="true" />
                <span>{{ outputDownloadActive ? t("recordPage.payload.output.downloading") : t("recordPage.payload.output.download") }}</span>
              </DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
      </div>

      <!-- Visual Pipeline Stage Cards (hidden in Search "all stages" mode to avoid misleading single-stage highlight) -->
      <div v-if="!(activeMode === 'search' && inputs.searchScope === 'all')" class="flex-none">
        <PayloadStageMatrix
          :analysis-mode="activeMode"
          :metadata="metadata"
          :selected-stage="activeStage"
          :event-direction="inputs.eventDirection"
          @select="handleStageSelect"
          @select-direction="handleDirectionSelect"
        />
      </div>

      <!-- Mode-specific Inline Controls: Search (with inline Search button) -->
      <div
        v-if="activeMode === 'search'"
        class="flex-none space-y-2 rounded-xl border border-gray-200/80 bg-gray-50/60 p-2.5"
      >
        <div class="grid grid-cols-1 gap-2 md:grid-cols-[10rem_minmax(0,1fr)_9.5rem_auto]">
          <Select :model-value="inputs.searchScope" @update:model-value="update('searchScope', String($event))">
            <SelectTrigger class="h-8 min-h-0 sm:h-8 sm:min-h-0 w-full rounded-lg border-gray-200 bg-white text-xs shadow-none" :aria-label="t('recordPage.payload.workbench.searchScope')">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectGroup>
                <SelectItem value="stage" class="text-xs">{{ t("recordPage.payload.workbench.currentStage") }}</SelectItem>
                <SelectItem value="all" class="text-xs">{{ t("recordPage.payload.workbench.allStages") }}</SelectItem>
              </SelectGroup>
            </SelectContent>
          </Select>
          <Input
            :model-value="inputs.searchLiteral"
            :placeholder="t('recordPage.payload.workbench.searchPlaceholder')"
            :aria-label="t('recordPage.payload.workbench.searchLiteral')"
            class="h-8 bg-white font-mono text-xs"
            @update:model-value="update('searchLiteral', String($event))"
            @keydown.enter.prevent="submitIfReady"
          />
          <Select :model-value="inputs.searchCaseMode" @update:model-value="update('searchCaseMode', String($event))">
            <SelectTrigger class="h-8 min-h-0 sm:h-8 sm:min-h-0 w-full rounded-lg border-gray-200 bg-white text-xs shadow-none" :aria-label="t('recordPage.payload.workbench.caseMode')">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectGroup>
                <SelectItem value="exact" class="text-xs">{{ t("recordPage.payload.workbench.exact") }}</SelectItem>
                <SelectItem value="ascii-insensitive" class="text-xs">{{ t("recordPage.payload.workbench.asciiInsensitive") }}</SelectItem>
              </SelectGroup>
            </SelectContent>
          </Select>
          <Button
            size="sm"
            class="h-8 min-h-0 sm:h-8 sm:min-h-0 gap-1.5 rounded-lg bg-gray-900 px-3.5 text-xs font-medium text-white shadow-none hover:bg-gray-800 disabled:border disabled:border-gray-200/80 disabled:bg-gray-100 disabled:text-gray-400 disabled:opacity-100"
            :disabled="active !== null || unavailableReason !== null"
            @click="$emit('run')"
          >
            <Loader2 v-if="active" class="size-3.5 animate-spin" aria-hidden="true" />
            <Search v-else class="size-3.5" aria-hidden="true" />
            <span>{{ actionLabel }}</span>
          </Button>
        </div>
        <p v-if="inputs.searchScope === 'all'" class="px-0.5 text-[11px] text-gray-500">
          {{ t("recordPage.payload.workbench.viewer.allStagesHint") }}
        </p>
      </div>

      <!-- Mode-specific Inline Controls: Events (unified stage/direction above; streamlined data filter + collapsible advanced filters + inline Parse button) -->
      <div
        v-if="activeMode === 'events'"
        class="flex-none space-y-2 rounded-xl border border-gray-200/80 bg-gray-50/60 p-2.5"
      >
        <div class="grid grid-cols-1 gap-2 md:grid-cols-[minmax(0,1fr)_auto_auto]">
          <Input
            :model-value="inputs.eventData"
            :placeholder="t('recordPage.payload.workbench.viewer.eventDataPlaceholder')"
            aria-label="data"
            class="h-8 bg-white font-mono text-xs"
            @update:model-value="update('eventData', String($event))"
            @keydown.enter.prevent="submitIfReady"
          />
          <Button
            type="button"
            variant="outline"
            size="sm"
            class="h-8 min-h-0 sm:h-8 sm:min-h-0 gap-1.5 rounded-lg border-gray-200 bg-white px-2.5 text-xs font-medium text-gray-700 shadow-none hover:bg-gray-50"
            :class="showEventFilters ? 'border-gray-400 bg-gray-100/70 text-gray-900' : ''"
            @click="showEventFilters = !showEventFilters"
          >
            <SlidersHorizontal class="size-3.5 text-gray-500" aria-hidden="true" />
            <span>{{ t("recordPage.payload.workbench.viewer.moreFilters") }}</span>
            <span
              v-if="activeEventFilterCount > 0"
              class="inline-flex h-4 min-w-4 items-center justify-center rounded-full bg-gray-900 px-1 text-[10px] font-medium text-white tabular-nums"
            >{{ activeEventFilterCount }}</span>
          </Button>
          <Button
            size="sm"
            class="h-8 min-h-0 sm:h-8 sm:min-h-0 gap-1.5 rounded-lg bg-gray-900 px-3.5 text-xs font-medium text-white shadow-none hover:bg-gray-800 disabled:border disabled:border-gray-200/80 disabled:bg-gray-100 disabled:text-gray-400 disabled:opacity-100"
            :disabled="active !== null || unavailableReason !== null"
            @click="$emit('run')"
          >
            <Loader2 v-if="active" class="size-3.5 animate-spin" aria-hidden="true" />
            <Play v-else class="size-3.5" aria-hidden="true" />
            <span>{{ actionLabel }}</span>
          </Button>
        </div>

        <div
          v-if="showEventFilters || activeEventFilterCount > 0"
          class="grid grid-cols-1 gap-2 border-t border-gray-200/70 pt-2 md:grid-cols-3"
        >
          <div class="flex min-w-0 flex-col gap-1">
            <Label class="text-[11px] font-medium text-gray-500">{{ t("recordPage.payload.workbench.dispatch") }}</Label>
            <Select
              :model-value="inputs.eventDispatch"
              @update:model-value="update('eventDispatch', String($event))"
            >
              <SelectTrigger class="h-8 min-h-0 sm:h-8 sm:min-h-0 w-full rounded-lg border-gray-200 bg-white text-xs shadow-none">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectGroup>
                  <SelectItem value="all" class="text-xs">{{ t("recordPage.payload.workbench.dispatches.all") }}</SelectItem>
                  <SelectItem value="dispatched" class="text-xs">{{ t("recordPage.payload.workbench.dispatches.dispatched") }}</SelectItem>
                  <SelectItem value="non-dispatched" class="text-xs">{{ t("recordPage.payload.workbench.dispatches.non-dispatched") }}</SelectItem>
                </SelectGroup>
              </SelectContent>
            </Select>
          </div>
          <div class="flex min-w-0 flex-col gap-1">
            <Label class="text-[11px] font-medium text-gray-500">event</Label>
            <Input
              :model-value="inputs.event"
              class="h-8 bg-white font-mono text-xs"
              @update:model-value="update('event', String($event))"
              @keydown.enter.prevent="submitIfReady"
            />
          </div>
          <div class="flex min-w-0 flex-col gap-1">
            <Label class="text-[11px] font-medium text-gray-500">id</Label>
            <Input
              :model-value="inputs.eventId"
              class="h-8 bg-white font-mono text-xs"
              @update:model-value="update('eventId', String($event))"
              @keydown.enter.prevent="submitIfReady"
            />
          </div>
        </div>
      </div>

      <!-- Unavailable Hint Callout -->
      <div
        v-if="unavailableReason && !(activeMode === 'search' && unavailableReason === 'search-query-required')"
        class="flex flex-none items-start gap-2 rounded-lg border border-amber-200/80 bg-amber-50/70 px-3 py-2 text-xs text-amber-800"
      >
        <AlertTriangle class="mt-0.5 size-3.5 shrink-0 text-amber-600" aria-hidden="true" />
        <span>{{ actionExplanation }}</span>
      </div>

      <!-- Error Banner -->
      <div
        v-if="errorText || outputError"
        class="flex-none rounded-lg border border-red-200/80 bg-red-50/80 px-3.5 py-2.5"
        role="alert"
      >
        <p class="text-xs font-semibold text-red-700">{{ t("recordPage.payload.workbench.actionFailed") }}</p>
        <p class="mt-0.5 break-all font-mono text-[11px] text-red-600">{{ errorText || outputError }}</p>
      </div>
    </div>

    <!-- Fixed-Position Viewport Container (Zero Layout Shift during loading) -->
    <div class="relative flex min-h-0 flex-1 flex-col">
      <!-- Floating Overlay Progress Bar when reloading over an existing result (0px layout shift) -->
      <div
        v-if="active && resultSlot"
        class="absolute inset-x-3 top-3 z-10 space-y-1.5 rounded-xl border border-gray-200 bg-white/95 p-3 shadow-md backdrop-blur-xs"
        role="status"
        aria-live="polite"
      >
        <div class="flex flex-wrap items-center justify-between gap-2 text-xs font-medium text-gray-700 tabular-nums">
          <span class="inline-flex items-center gap-1.5">
            <Loader2 class="size-3.5 animate-spin text-gray-500" aria-hidden="true" />
            <span>{{ t("recordPage.payload.workbench.scanned", { current: processedBytes, total: expectedBytes }) }}</span>
          </span>
          <span class="font-mono text-[11px] text-gray-500">{{ t("recordPage.payload.workbench.elapsed", { seconds: elapsedSeconds }) }}</span>
        </div>
        <Progress
          :model-value="progressPercent"
          class="h-1.5"
          :aria-label="t('recordPage.payload.workbench.scanned', { current: processedBytes, total: expectedBytes })"
        >
          <ProgressIndicator :style="{ transform: `translateX(-${100 - progressPercent}%)` }" />
        </Progress>
      </div>

      <!-- Main Result Viewport -->
      <div
        v-if="resultSlot"
        class="min-h-0 flex-1 overflow-y-auto overscroll-contain pr-0.5 transition-opacity"
        :class="active ? 'pointer-events-none opacity-55' : 'opacity-100'"
        data-payload-result-scroll
        tabindex="0"
      >
        <PayloadAnalysisResult
          :slot="resultSlot"
          :export-error="exportError"
          :search-highlight="activeMode === 'search' ? inputs.searchLiteral : ''"
          @export="emit('export')"
        />
      </div>

      <!-- Centered Loading State inside Viewport (replaces Pre-Run card in-place, 0px height jump) -->
      <div
        v-else-if="active"
        class="flex min-h-0 flex-1 flex-col items-center justify-center rounded-xl border border-dashed border-gray-200 bg-gray-50/40 px-6 py-10 text-center"
        role="status"
        aria-live="polite"
      >
        <div class="w-full max-w-md space-y-3 rounded-xl border border-gray-200/80 bg-white p-5 text-left shadow-2xs">
          <div class="flex items-center justify-between gap-2 text-xs font-medium text-gray-800 tabular-nums">
            <span class="inline-flex items-center gap-2">
              <Loader2 class="size-4 animate-spin text-gray-500" aria-hidden="true" />
              <span>{{ t("recordPage.payload.workbench.scanned", { current: processedBytes, total: expectedBytes }) }}</span>
            </span>
            <span class="font-mono text-[11px] text-gray-500">{{ t("recordPage.payload.workbench.elapsed", { seconds: elapsedSeconds }) }}</span>
          </div>
          <Progress
            :model-value="progressPercent"
            class="h-1.5"
            :aria-label="t('recordPage.payload.workbench.scanned', { current: processedBytes, total: expectedBytes })"
          >
            <ProgressIndicator :style="{ transform: `translateX(-${100 - progressPercent}%)` }" />
          </Progress>
          <div class="flex items-center justify-between gap-2 pt-0.5">
            <p class="text-[11px] text-gray-500 tabular-nums">
              {{ t("recordPage.payload.workbench.retained", { bytes: progress?.retainedInputBytes ?? 0 }) }}
            </p>
            <Button
              variant="ghost"
              size="sm"
              class="h-7 min-h-0 sm:h-7 sm:min-h-0 px-2 text-xs text-gray-600 hover:bg-gray-100 hover:text-gray-900"
              @click="$emit('cancel')"
            >
              {{ t("common.cancel") }}
            </Button>
          </div>
        </div>
      </div>

      <!-- Informative Pre-Run Artifact Card with In-Place Primary Action CTA -->
      <div
        v-else
        class="flex min-h-0 flex-1 flex-col items-center justify-center rounded-xl border border-dashed border-gray-200 bg-gray-50/40 px-6 py-10 text-center"
      >
        <div class="flex size-10 items-center justify-center rounded-xl border border-gray-200/80 bg-white text-gray-500 shadow-2xs">
          <component :is="modeIcons[activeMode]" class="size-5" aria-hidden="true" />
        </div>
        <p class="mt-3 text-sm font-semibold text-gray-900">
          {{ t("recordPage.payload.workbench.noResult") }}
        </p>
        <p class="mt-1 max-w-md text-xs leading-relaxed text-gray-500">
          {{
            activeMode === "inspect"
              ? t("recordPage.payload.workbench.viewer.clickStageHint")
              : t("recordPage.payload.workbench.noResultDescription")
          }}
        </p>

        <dl
          v-if="selectedArtifact && !(activeMode === 'search' && inputs.searchScope === 'all')"
          class="mt-5 grid w-full max-w-xl grid-cols-1 gap-2 rounded-xl border border-gray-200/80 bg-white p-3.5 text-left text-xs sm:grid-cols-3"
        >
          <div class="min-w-0">
            <dt class="text-[11px] text-gray-400">{{ t("recordPage.payload.workbench.viewer.size") }}</dt>
            <dd class="mt-0.5 font-mono font-medium text-gray-800 tabular-nums">
              {{ selectedArtifactSize ?? "—" }}
            </dd>
          </div>
          <div class="min-w-0">
            <dt class="text-[11px] text-gray-400">{{ t("recordPage.payload.workbench.viewer.contentType") }}</dt>
            <dd class="mt-0.5 truncate font-mono text-gray-700">
              {{ selectedArtifact.content_type ?? "—" }}
            </dd>
          </div>
          <div class="min-w-0">
            <dt class="text-[11px] text-gray-400">{{ t("recordPage.payload.workbench.viewer.sha256") }}</dt>
            <dd class="mt-0.5 truncate font-mono text-gray-600">
              {{ selectedArtifact.content_sha256 ? selectedArtifact.content_sha256.slice(0, 16) + "…" : "—" }}
            </dd>
          </div>
        </dl>

        <Button
          v-if="(activeMode === 'inspect' || activeMode === 'events') && unavailableReason === null"
          size="sm"
          class="mt-5 h-9 min-h-0 sm:h-9 sm:min-h-0 gap-1.5 rounded-lg bg-gray-900 px-5 text-xs font-medium text-white shadow-none hover:bg-gray-800"
          data-payload-primary-action
          @click="$emit('run')"
        >
          <Play class="size-3.5" aria-hidden="true" />
          <span>{{ actionLabel }}</span>
        </Button>
      </div>
    </div>
  </section>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import {
  AlertTriangle,
  Download,
  FileCode2,
  GitCompare,
  Loader2,
  MoreHorizontal,
  Play,
  Radio,
  Search,
  SlidersHorizontal,
} from "lucide-vue-next";
import { useI18n } from "vue-i18n";
import { Button } from "@/components/ui/button";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Progress, ProgressIndicator } from "@/components/ui/progress";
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
import PayloadStageMatrix from "./PayloadStageMatrix.vue";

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
  "select-stage": [stage: PayloadRouteStage];
  "update-input": [key: keyof PayloadWorkbenchInputs, value: string];
  run: [];
  cancel: [];
  download: [];
  export: [];
}>();
const { t } = useI18n();
const showEventFilters = ref(false);

const visibleModes = computed<PayloadAnalysisMode[]>(() => {
  const list: PayloadAnalysisMode[] = ["inspect", "search"];
  if (props.metadata?.actual_response_mode === "STREAMING" || props.activeMode === "events") {
    list.push("events");
  }
  if (props.activeMode === "compare") {
    list.push("compare");
  }
  return list;
});

const modeIcons = {
  inspect: FileCode2,
  compare: GitCompare,
  search: Search,
  events: Radio,
};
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
const submitIfReady = () => {
  if (props.active === null && unavailableReason.value === null) emit("run");
};

// First click selects the stage safely (shows size/metadata without fetching large bodies).
// Second click on an already-selected unloaded stage triggers load; clicking an already-loaded stage does nothing.
const handleStageSelect = (stage: PayloadRouteStage) => {
  if (stage !== props.activeStage) {
    emit("select-stage", stage);
    return;
  }
  if (
    props.activeMode === "inspect" &&
    !props.resultSlot &&
    props.active === null &&
    unavailableReason.value === null
  ) {
    emit("run");
  }
};

const handleDirectionSelect = (direction: "upstream" | "downstream" | "both") => {
  if (direction !== props.inputs.eventDirection) {
    emit("update-input", "eventDirection", direction);
    const targetStage: PayloadRouteStage =
      direction === "downstream" ? "downstream_response" : "upstream_response";
    if (targetStage !== props.activeStage) {
      emit("select-stage", targetStage);
    }
    return;
  }
  if (
    props.activeMode === "events" &&
    !props.resultSlot &&
    props.active === null &&
    unavailableReason.value === null
  ) {
    emit("run");
  }
};

const activeEventFilterCount = computed(() => {
  let count = 0;
  if (props.inputs.eventDispatch !== "all") count += 1;
  if (props.inputs.event.trim().length > 0) count += 1;
  if (props.inputs.eventId.trim().length > 0) count += 1;
  return count;
});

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
const selectedArtifactSize = computed(() => {
  const bytes = selectedArtifact.value?.original_size_bytes;
  if (bytes == null || bytes < 0) return null;
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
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
</script>
