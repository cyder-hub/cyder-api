<template>
  <div class="space-y-5 p-4 sm:p-6">
    <div class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
      <div class="min-w-0">
        <h2 class="text-base font-semibold text-gray-900">
          {{ t("recordPage.payload.title") }}
        </h2>
        <p class="mt-1 max-w-3xl text-sm leading-6 text-gray-500">
          {{ t("recordPage.payload.description") }}
        </p>
      </div>
      <div
        v-if="actualMode"
        class="flex shrink-0 flex-wrap items-center gap-2"
        :aria-label="t('recordPage.payload.actual.summaryLabel')"
      >
        <Badge variant="outline" class="font-mono text-[10px]">
          {{ actualModeLabel(actualMode) }}
        </Badge>
        <Badge v-if="actualStatus !== null" variant="secondary" class="font-mono text-[10px]">
          HTTP {{ actualStatus }}
        </Badge>
      </div>
    </div>

    <div
      v-if="detailLoading && operation === null"
      class="flex items-center justify-center py-16"
      role="status"
    >
      <Loader2 class="h-5 w-5 animate-spin text-gray-500" aria-hidden="true" />
      <span class="ml-2 text-sm text-gray-500">
        {{ t("recordPage.detail.loading") }}
      </span>
    </div>

    <div
      v-else-if="detailError && operation === null"
      class="border-y border-gray-100 py-10 text-center"
      role="alert"
    >
      <p class="text-sm font-medium text-gray-700">
        {{ t("recordPage.detail.errorTitle") }}
      </p>
      <p class="mt-1 text-sm text-gray-500">{{ detailError }}</p>
      <Button variant="outline" size="sm" class="mt-4" @click="$emit('retry-detail')">
        {{ t("common.retry") }}
      </Button>
    </div>

    <div
      v-else-if="operation === 'MODELS_LIST'"
      class="flex flex-col items-center justify-center border-y border-gray-100 py-16 text-center"
    >
      <FileX2 class="h-10 w-10 stroke-1 text-gray-400" aria-hidden="true" />
      <p class="mt-4 text-sm font-medium text-gray-700">
        {{ t("recordPage.payload.modelsNotApplicableTitle") }}
      </p>
      <p class="mt-1 max-w-lg text-sm leading-6 text-gray-500">
        {{ t("recordPage.payload.modelsNotApplicableDescription") }}
      </p>
    </div>

    <div
      v-else-if="operation === null || (metadataLoading && !metadataLoaded)"
      class="flex items-center justify-center py-16"
      role="status"
    >
      <Loader2 class="h-5 w-5 animate-spin text-gray-500" aria-hidden="true" />
      <span class="ml-2 text-sm text-gray-500">
        {{ t("recordPage.payload.loading") }}
      </span>
    </div>

    <div
      v-else-if="metadataError && !metadata"
      class="border-y border-gray-100 py-10 text-center"
      role="alert"
    >
      <p class="text-sm font-medium text-gray-700">
        {{ t("recordPage.payload.metadataErrorTitle") }}
      </p>
      <p class="mt-1 text-sm text-gray-500">{{ metadataError }}</p>
      <Button variant="outline" size="sm" class="mt-4" @click="$emit('retry-metadata')">
        {{ t("common.retry") }}
      </Button>
    </div>

    <div v-else class="space-y-5">
      <div
        v-if="metadataError && metadata"
        class="flex flex-col gap-2 border-y border-gray-100 py-3 sm:flex-row sm:items-center sm:justify-between"
        role="alert"
      >
        <p class="text-xs text-red-600">{{ metadataError }}</p>
        <Button variant="ghost" size="sm" class="h-8 px-0" @click="$emit('retry-metadata')">
          {{ t("common.retry") }}
        </Button>
      </div>

      <section
        v-for="pair in pairs"
        :key="pair.id"
        class="space-y-3"
        :aria-labelledby="`${pair.id}-payload-pair-title`"
      >
        <div class="flex flex-col gap-2 border-b border-gray-200 pb-3 sm:flex-row sm:items-end sm:justify-between">
          <div>
            <h3 :id="`${pair.id}-payload-pair-title`" class="text-sm font-semibold text-gray-900">
              {{ pair.title }}
            </h3>
            <p class="mt-1 text-xs leading-5 text-gray-500">{{ pair.description }}</p>
          </div>
          <Badge
            v-if="pair.comparison"
            variant="outline"
            class="w-fit shrink-0 font-mono text-[10px]"
            :aria-label="pairComparisonLabel(pair.comparison)"
          >
            {{ pairComparisonLabel(pair.comparison) }}
          </Badge>
        </div>

        <div class="grid grid-cols-1 gap-4 lg:grid-cols-2">
          <article
            v-for="panel in pair.panels"
            :key="panel.kind"
            class="min-w-0 overflow-hidden rounded-lg border border-gray-200 bg-white"
            :aria-labelledby="`${panelId(panel.kind)}-title`"
            :aria-busy="panel.state.loadingAction !== null"
          >
            <div class="border-b border-gray-100 px-4 py-4">
              <div class="flex items-start justify-between gap-3">
                <div class="min-w-0">
                  <p class="font-mono text-[10px] tracking-wide text-gray-400 uppercase">
                    {{ t("recordPage.payload.stage", { number: panel.stage }) }}
                  </p>
                  <h4 :id="`${panelId(panel.kind)}-title`" class="mt-1 text-sm font-semibold text-gray-900">
                    {{ panel.title }}
                  </h4>
                  <p class="mt-1 text-xs leading-5 text-gray-500">
                    {{ panel.description }}
                  </p>
                </div>
                <Badge
                  variant="outline"
                  class="shrink-0 font-mono text-[10px]"
                  :class="panel.artifact ? stateBadgeClass(panel.artifact) : emptyStateBadgeClass(panel)"
                >
                  {{ panel.artifact ? artifactStateLabel(panel.artifact) : emptyPresentation(panel).badge }}
                </Badge>
              </div>
            </div>

            <div v-if="!panel.artifact" class="px-4 py-10 text-center">
              <FileQuestion class="mx-auto h-8 w-8 stroke-1 text-gray-400" aria-hidden="true" />
              <p class="mt-3 text-sm font-medium text-gray-700">
                {{ emptyPresentation(panel).title }}
              </p>
              <p class="mx-auto mt-1 max-w-sm text-xs leading-5 text-gray-500">
                {{ emptyPresentation(panel).description }}
              </p>
            </div>

            <template v-else>
              <dl class="divide-y divide-gray-100 px-4">
                <div
                  v-for="field in metadataFields(panel.artifact)"
                  :key="field.label"
                  class="grid grid-cols-[minmax(0,0.9fr)_minmax(0,1.1fr)] gap-3 py-2.5"
                >
                  <dt class="text-xs text-gray-500">{{ field.label }}</dt>
                  <dd
                    class="min-w-0 text-right text-xs text-gray-700"
                    :class="field.mono ? 'break-all font-mono' : ''"
                  >
                    {{ field.value }}
                  </dd>
                </div>
              </dl>

              <div
                v-if="panel.artifact.capture_outcome === 'PARTIAL'"
                class="border-t border-gray-100 bg-gray-50/70 px-4 py-3"
              >
                <p class="text-xs font-medium text-gray-700">
                  {{ t("recordPage.payload.partialPrefixTitle") }}
                </p>
                <p class="mt-1 text-xs leading-5 text-gray-500">
                  {{
                    t("recordPage.payload.partialPrefixDescription", {
                      reason: partialReasonLabel(panel.artifact.partial_reason),
                    })
                  }}
                </p>
              </div>

              <div
                v-if="panel.artifact.capture_outcome === 'FAILED'"
                class="border-t border-gray-100 bg-gray-50/70 px-4 py-3"
              >
                <p class="text-xs font-medium text-gray-700">
                  {{ t("recordPage.payload.captureFailedTitle") }}
                </p>
                <p class="mt-1 break-all font-mono text-xs text-gray-500">
                  {{ panel.artifact.failure_code ?? "/" }}
                </p>
              </div>

              <div
                v-if="downloadOnlyReason(panel.artifact)"
                class="border-t border-gray-100 px-4 py-3 text-xs leading-5 text-gray-500"
              >
                {{ downloadOnlyReason(panel.artifact) }}
              </div>

              <div
                v-if="panel.state.error"
                class="border-t border-gray-100 px-4 py-3"
                role="alert"
              >
                <p class="text-xs text-red-600">{{ panel.state.error }}</p>
                <Button
                  v-if="canDownloadArtifact(panel.artifact) && panel.state.lastAction"
                  variant="ghost"
                  size="sm"
                  class="mt-1 h-8 px-0 text-gray-600"
                  :aria-label="t('recordPage.payload.actions.retryStage', { stage: panel.title })"
                  @click="$emit('retry-content', panel.kind)"
                >
                  {{ t("common.retry") }}
                </Button>
              </div>

              <div
                v-if="panel.state.previewUnavailable === 'non-utf8'"
                class="border-t border-gray-100 px-4 py-4"
              >
                <p class="text-xs font-medium text-gray-700">
                  {{ t("recordPage.payload.preview.nonUtf8Title") }}
                </p>
                <p class="mt-1 text-xs leading-5 text-gray-500">
                  {{ t("recordPage.payload.preview.nonUtf8Description") }}
                </p>
              </div>

              <div
                v-if="panel.state.previewMode && panel.state.preview !== null"
                class="border-t border-gray-100"
              >
                <div class="flex items-center justify-between gap-3 px-4 py-2.5">
                  <span class="text-xs font-medium text-gray-600">
                    {{ t("recordPage.payload.preview.title") }}
                  </span>
                  <Badge variant="secondary" class="font-mono text-[10px]">
                    {{ previewModeLabel(panel.state.previewMode) }}
                  </Badge>
                </div>
                <pre
                  class="max-h-[24rem] overflow-auto border-t border-gray-100 bg-gray-50/70 p-4 font-mono text-xs leading-5 whitespace-pre-wrap break-words text-gray-700"
                  tabindex="0"
                  :aria-label="t('recordPage.payload.preview.stageLabel', { stage: panel.title })"
                >{{ panel.state.preview }}</pre>
              </div>

              <div
                v-if="canDownloadArtifact(panel.artifact)"
                class="flex flex-col gap-2 border-t border-gray-100 px-4 py-3 sm:flex-row"
              >
                <Button
                  v-if="canPreviewArtifact(panel.artifact)"
                  variant="outline"
                  size="sm"
                  class="w-full sm:w-auto"
                  :disabled="panel.state.loadingAction !== null"
                  :aria-label="t('recordPage.payload.actions.viewStage', { stage: panel.title })"
                  @click="$emit('preview', panel.kind)"
                >
                  <Eye class="mr-1.5 h-4 w-4" aria-hidden="true" />
                  {{ t("recordPage.payload.actions.view") }}
                </Button>
                <Button
                  variant="outline"
                  size="sm"
                  class="w-full sm:w-auto"
                  :disabled="panel.state.loadingAction !== null"
                  :aria-label="t('recordPage.payload.actions.downloadStage', { stage: panel.title })"
                  @click="$emit('download', panel.kind)"
                >
                  <Download class="mr-1.5 h-4 w-4" aria-hidden="true" />
                  {{ t("recordPage.payload.actions.download") }}
                </Button>
                <Button
                  v-if="panel.state.loadingAction"
                  variant="ghost"
                  size="sm"
                  class="w-full sm:ml-auto sm:w-auto"
                  :aria-label="t('recordPage.payload.actions.cancelStage', { stage: panel.title })"
                  @click="$emit('cancel', panel.kind)"
                >
                  <Loader2 class="mr-1.5 h-4 w-4 animate-spin" aria-hidden="true" />
                  {{ t("common.cancel") }}
                </Button>
                <span v-if="panel.state.loadingAction" class="sr-only" role="status" aria-live="polite">
                  {{ loadingActionLabel(panel.state.loadingAction, panel.title) }}
                </span>
              </div>
            </template>
          </article>
        </div>
      </section>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { Download, Eye, FileQuestion, FileX2, Loader2 } from "lucide-vue-next";
