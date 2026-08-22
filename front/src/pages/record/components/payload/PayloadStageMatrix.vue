<template>
  <section :aria-labelledby="headingId" class="space-y-3">
    <div class="flex items-end justify-between gap-3 border-b border-gray-200 pb-2">
      <div>
        <h3 :id="headingId" class="text-sm font-semibold text-gray-900">
          {{ t("recordPage.payload.workbench.stageMatrix") }}
        </h3>
        <p class="mt-1 text-xs leading-5 text-gray-500">
          {{ t("recordPage.payload.workbench.stageMatrixDescription") }}
        </p>
      </div>
    </div>

    <div class="grid grid-cols-1 gap-2 lg:grid-cols-2 xl:grid-cols-4">
      <button
        v-for="stage in stages"
        :key="stage.route"
        type="button"
        class="min-w-0 rounded-lg border bg-white p-3 text-left outline-none transition focus-visible:ring-2 focus-visible:ring-gray-400 focus-visible:ring-offset-2"
        :class="
          stage.route === selectedStage
            ? 'border-gray-900 ring-1 ring-gray-900'
            : 'border-gray-200 hover:border-gray-400'
        "
        :aria-pressed="stage.route === selectedStage"
        @click="$emit('select', stage.route)"
      >
        <div class="flex items-start justify-between gap-2">
          <div class="min-w-0">
            <p class="font-mono text-[10px] tracking-wide text-gray-400 uppercase">
              {{ t("recordPage.payload.stage", { number: stage.number }) }}
            </p>
            <p class="mt-1 text-sm font-semibold text-gray-900">
              {{ stageTitle(stage.kind) }}
            </p>
          </div>
          <Badge
            variant="outline"
            class="shrink-0 font-mono text-[10px]"
            :class="badgeClass(stage.artifact)"
          >
            {{ stateLabel(stage.artifact) }}
          </Badge>
        </div>

        <dl class="mt-3 grid grid-cols-2 gap-x-3 gap-y-2 border-t border-gray-100 pt-3">
          <div>
            <dt class="text-[10px] text-gray-400 uppercase">
              {{ t("recordPage.payload.fields.captureOutcome") }}
            </dt>
            <dd class="mt-0.5 text-xs text-gray-700">
              {{ stage.artifact?.capture_outcome ?? t("recordPage.payload.states.notFormed") }}
            </dd>
          </div>
          <div>
            <dt class="text-[10px] text-gray-400 uppercase">
              {{ t("recordPage.payload.fields.objectState") }}
            </dt>
            <dd class="mt-0.5 text-xs text-gray-700">
              {{ stage.artifact?.object_state ?? "/" }}
            </dd>
          </div>
          <div>
            <dt class="text-[10px] text-gray-400 uppercase">
              {{ t("recordPage.payload.fields.contentType") }}
            </dt>
            <dd class="mt-0.5 break-all font-mono text-xs text-gray-700">
              {{ stage.artifact ? `${stage.artifact.content_type} / ${stage.artifact.content_encoding}` : "/" }}
            </dd>
          </div>
          <div>
            <dt class="text-[10px] text-gray-400 uppercase">
              {{ t("recordPage.payload.workbench.sizes") }}
            </dt>
            <dd class="mt-0.5 font-mono text-xs text-gray-700">
              {{ formatArtifactBytes(stage.artifact?.original_size_bytes ?? null) }} /
              {{ formatArtifactBytes(stage.artifact?.stored_size_bytes ?? null) }}
            </dd>
          </div>
        </dl>

        <div class="mt-3 border-t border-gray-100 pt-2">
          <p class="text-[10px] text-gray-400 uppercase">
            {{ t("recordPage.payload.workbench.readEligibility") }}
          </p>
          <p class="mt-0.5 text-xs leading-5 text-gray-600">
            {{ eligibilityLabel(stage.eligibility) }}
          </p>
          <p
            v-if="stage.artifact?.partial_reason"
            class="mt-1 break-words text-xs leading-5 text-amber-700"
          >
            {{ t("recordPage.payload.workbench.partialReason", { reason: stage.artifact.partial_reason }) }}
          </p>
          <p
            v-if="stage.artifact?.failure_code"
            class="mt-1 break-all font-mono text-xs leading-5 text-red-600"
          >
            {{ stage.artifact.failure_code }}
          </p>
        </div>
      </button>
    </div>
  </section>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import { Badge } from "@/components/ui/badge";
import type {
  RequestArtifactKind,
  RequestArtifactList,
  RequestArtifactMetadata,
} from "@/services/types";
import { formatArtifactBytes } from "../../composables/useRecordPayload";
import type { PayloadRouteStage } from "../../composables/useRecordQuery";
import {
  PAYLOAD_STAGE_DEFINITIONS,
  payloadArtifactFor,
  payloadReadEligibility,
  type PayloadReadEligibility,
} from "../../payload-analysis/workbench";

const props = defineProps<{
  metadata: RequestArtifactList | null;
  selectedStage: PayloadRouteStage;
}>();

defineEmits<{ select: [stage: PayloadRouteStage] }>();

const { t } = useI18n();
const headingId = "payload-stage-matrix-heading";
const stages = computed(() =>
  PAYLOAD_STAGE_DEFINITIONS.map((definition) => {
    const artifact = payloadArtifactFor(props.metadata, definition.kind);
    return {
      ...definition,
      artifact,
      eligibility: payloadReadEligibility(artifact),
    };
  }),
);

const stageKey = (kind: RequestArtifactKind) =>
  ({
    DOWNSTREAM_REQUEST: "downstreamRequest",
    UPSTREAM_REQUEST: "upstreamRequest",
    UPSTREAM_RESPONSE: "upstreamResponse",
    DOWNSTREAM_RESPONSE: "downstreamResponse",
  })[kind];
const stageTitle = (kind: RequestArtifactKind) =>
  t(`recordPage.payload.stages.${stageKey(kind)}.title`);
const eligibilityLabel = (value: PayloadReadEligibility) =>
  t(`recordPage.payload.workbench.eligibility.${value}`);
const stateLabel = (artifact: RequestArtifactMetadata | null) => {
  if (!artifact) return t("recordPage.payload.states.notFormed");
  if (artifact.capture_outcome === "FAILED") {
    return t("recordPage.payload.states.failed");
  }
  if (artifact.object_state === "PRESENT" && artifact.capture_outcome === "PARTIAL") {
    return t("recordPage.payload.states.partial");
  }
  return t(
    `recordPage.payload.states.${
      {
        PRESENT: "present",
        MISSING: "missing",
        CORRUPT: "corrupt",
        NOT_CREATED: "notCreated",
      }[artifact.object_state]
    }`,
  );
};
const badgeClass = (artifact: RequestArtifactMetadata | null) => {
  if (!artifact) return "border-gray-200 text-gray-500";
  if (artifact.capture_outcome === "FAILED" || artifact.object_state === "CORRUPT") {
    return "border-red-200 text-red-600";
  }
  if (artifact.capture_outcome === "PARTIAL") {
    return "border-amber-200 text-amber-700";
  }
  return "border-gray-300 text-gray-700";
};
</script>
