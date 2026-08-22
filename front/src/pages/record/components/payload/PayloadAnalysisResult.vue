<template>
  <section class="space-y-3" aria-live="polite">
    <div class="flex flex-wrap items-center justify-end gap-2">
      <span v-if="copyStatus" class="text-xs text-gray-500" role="status">{{ copyStatus }}</span>
      <Button v-if="fullCopyText" variant="outline" size="sm" @click="copyRaw(fullCopyText)">
        <Copy class="mr-1.5 h-4 w-4" aria-hidden="true" />
        {{ t("recordPage.payload.output.copyComplete") }}
      </Button>
      <AlertDialog v-if="exportable">
        <AlertDialogTrigger as-child>
          <Button variant="outline" size="sm">
            <Download class="mr-1.5 h-4 w-4" aria-hidden="true" />
            {{ t("recordPage.payload.output.export") }}
          </Button>
        </AlertDialogTrigger>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>{{ t("recordPage.payload.output.exportTitle") }}</AlertDialogTitle>
            <AlertDialogDescription>
              {{ t("recordPage.payload.output.exportWarning") }}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <pre class="max-h-40 overflow-auto rounded-md bg-gray-50 p-3 font-mono text-xs whitespace-pre-wrap break-all">{{ parametersSummary }}</pre>
          <p v-if="exportError" class="text-xs text-red-600" role="alert">{{ exportError }}</p>
          <AlertDialogFooter>
            <AlertDialogCancel>{{ t("common.cancel") }}</AlertDialogCancel>
            <AlertDialogAction @click="$emit('export')">{{ t("recordPage.payload.output.confirmExport") }}</AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
    <div class="flex flex-wrap items-center gap-2">
      <Badge variant="outline" class="font-mono text-[10px]">
        {{ t(`recordPage.payload.workbench.completion.${slot.result.completion}`) }}
      </Badge>
      <Badge
        v-if="partialWarning"
        variant="outline"
        class="border-amber-200 text-[10px] text-amber-700"
      >
        {{ t("recordPage.payload.partialPrefixTitle") }}
      </Badge>
      <span class="text-xs text-gray-500">
        {{ t("recordPage.payload.workbench.resultResources", {
          nodes: slot.result.resources.retainedNodes,
          results: slot.result.resources.retainedResults,
        }) }}
      </span>
    </div>

    <template v-if="kind === 'json-inspect'">
      <PayloadJsonEvidence :evidence="result" />
    </template>

    <template v-else-if="kind === 'text-inspect'">
      <pre
        class="max-h-[32rem] overflow-auto rounded-md border border-gray-200 bg-gray-50 p-3 font-mono text-xs leading-5 whitespace-pre-wrap break-words text-gray-700"
        tabindex="0"
      >{{ result.text }}</pre>
    </template>

    <template v-else-if="kind === 'json-side-by-side'">
      <div class="border-y border-gray-100 py-3 text-sm text-gray-600">
        <p class="font-medium text-gray-800">
          {{ t(`recordPage.payload.workbench.sideBySide.${String(result.reason)}`) }}
        </p>
        <p v-if="result.reason === 'cross-wire'" class="mt-1 text-xs leading-5 text-gray-500">
          {{ t("recordPage.payload.workbench.transformHint") }}
        </p>
      </div>
      <div class="grid grid-cols-1 gap-4 lg:grid-cols-2">
        <div v-for="side in ['left', 'right']" :key="side" class="min-w-0 space-y-2">
          <p class="font-mono text-xs font-medium text-gray-600">
            {{ side === 'left' ? result.leftWireFamily : result.rightWireFamily }}
          </p>
          <PayloadJsonEvidence :evidence="asRecord(result[side])" />
        </div>
      </div>
    </template>

    <template v-else-if="kind === 'json-diff'">
      <p class="text-sm text-gray-600">
        {{ t("recordPage.payload.workbench.diffSummary", { count: result.differencesReturned }) }}
      </p>
      <div class="max-h-[36rem] divide-y divide-gray-100 overflow-auto rounded-md border border-gray-200" tabindex="0">
        <div v-for="(entry, index) in visibleItems(result.differences)" :key="index" class="p-3">
          <div class="flex flex-wrap items-center gap-2">
            <Badge variant="outline" class="font-mono text-[10px]">{{ entry.kind }}</Badge>
            <code class="break-all text-xs text-gray-700">{{ preview(entry.path) || "/" }}</code>
            <Button variant="ghost" size="sm" class="h-7 px-2" @click="copyPreview(entry.path)">
              {{ t("recordPage.payload.output.copyPath") }}
            </Button>
          </div>
          <div class="mt-2 grid grid-cols-1 gap-2 text-xs sm:grid-cols-2">
            <div v-for="side in ['left', 'right']" :key="side" class="flex min-w-0 items-start gap-1">
              <p class="min-w-0 flex-1 break-words text-gray-500">
                {{ side === 'left' ? 'L' : 'R' }} · {{ valueSummary(entry[side]) }}
              </p>
              <Button
                v-if="preview(asRecord(entry[side]).scalar)"
                variant="ghost"
                size="sm"
                class="h-7 px-2"
                @click="copyPreview(asRecord(entry[side]).scalar)"
              >
                {{ t("recordPage.payload.output.copyValue") }}
              </Button>
            </div>
          </div>
        </div>
      </div>
    </template>

    <template v-else-if="kind === 'text-search'">
      <p class="text-sm text-gray-600">
        {{ t("recordPage.payload.workbench.searchSummary", { count: result.totalHits }) }}
      </p>
      <div class="space-y-3">
        <div v-for="stage in array(result.stages)" :key="String(stage.streamId)" class="rounded-md border border-gray-200">
          <div class="flex flex-wrap items-center justify-between gap-2 border-b border-gray-100 bg-gray-50 px-3 py-2">
            <span class="font-mono text-xs text-gray-700">{{ stage.artifactKind }}</span>
            <span class="text-xs text-gray-500">
              [{{ asRecord(stage.scanRange).start }}, {{ asRecord(stage.scanRange).end }}) ·
              {{ readLabel(stage.readVerified) }}
            </span>
          </div>
          <div class="max-h-[28rem] divide-y divide-gray-100 overflow-auto" tabindex="0">
            <div v-for="hit in visibleItems(stage.hits)" :key="String(hit.occurrence)" class="p-3 text-xs">
              <p class="font-mono text-gray-500">
                #{{ hit.occurrence }} · {{ t("recordPage.payload.workbench.line", { line: hit.line }) }} ·
                [{{ asRecord(hit.applicationByteRange).start }}, {{ asRecord(hit.applicationByteRange).end }})
              </p>
              <p class="mt-1 break-words font-mono text-gray-800">
                {{ preview(hit.snippet) }}
                <span v-if="truncatedPreview(hit.snippet)" class="font-sans text-amber-700">{{ t("recordPage.payload.workbench.previewTruncated") }}</span>
              </p>
              <Button variant="ghost" size="sm" class="mt-1 h-7 px-2" @click="copyPreview(hit.snippet)">
                {{ t("recordPage.payload.output.copySnippet") }}
              </Button>
            </div>
          </div>
        </div>
      </div>
    </template>

    <template v-else-if="kind === 'sse-events'">
      <p class="text-sm text-gray-600">
        {{ t("recordPage.payload.workbench.eventsSummary", { count: result.totalMatchedRecords }) }}
      </p>
      <div class="space-y-3">
        <div v-for="stage in array(result.stages)" :key="String(stage.streamId)" class="rounded-md border border-gray-200">
          <div class="flex flex-wrap items-center justify-between gap-2 border-b border-gray-100 bg-gray-50 px-3 py-2">
            <span class="font-mono text-xs text-gray-700">{{ stage.direction }} · {{ stage.artifactKind }}</span>
            <span class="text-xs text-gray-500">
              {{ t("recordPage.payload.workbench.recordsScanned", { count: stage.recordsScanned }) }} ·
              {{ readLabel(stage.readVerified) }}
            </span>
          </div>
          <div class="max-h-[32rem] divide-y divide-gray-100 overflow-auto" tabindex="0">
            <article v-for="event in visibleItems(stage.matches)" :key="String(event.order)" class="space-y-1 p-3 text-xs">
              <p class="font-mono text-gray-500">
                #{{ event.order }} · [{{ asRecord(event.rawApplicationByteRange).start }}, {{ asRecord(event.rawApplicationByteRange).end }}) ·
                {{ event.dispatched ? t("recordPage.payload.workbench.dispatched") : t("recordPage.payload.workbench.notDispatched") }}
              </p>
              <p v-for="field in ['event', 'id', 'data']" :key="field" class="break-words" :class="field === 'data' ? 'font-mono' : ''">
                <span class="font-sans text-gray-400">{{ field }}</span>
                {{ preview(event[field]) || "/" }}
                <span v-if="truncatedPreview(event[field])" class="font-sans text-amber-700">{{ t("recordPage.payload.workbench.previewTruncated") }}</span>
              </p>
              <div class="flex flex-wrap gap-1 pt-1">
                <Button v-for="field in ['event', 'id', 'data']" :key="field" variant="ghost" size="sm" class="h-7 px-2" :disabled="!preview(event[field])" @click="copyPreview(event[field])">
                  {{ t("recordPage.payload.output.copyField", { field }) }}
                </Button>
              </div>
            </article>
          </div>
          <div v-if="stage.eofTail" class="border-t border-gray-100 bg-gray-50 p-3 text-xs">
            <p class="font-medium text-gray-600">{{ t("recordPage.payload.output.eofTail") }}</p>
            <p class="mt-1 break-words font-mono text-gray-700">
              {{ preview(stage.eofTail.preview) }}
              <span v-if="truncatedPreview(stage.eofTail.preview)" class="font-sans text-amber-700">{{ t("recordPage.payload.workbench.previewTruncated") }}</span>
            </p>
            <Button variant="ghost" size="sm" class="mt-1 h-7 px-2" @click="copyPreview(stage.eofTail.preview)">
              {{ t("recordPage.payload.output.copyEofTail") }}
            </Button>
          </div>
        </div>
      </div>
    </template>

    <div v-else class="rounded-md border border-red-100 bg-red-50/50 p-3" role="alert">
      <p class="text-sm font-medium text-red-700">
        {{ t("recordPage.payload.workbench.analysisUnavailable") }}
      </p>
      <p class="mt-1 break-all font-mono text-xs text-red-600">
        {{ String(result.code ?? slot.result.stopReason ?? kind) }}
      </p>
    </div>

    <Button
      v-if="itemCount > visibleCount"
      variant="outline"
      size="sm"
      @click="visibleCount += 200"
    >
      {{ t("recordPage.payload.workbench.showMore", { count: itemCount - visibleCount }) }}
    </Button>
  </section>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { Copy, Download } from "lucide-vue-next";