import { useI18n } from "vue-i18n";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import type {
  ActualResponseMode,
  RequestArtifactKind,
  RequestArtifactList,
  RequestArtifactMetadata,
  RequestOperation,
} from "@/services/types";
import {
  canDownloadArtifact,
  canPreviewArtifact,
  compareCompleteArtifactPair,
  formatArtifactBytes,
  MAX_INLINE_ARTIFACT_BYTES,
  type ArtifactContentAction,
  type ArtifactPairComparison,
  type ArtifactPreviewMode,
  type RequestArtifactContentState,
} from "../composables/useRecordPayload";
import { formatDate } from "../composables/recordFormat";

const props = defineProps<{
  operation: RequestOperation | null;
  actualResponseMode: ActualResponseMode | null;
  downstreamHttpStatus: number | null;
  detailLoading: boolean;
  detailError: string | null;
  metadataLoading: boolean;
  metadataError: string | null;
  metadataLoaded: boolean;
  metadata: RequestArtifactList | null;
  contentStates: Record<RequestArtifactKind, RequestArtifactContentState>;
}>();

defineEmits<{
  "retry-detail": [];
  "retry-metadata": [];
  "retry-content": [kind: RequestArtifactKind];
  preview: [kind: RequestArtifactKind];
  download: [kind: RequestArtifactKind];
  cancel: [kind: RequestArtifactKind];
}>();

