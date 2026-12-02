<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import { Button } from "@/components/ui/button";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import type { RequestArtifactKind, RequestArtifactList, RequestArtifactMetadata } from "@/services/types";
import type { PayloadRouteStage } from "../../composables/useRecordQuery";
import type { PayloadAnalysisMode } from "../../payload-analysis/contracts";
import { PAYLOAD_STAGE_DEFINITIONS, payloadArtifactFor } from "../../payload-analysis/workbench";

type EventDirection = "upstream" | "downstream" | "both";

const props = defineProps<{
  analysisMode: PayloadAnalysisMode;
  metadata: RequestArtifactList | null;
  selectedStage: PayloadRouteStage;
  eventDirection?: EventDirection;
}>();
const emit = defineEmits<{
  select: [stage: PayloadRouteStage];
  "select-direction": [direction: EventDirection];
}>();
const { t } = useI18n();

const stageKey = (kind: RequestArtifactKind) => ({
  DOWNSTREAM_REQUEST: "downstreamRequest",
  UPSTREAM_REQUEST: "upstreamRequest",
  UPSTREAM_RESPONSE: "upstreamResponse",
  DOWNSTREAM_RESPONSE: "downstreamResponse",
})[kind];

const stateLabel = (artifact: RequestArtifactMetadata | null) => {
  if (!artifact) return t("recordPage.payload.states.notFormed");
  if (artifact.capture_outcome === "FAILED") return t("recordPage.payload.states.failed");
  if (artifact.capture_outcome === "PARTIAL") return t("recordPage.payload.states.partial");
  return t(`recordPage.payload.states.${({ PRESENT: "present", MISSING: "missing", CORRUPT: "corrupt", NOT_CREATED: "notCreated" })[artifact.object_state]}`);
};

const stateDotClass = (artifact: RequestArtifactMetadata | null) => {
  if (!artifact) return "bg-gray-300";
  if (artifact.capture_outcome === "FAILED" || artifact.object_state === "CORRUPT" || artifact.object_state === "MISSING") return "bg-red-500";
  if (artifact.capture_outcome === "PARTIAL") return "bg-amber-500";
  if (artifact.object_state === "PRESENT") return "bg-emerald-500";
  return "bg-gray-300";
};

const isPresent = (artifact: RequestArtifactMetadata | null) =>
  Boolean(
    artifact &&
      (artifact.capture_outcome === "COMPLETE" || artifact.capture_outcome === "PARTIAL") &&
      artifact.object_state === "PRESENT",
  );

const formatSize = (bytes: number | null | undefined) => {
  if (bytes == null || bytes < 0) return null;
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
};

interface StageCardItem {
  value: string;
  route: PayloadRouteStage;
  direction?: EventDirection;
  label: string;
  size: string | null;
  stateText: string;
  dotClass: string;
  contentType: string | null;
  readable: boolean;
}

const items = computed<StageCardItem[]>(() => {
  if (props.analysisMode === "events") {
    const upstream = payloadArtifactFor(props.metadata, "UPSTREAM_RESPONSE");
    const downstream = payloadArtifactFor(props.metadata, "DOWNSTREAM_RESPONSE");
    const list: StageCardItem[] = [
      {
        value: "upstream",
        route: "upstream_response",
        direction: "upstream",
        label: t("recordPage.payload.stages.upstreamResponse.title"),
        size: formatSize(upstream?.original_size_bytes),
        stateText: stateLabel(upstream),
        dotClass: stateDotClass(upstream),
        contentType: upstream?.content_type?.split(";")[0] ?? null,
        readable: isPresent(upstream),
      },
      {
        value: "downstream",
        route: "downstream_response",
        direction: "downstream",
        label: t("recordPage.payload.stages.downstreamResponse.title"),
        size: formatSize(downstream?.original_size_bytes),
        stateText: stateLabel(downstream),
        dotClass: stateDotClass(downstream),
        contentType: downstream?.content_type?.split(";")[0] ?? null,
        readable: isPresent(downstream),
      },
    ];
    if (isPresent(upstream) && isPresent(downstream)) {
      const combinedBytes =
        (upstream?.original_size_bytes ?? 0) + (downstream?.original_size_bytes ?? 0);
      list.push({
        value: "both",
        route: "upstream_response",
        direction: "both",
        label: t("recordPage.payload.workbench.viewer.bothResponses"),
        size: formatSize(combinedBytes),
        stateText: t("recordPage.payload.states.present"),
        dotClass: "bg-emerald-500",
        contentType: "SSE",
        readable: true,
      });
    }
    return list;
  }

  const defs =
    props.analysisMode === "compare"
      ? PAYLOAD_STAGE_DEFINITIONS.filter(
          (stage) =>
            stage.route === "downstream_request" ||
            stage.route === "upstream_response",
        )
      : PAYLOAD_STAGE_DEFINITIONS;

  return defs.map((stage) => {
    const artifact = payloadArtifactFor(props.metadata, stage.kind);
    return {
      value: stage.route,
      route: stage.route,
      label:
        props.analysisMode === "compare"
          ? t(
              `recordPage.payload.pairs.${stage.route === "upstream_response" ? "response" : "request"}.title`,
            )
          : t(`recordPage.payload.stages.${stageKey(stage.kind)}.title`),
      size: formatSize(artifact?.original_size_bytes),
      stateText: stateLabel(artifact),
      dotClass: stateDotClass(artifact),
      contentType: artifact?.content_type?.split(";")[0] ?? null,
      readable: isPresent(artifact),
    };
  });
});