import { useI18n } from "vue-i18n";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
  AlertDialogTrigger,
} from "@/components/ui/alert-dialog";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import type { PayloadAnalysisResultSlot } from "../../composables/useRecordPayloadAnalysis";
import { canCopyText, copyText } from "@/utils/clipboard";
import {
  exportResultKind,
  markedPreviewText,
} from "../../payload-analysis/output";
import PayloadJsonEvidence from "./PayloadJsonEvidence.vue";

const props = defineProps<{
  slot: PayloadAnalysisResultSlot;
  exportError?: string | null;
}>();
defineEmits<{ export: [] }>();
const { t } = useI18n();
const visibleCount = ref(200);
const copyStatus = ref("");
const result = computed(() => props.slot.result.result as Record<string, unknown>);
const kind = computed(() => String(result.value.kind ?? "unknown"));
const partialWarning = computed(() => result.value.partialEvidenceWarning === true);
const exportable = computed(() => exportResultKind(props.slot) !== null);
const parametersSummary = computed(() => JSON.stringify(props.slot.parameters, null, 2));
const fullCopyText = computed(() => {
  const value =
    kind.value === "text-inspect"
      ? result.value.text
      : kind.value === "json-inspect"
        ? result.value.canonicalText
        : null;
  return typeof value === "string" && canCopyText(value) ? value : "";
});
const array = (value: unknown): Array<Record<string, any>> =>
  Array.isArray(value) ? (value as Array<Record<string, any>>) : [];