const { t } = useI18n();
const actualMode = computed(
  () =>
    props.metadata
      ? props.metadata.actual_response_mode
      : props.actualResponseMode,
);
const actualStatus = computed(
  () =>
    props.metadata
      ? props.metadata.downstream_http_status
      : props.downstreamHttpStatus,
);
const artifact = (kind: RequestArtifactKind) =>
  props.metadata?.artifacts.find((entry) => entry.artifact_kind === kind) ?? null;
const isResponseKind = (kind: RequestArtifactKind) =>
  kind === "UPSTREAM_RESPONSE" || kind === "DOWNSTREAM_RESPONSE";
const panelId = (kind: RequestArtifactKind) =>
  `payload-${kind.toLowerCase().replaceAll("_", "-")}`;

const panels = computed(() => [
  {
    stage: 1,
    kind: "DOWNSTREAM_REQUEST" as const,
    title: t("recordPage.payload.stages.downstreamRequest.title"),
    description: t("recordPage.payload.stages.downstreamRequest.description"),
    artifact: artifact("DOWNSTREAM_REQUEST"),
    state: props.contentStates.DOWNSTREAM_REQUEST,
  },
  {
    stage: 2,
    kind: "UPSTREAM_REQUEST" as const,
    title: t("recordPage.payload.stages.upstreamRequest.title"),
    description: t("recordPage.payload.stages.upstreamRequest.description"),
    artifact: artifact("UPSTREAM_REQUEST"),
    state: props.contentStates.UPSTREAM_REQUEST,
  },
  {
    stage: 3,
    kind: "UPSTREAM_RESPONSE" as const,
    title: t("recordPage.payload.stages.upstreamResponse.title"),
    description: t("recordPage.payload.stages.upstreamResponse.description"),
    artifact: artifact("UPSTREAM_RESPONSE"),
    state: props.contentStates.UPSTREAM_RESPONSE,
  },
  {
    stage: 4,
    kind: "DOWNSTREAM_RESPONSE" as const,
    title: t("recordPage.payload.stages.downstreamResponse.title"),
    description: t("recordPage.payload.stages.downstreamResponse.description"),
    artifact: artifact("DOWNSTREAM_RESPONSE"),
    state: props.contentStates.DOWNSTREAM_RESPONSE,
  },
]);

