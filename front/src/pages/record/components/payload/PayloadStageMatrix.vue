<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import { Badge } from "@/components/ui/badge";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import type { RequestArtifactKind, RequestArtifactList, RequestArtifactMetadata } from "@/services/types";
import type { PayloadRouteStage } from "../../composables/useRecordQuery";
import { PAYLOAD_STAGE_DEFINITIONS, payloadArtifactFor } from "../../payload-analysis/workbench";

const props = defineProps<{ metadata: RequestArtifactList | null; selectedStage: PayloadRouteStage }>();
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
const stages = computed(() => PAYLOAD_STAGE_DEFINITIONS.map((stage) => ({
  ...stage,
  label: t(`recordPage.payload.stages.${stageKey(stage.kind)}.title`),
  artifact: payloadArtifactFor(props.metadata, stage.kind),
})));
const current = computed(() => stages.value.find((stage) => stage.route === props.selectedStage));
</script>

<template>
  <div class="grid gap-1.5 sm:max-w-md">
    <span class="text-xs font-medium text-muted-foreground">{{ t("recordPage.payload.workbench.stageMatrix") }}</span>
    <Select :model-value="selectedStage" @update:model-value="emit('select', String($event) as PayloadRouteStage)">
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