const asRecord = (value: unknown): Record<string, any> =>
  value && typeof value === "object" ? (value as Record<string, any>) : {};
const visibleItems = (value: unknown) => array(value).slice(0, visibleCount.value);
const preview = (value: unknown) => {
  if (typeof value === "string") return value;
  const object = asRecord(value);
  return typeof object.text === "string" ? object.text : "";
};
const truncatedPreview = (value: unknown) => asRecord(value).truncated === true;
const copyRaw = async (text: string) => {
  if (!canCopyText(text)) {
    copyStatus.value = t("recordPage.payload.output.copyTooLarge");
    return;
  }
  copyStatus.value = (await copyText(text))
    ? t("recordPage.payload.output.copied")
    : t("recordPage.payload.output.copyFailed");
};
const copyPreview = (value: unknown) => copyRaw(markedPreviewText(value));
const valueSummary = (value: unknown) => {
  const object = asRecord(value);
  if (!object.type) return "/";
  return `${object.type}: ${preview(object.scalar) || "/"}${
    truncatedPreview(object.scalar)
      ? t("recordPage.payload.workbench.previewTruncated")
      : ""
  }`;
};
const readLabel = (verified: unknown) =>
  verified === true
    ? t("recordPage.payload.workbench.readVerified")
    : t("recordPage.payload.workbench.readUnverified");
const itemCount = computed(() => {
  if (kind.value === "json-diff") return array(result.value.differences).length;
  if (kind.value === "text-search") {
    return array(result.value.stages).reduce((total, stage) => total + array(stage.hits).length, 0);
  }
  if (kind.value === "sse-events") {
    return array(result.value.stages).reduce((total, stage) => total + array(stage.matches).length, 0);
  }
  return 0;
});

watch(
  () => props.slot,
  () => {
    visibleCount.value = 200;
  },
);
</script>