const pairs = computed(() => {
  const requestPanels = panels.value.slice(0, 2);
  const responsePanels = panels.value.slice(2, 4);
  return [
    {
      id: "request",
      title: t("recordPage.payload.pairs.request.title"),
      description: t("recordPage.payload.pairs.request.description"),
      panels: requestPanels,
      comparison: compareCompleteArtifactPair(
        requestPanels[0]?.artifact,
        requestPanels[1]?.artifact,
      ),
    },
    {
      id: "response",
      title: t("recordPage.payload.pairs.response.title"),
      description: t("recordPage.payload.pairs.response.description"),
      panels: responsePanels,
      comparison: compareCompleteArtifactPair(
        responsePanels[0]?.artifact,
        responsePanels[1]?.artifact,
      ),
    },
  ];
});

const actualModeLabel = (mode: ActualResponseMode) =>
  t(`recordPage.payload.actual.modes.${mode}`);

const pairComparisonLabel = (comparison: ArtifactPairComparison) =>
  comparison === "equal"
    ? t("recordPage.payload.comparison.equal")
    : t("recordPage.payload.comparison.different");

const artifactStateLabel = (entry: RequestArtifactMetadata) => {
  if (entry.capture_outcome === "FAILED") {
    return t("recordPage.payload.states.failed");
  }
  if (entry.object_state === "PRESENT" && entry.capture_outcome === "PARTIAL") {
    return t("recordPage.payload.states.partial");
  }
  switch (entry.object_state) {
    case "PRESENT":
      return t("recordPage.payload.states.present");
    case "MISSING":
      return t("recordPage.payload.states.missing");
    case "CORRUPT":
      return t("recordPage.payload.states.corrupt");
    case "NOT_CREATED":
      return t("recordPage.payload.states.notCreated");
  }
};

const stateBadgeClass = (entry: RequestArtifactMetadata) => {
  if (entry.object_state === "CORRUPT" || entry.capture_outcome === "FAILED") {
    return "border-red-200 text-red-600";
  }
  if (entry.object_state === "MISSING") return "border-gray-300 text-gray-600";
  return "border-gray-200 text-gray-700";
};

type PayloadPanel = (typeof panels.value)[number];
type EmptyPresentation = {
  kind: "stage-not-formed" | "evidence-inconsistent";
  badge: string;
  title: string;
  description: string;
};

