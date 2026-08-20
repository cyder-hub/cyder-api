<template>
  <div class="space-y-5 p-4 sm:p-6">
    <div>
      <h2 class="text-base font-semibold text-gray-900">
        {{ t("recordPage.payload.title") }}
      </h2>
      <p class="mt-1 text-sm leading-6 text-gray-500">
        {{ t("recordPage.payload.description") }}
      </p>
    </div>

    <div
      v-if="detailLoading && operation === null"
      class="flex items-center justify-center py-16"
    >
      <Loader2 class="h-5 w-5 animate-spin text-gray-500" />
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
      class="flex flex-col items-center justify-center py-16 text-center"
    >
      <FileX2 class="h-10 w-10 stroke-1 text-gray-400" />
      <p class="mt-4 text-sm font-medium text-gray-600">
        {{ t("recordPage.payload.modelsNotApplicableTitle") }}
      </p>
      <p class="mt-1 max-w-md text-sm leading-6 text-gray-500">
        {{ t("recordPage.payload.modelsNotApplicableDescription") }}
      </p>
    </div>

    <div
      v-else-if="operation === null || (metadataLoading && !metadataLoaded)"
      class="flex items-center justify-center py-16"
    >
      <Loader2 class="h-5 w-5 animate-spin text-gray-500" />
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

    <div v-else class="space-y-3">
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
      <div class="grid grid-cols-1 gap-4 lg:grid-cols-2">
        <section
          v-for="panel in panels"
          :key="panel.kind"
          class="min-w-0 overflow-hidden rounded-lg border border-gray-200 bg-white"
        >
          <div class="border-b border-gray-100 px-4 py-4">
            <div class="flex items-start justify-between gap-3">
              <div class="min-w-0">
                <h3 class="text-sm font-semibold text-gray-900">{{ panel.title }}</h3>
                <p class="mt-1 text-xs leading-5 text-gray-500">
                  {{ panel.description }}
                </p>
              </div>
              <Badge
                v-if="panel.artifact"
                variant="outline"
                class="shrink-0 font-mono text-[10px]"
                :class="stateBadgeClass(panel.artifact)"
              >
                {{ artifactStateLabel(panel.artifact) }}
              </Badge>
            </div>
          </div>

          <div v-if="!panel.artifact" class="px-4 py-10 text-center">
            <FileQuestion class="mx-auto h-8 w-8 stroke-1 text-gray-400" />
            <p class="mt-3 text-sm font-medium text-gray-600">
              {{ t("recordPage.payload.notFormedTitle") }}
            </p>
            <p class="mt-1 text-xs leading-5 text-gray-500">
              {{ notFormedDescription(panel.kind) }}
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
              v-if="panel.artifact.capture_outcome === 'FAILED'"
              class="border-t border-gray-100 bg-gray-50/70 px-4 py-3"
            >
            <p class="text-xs font-medium text-gray-600">
              {{ t("recordPage.payload.captureFailedTitle") }}
            </p>
            <p class="mt-1 break-all font-mono text-xs text-gray-500">
              {{ panel.artifact.failure_code }}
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
              variant="ghost"
              size="sm"
              class="mt-1 h-8 px-0 text-gray-600"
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
              @click="$emit('preview', panel.kind)"
            >
              <Loader2
                v-if="panel.state.loadingAction === 'preview'"
                class="mr-1.5 h-4 w-4 animate-spin"
              />
              <Eye v-else class="mr-1.5 h-4 w-4" />
              {{ t("recordPage.payload.actions.view") }}
            </Button>
            <Button
              variant="outline"
              size="sm"
              class="w-full sm:w-auto"
              :disabled="panel.state.loadingAction !== null"
              @click="$emit('download', panel.kind)"
            >
              <Loader2
                v-if="panel.state.loadingAction === 'download'"
                class="mr-1.5 h-4 w-4 animate-spin"
              />
              <Download v-else class="mr-1.5 h-4 w-4" />
              {{ t("recordPage.payload.actions.download") }}
            </Button>
            </div>
          </template>
        </section>
      </div>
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
  RequestArtifactKind,
  RequestArtifactList,
  RequestArtifactMetadata,
  RequestOperation,
} from "@/services/types";
import {
  canDownloadArtifact,
  canPreviewArtifact,
  formatArtifactBytes,
  MAX_INLINE_ARTIFACT_BYTES,
  type ArtifactPreviewMode,
  type RequestArtifactContentState,
} from "../composables/useRecordPayload";
import { formatDate } from "../composables/recordFormat";

const props = defineProps<{
  operation: RequestOperation | null;
  detailLoading: boolean;
  detailError: string | null;
  metadataLoading: boolean;
  metadataError: string | null;
  metadataLoaded: boolean;
  metadata: RequestArtifactList | null;
  downstreamState: RequestArtifactContentState;
  upstreamState: RequestArtifactContentState;
}>();

defineEmits<{
  "retry-detail": [];
  "retry-metadata": [];
  "retry-content": [kind: RequestArtifactKind];
  preview: [kind: RequestArtifactKind];
  download: [kind: RequestArtifactKind];
}>();

const { t } = useI18n();
const artifact = (kind: RequestArtifactKind) =>
  props.metadata?.artifacts.find((entry) => entry.artifact_kind === kind) ?? null;

const panels = computed(() => [
  {
    kind: "DOWNSTREAM_REQUEST" as const,
    title: t("recordPage.payload.downstream.title"),
    description: t("recordPage.payload.downstream.description"),
    artifact: artifact("DOWNSTREAM_REQUEST"),
    state: props.downstreamState,
  },
  {
    kind: "UPSTREAM_REQUEST" as const,
    title: t("recordPage.payload.upstream.title"),
    description: t("recordPage.payload.upstream.description"),
    artifact: artifact("UPSTREAM_REQUEST"),
    state: props.upstreamState,
  },
]);

const artifactStateLabel = (entry: RequestArtifactMetadata) => {
  if (entry.capture_outcome === "FAILED") {
    return t("recordPage.payload.states.failed");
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

const metadataFields = (entry: RequestArtifactMetadata) => [
  {
    label: t("recordPage.payload.fields.captureOutcome"),
    value:
      entry.capture_outcome === "COMPLETE"
        ? t("recordPage.payload.outcomes.complete")
        : t("recordPage.payload.outcomes.failed"),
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

const notFormedDescription = (kind: RequestArtifactKind) =>
  kind === "DOWNSTREAM_REQUEST"
    ? t("recordPage.payload.downstream.notFormed")
    : t("recordPage.payload.upstream.notFormed");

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
</script>