const selectedValue = computed(() => {
  if (props.analysisMode === "events") {
    return props.eventDirection ?? (props.selectedStage === "downstream_response" ? "downstream" : "upstream");
  }
  if (props.analysisMode === "compare") {
    return props.selectedStage === "upstream_response" ||
      props.selectedStage === "downstream_response"
      ? "upstream_response"
      : "downstream_request";
  }
  return props.selectedStage;
});

const current = computed(
  () => items.value.find((item) => item.value === selectedValue.value) ?? items.value[0],
);

const labelText = computed(() =>
  t(`recordPage.payload.workbench.stageMatrixModes.${props.analysisMode}`),
);

const selectItem = (value: string) => {
  const item = items.value.find((entry) => entry.value === value);
  if (!item) return;
  if (props.analysisMode === "events" && item.direction) {
    emit("select-direction", item.direction);
  } else {
    emit("select", item.route);
  }
};
</script>

<template>
  <div class="space-y-1.5">
    <!-- Mobile Compact Select -->
    <div class="space-y-1 sm:hidden">
      <p class="text-[11px] font-medium text-gray-500">{{ labelText }}</p>
      <Select :model-value="selectedValue" @update:model-value="selectItem(String($event))">
        <SelectTrigger class="h-9 min-h-0 w-full rounded-lg border-gray-200 bg-white text-xs shadow-none" :aria-label="labelText">
          <SelectValue>
            <span class="flex min-w-0 items-center gap-2">
              <span
                class="size-1.5 shrink-0 rounded-full"
                :class="current?.dotClass ?? 'bg-gray-300'"
                aria-hidden="true"
              />
              <span class="truncate font-medium text-gray-900">{{ current?.label }}</span>
              <span class="ml-auto shrink-0 font-mono text-[11px] text-gray-500">
                {{ current?.size ?? current?.stateText }}
              </span>
            </span>
          </SelectValue>
        </SelectTrigger>
        <SelectContent>
          <SelectItem v-for="item in items" :key="item.value" :value="item.value">
            <span class="flex w-full items-center gap-2.5">
              <span
                class="size-1.5 shrink-0 rounded-full"
                :class="item.dotClass"
                aria-hidden="true"
              />
              <span>{{ item.label }}</span>
              <span class="ml-auto text-xs text-gray-500">{{ item.size ?? item.stateText }}</span>
            </span>
          </SelectItem>
        </SelectContent>
      </Select>
    </div>

    <!-- Desktop Visual Pipeline Stage Cards -->
    <div
      class="hidden gap-2 sm:grid"
      :class="
        items.length === 2
          ? 'grid-cols-2'
          : items.length === 3
            ? 'grid-cols-3'
            : 'grid-cols-2 lg:grid-cols-4'
      "
    >
      <Button
        v-for="item in items"
        :key="item.value"
        type="button"
        variant="outline"
        class="h-auto min-h-0 sm:h-auto sm:min-h-0 cursor-pointer flex-col items-stretch justify-between gap-1.5 rounded-xl px-3 py-2.5 text-left shadow-none transition-all"
        :class="
          selectedValue === item.value
            ? 'border-gray-900 bg-gray-900/[0.03] ring-1 ring-gray-900/10 hover:bg-gray-900/[0.05]'
            : item.readable
              ? 'border-gray-200/90 bg-white hover:border-gray-300 hover:bg-gray-50/70'
              : 'border-gray-200/70 bg-gray-50/40 opacity-75 hover:border-gray-300'
        "
        :aria-pressed="selectedValue === item.value"
        @click="selectItem(item.value)"
      >
        <div class="flex min-w-0 items-center justify-between gap-2">
          <span class="flex min-w-0 items-center gap-1.5">
            <span
              class="size-1.5 shrink-0 rounded-full"
              :class="item.dotClass"
              aria-hidden="true"
            />
            <span
              class="truncate text-xs font-semibold"
              :class="selectedValue === item.value ? 'text-gray-900' : 'text-gray-700'"
            >{{ item.label }}</span>
          </span>
          <span
            v-if="item.size"
            class="shrink-0 font-mono text-[11px] font-medium text-gray-500 tabular-nums"
          >{{ item.size }}</span>
        </div>
        <div class="flex min-w-0 items-center justify-between gap-2 text-[11px] font-normal text-gray-500">
          <span class="truncate">{{ item.stateText }}</span>
          <span
            v-if="item.contentType"
            class="max-w-28 truncate font-mono text-[10px] text-gray-400"
          >{{ item.contentType }}</span>
        </div>
      </Button>
    </div>
  </div>
</template>