const emptyPresentation = (panel: PayloadPanel): EmptyPresentation => {
  const evidenceInconsistent =
    panel.state.errorKind === "evidence-inconsistent" ||
    (isResponseKind(panel.kind) && actualMode.value === "STREAMING") ||
    (panel.kind === "DOWNSTREAM_RESPONSE" &&
      actualMode.value === "NON_STREAMING" &&
      props.operation !== "MODELS_LIST");
  if (evidenceInconsistent) {
    return {
      kind: "evidence-inconsistent",
      badge: t("recordPage.payload.states.inconsistent"),
      title: t("recordPage.payload.empty.inconsistentTitle"),
      description: t("recordPage.payload.errors.evidenceInconsistent"),
    };
  }
  return {
    kind: "stage-not-formed",
    badge: t("recordPage.payload.states.notFormed"),
    title: t("recordPage.payload.notFormedTitle"),
    description: t(`recordPage.payload.stages.${stageKey(panel.kind)}.notFormed`),
  };
};

const emptyStateBadgeClass = (panel: PayloadPanel) =>
  emptyPresentation(panel).kind === "evidence-inconsistent"
    ? "border-red-200 text-red-600"
    : "border-gray-200 text-gray-600";

const stageKey = (kind: RequestArtifactKind) => {
  switch (kind) {
    case "DOWNSTREAM_REQUEST":
      return "downstreamRequest";
    case "UPSTREAM_REQUEST":
      return "upstreamRequest";
    case "UPSTREAM_RESPONSE":
      return "upstreamResponse";
    case "DOWNSTREAM_RESPONSE":
      return "downstreamResponse";
  }
};

const metadataFields = (entry: RequestArtifactMetadata) => [
  {
    label: t("recordPage.payload.fields.captureOutcome"),
    value:
      entry.capture_outcome === "COMPLETE"
        ? t("recordPage.payload.outcomes.complete")
        : entry.capture_outcome === "PARTIAL"
          ? t("recordPage.payload.outcomes.partial")
          : t("recordPage.payload.outcomes.failed"),
  },
  {
    label: t("recordPage.payload.fields.partialReason"),
    value:
      entry.partial_reason == null
        ? "/"
        : partialReasonLabel(entry.partial_reason),
  },
  {
    label: t("recordPage.payload.fields.objectState"),
    value: artifactStateLabel(entry),
  },
  {
    label: t("recordPage.payload.fields.contentType"),
    value: entry.content_type,
    mono: true,
  },
  {
    label: t("recordPage.payload.fields.contentEncoding"),
    value: entry.content_encoding,
    mono: true,
  },
  {
    label: t("recordPage.payload.fields.originalSize"),
    value: formatArtifactBytes(entry.original_size_bytes),
    mono: true,
  },
  {
    label: t("recordPage.payload.fields.storedSize"),
    value: formatArtifactBytes(entry.stored_size_bytes),
    mono: true,
  },
  {
    label: t("recordPage.payload.fields.contentHash"),
    value: entry.content_sha256 ?? "/",
    mono: true,
  },
  {
    label: t("recordPage.payload.fields.objectHash"),
    value: entry.object_sha256 ?? "/",
    mono: true,
  },
  {
    label: t("recordPage.payload.fields.capturedAt"),
    value: formatDate(entry.captured_at),
  },
  {
    label: t("recordPage.payload.fields.verifiedAt"),
    value:
      entry.last_verified_at == null
        ? t("recordPage.payload.neverVerified")
        : formatDate(entry.last_verified_at),
  },
];

const partialReasonLabel = (reason: RequestArtifactMetadata["partial_reason"]) =>
  reason == null ? "/" : t(`recordPage.payload.partialReasons.${reason}`);

const downloadOnlyReason = (entry: RequestArtifactMetadata) => {
  if (!canDownloadArtifact(entry) || canPreviewArtifact(entry)) return "";
  if (
    entry.original_size_bytes != null &&
    entry.original_size_bytes > MAX_INLINE_ARTIFACT_BYTES
  ) {
    return t("recordPage.payload.downloadOnly.tooLarge");
  }
  return t("recordPage.payload.downloadOnly.binaryOrEncoded");
};

const previewModeLabel = (mode: ArtifactPreviewMode) =>
  mode === "formatted-json"
    ? t("recordPage.payload.preview.formattedJson")
    : t("recordPage.payload.preview.plainText");

const loadingActionLabel = (action: ArtifactContentAction, stage: string) =>
  action === "preview"
    ? t("recordPage.payload.actions.loadingPreview", { stage })
    : t("recordPage.payload.actions.loadingDownload", { stage });
</script>
