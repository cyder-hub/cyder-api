<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import { Badge } from "@/components/ui/badge";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import type { RequestArtifactKind, RequestArtifactList, RequestArtifactMetadata } from "@/services/types";
import type { PayloadRouteStage } from "../../composables/useRecordQuery";
import type { PayloadAnalysisMode } from "../../payload-analysis/contracts";
import { PAYLOAD_STAGE_DEFINITIONS, payloadArtifactFor } from "../../payload-analysis/workbench";

const props = defineProps<{
  analysisMode: PayloadAnalysisMode;
  metadata: RequestArtifactList | null;
  selectedStage: PayloadRouteStage;
}>();
const emit = defineEmits<{ select: [stage: PayloadRouteStage] }>();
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
const visibleDefinitions = computed(() => {
  if (props.analysisMode === "events") {
    return PAYLOAD_STAGE_DEFINITIONS.filter(
      (stage) =>
        stage.route === "upstream_response" ||
        stage.route === "downstream_response",
    );
  }
  if (props.analysisMode === "compare") {
    return PAYLOAD_STAGE_DEFINITIONS.filter(
      (stage) =>
        stage.route === "downstream_request" ||
        stage.route === "upstream_response",
    );
  }
  return PAYLOAD_STAGE_DEFINITIONS;
});
const selectedRoute = computed<PayloadRouteStage>(() => {
  if (props.analysisMode === "events") {
    return props.selectedStage === "downstream_response"
      ? "downstream_response"
      : "upstream_response";
  }
  if (props.analysisMode === "compare") {
    return props.selectedStage === "upstream_response" ||
      props.selectedStage === "downstream_response"
      ? "upstream_response"
      : "downstream_request";
  }
  return props.selectedStage;
});
const stages = computed(() =>
  visibleDefinitions.value.map((stage) => ({
    ...stage,
    label:
      props.analysisMode === "compare"
        ? t(
            `recordPage.payload.pairs.${stage.route === "upstream_response" ? "response" : "request"}.title`,
          )
        : t(`recordPage.payload.stages.${stageKey(stage.kind)}.title`),
    artifact: payloadArtifactFor(props.metadata, stage.kind),
  })),
);
const current = computed(() =>
  stages.value.find((stage) => stage.route === selectedRoute.value),
);
</script>

<template>
  <div class="grid gap-1.5 sm:max-w-md">
    <span class="text-xs font-medium text-muted-foreground">
      {{ t(`recordPage.payload.workbench.stageMatrixModes.${analysisMode}`) }}
    </span>
    <Select
      :model-value="selectedRoute"
      @update:model-value="emit('select', String($event) as PayloadRouteStage)"
    >
      <SelectTrigger class="w-full">
        <SelectValue>
          <span class="flex min-w-0 items-center gap-2">
            <span class="truncate">{{ current?.label }}</span>
            <Badge variant="outline" class="ml-auto shrink-0 text-[10px]">{{ stateLabel(current?.artifact ?? null) }}</Badge>
          </span>
        </SelectValue>
      </SelectTrigger>
      <SelectContent>
        <SelectItem v-for="stage in stages" :key="stage.route" :value="stage.route">
          <span class="flex w-full items-center gap-3">
            <span>{{ stage.label }}</span>
            <span class="ml-auto text-xs text-muted-foreground">{{ stateLabel(stage.artifact) }}</span>
          </span>
        </SelectItem>
      </SelectContent>
    </Select>
  </div>
</template>
