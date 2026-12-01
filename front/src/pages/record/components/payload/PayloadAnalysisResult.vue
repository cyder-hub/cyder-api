<template>
  <section class="select-text space-y-3" aria-live="polite">
    <!-- Compact Unified Result Status & Action Header -->
    <div class="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-gray-200/80 bg-gray-50/60 px-3 py-2">
      <div class="flex flex-wrap items-center gap-2">
        <span
          class="inline-flex items-center gap-1.5 rounded-full px-2 py-0.5 text-[11px] font-medium"
          :class="completionBadgeClass"
        >
          <span class="size-1.5 rounded-full" :class="completionDotClass" aria-hidden="true" />
          <span>{{ t(`recordPage.payload.workbench.completion.${slot.result.completion}`) }}</span>
        </span>
        <span
          v-if="partialWarning"
          class="inline-flex items-center rounded-full border border-amber-200 bg-amber-50 px-2 py-0.5 text-[11px] font-medium text-amber-700"
        >
          {{ t("recordPage.payload.partialPrefixTitle") }}
        </span>
        <span class="text-xs text-gray-500 tabular-nums">
          {{ t("recordPage.payload.workbench.resultResources", {
            nodes: slot.result.resources.retainedNodes,
            results: slot.result.resources.retainedResults,
          }) }}
        </span>
      </div>

      <div class="flex flex-wrap items-center gap-1.5">
        <span v-if="copyStatus" class="text-xs font-medium text-emerald-700" role="status">{{ copyStatus }}</span>
        <template v-if="kind === 'sse-events' && itemCount > 0">
          <Button
            variant="outline"
            size="sm"
            class="h-7 min-h-0 sm:h-7 sm:min-h-0 gap-1 rounded-md border-gray-200 bg-white px-2.5 text-xs text-gray-700 shadow-none hover:bg-gray-50"
            @click="toggleAllSseEvents"
          >
            <ChevronsDownUp v-if="sseAllExpanded" class="size-3.5 text-gray-500" aria-hidden="true" />
            <ChevronsUpDown v-else class="size-3.5 text-gray-500" aria-hidden="true" />
            <span>{{ t(sseAllExpanded ? "recordPage.payload.workbench.viewer.collapseAll" : "recordPage.payload.workbench.viewer.expandAll") }}</span>
          </Button>
          <Button
            v-if="sseAllCopyText"
            variant="outline"
            size="sm"
            class="h-7 min-h-0 sm:h-7 sm:min-h-0 gap-1 rounded-md border-gray-200 bg-white px-2.5 text-xs text-gray-700 shadow-none hover:bg-gray-50"
            @click="copyRaw(sseAllCopyText)"
          >
            <Copy class="size-3.5 text-gray-500" aria-hidden="true" />
            <span>{{ t("recordPage.payload.workbench.viewer.copyAllEvents") }}</span>
          </Button>
        </template>
        <Button
          v-if="fullCopyText"
          variant="outline"
          size="sm"
          class="h-7 min-h-0 sm:h-7 sm:min-h-0 gap-1 rounded-md border-gray-200 bg-white px-2.5 text-xs text-gray-700 shadow-none hover:bg-gray-50"
          @click="copyRaw(fullCopyText)"
        >
          <Copy class="size-3.5 text-gray-500" aria-hidden="true" />
          <span>{{ t("recordPage.payload.output.copyComplete") }}</span>
        </Button>
        <AlertDialog v-if="exportable">
          <AlertDialogTrigger as-child>
            <Button
              variant="outline"
              size="sm"
              class="h-7 min-h-0 sm:h-7 sm:min-h-0 gap-1 rounded-md border-gray-200 bg-white px-2.5 text-xs text-gray-700 shadow-none hover:bg-gray-50"
            >
              <Download class="size-3.5 text-gray-500" aria-hidden="true" />
              <span>{{ t("recordPage.payload.output.export") }}</span>
            </Button>
          </AlertDialogTrigger>
          <AlertDialogContent>
            <AlertDialogHeader>
              <AlertDialogTitle>{{ t("recordPage.payload.output.exportTitle") }}</AlertDialogTitle>
              <AlertDialogDescription>
                {{ t("recordPage.payload.output.exportWarning") }}
              </AlertDialogDescription>
            </AlertDialogHeader>
            <pre class="max-h-40 overflow-auto rounded-lg border border-gray-200/80 bg-gray-50 p-3 font-mono text-xs whitespace-pre-wrap break-all text-gray-700">{{ parametersSummary }}</pre>
            <p v-if="exportError" class="text-xs text-red-600" role="alert">{{ exportError }}</p>
            <AlertDialogFooter>
              <AlertDialogCancel>{{ t("common.cancel") }}</AlertDialogCancel>
              <AlertDialogAction @click="$emit('export')">{{ t("recordPage.payload.output.confirmExport") }}</AlertDialogAction>
            </AlertDialogFooter>
          </AlertDialogContent>
        </AlertDialog>
      </div>
    </div>

    <template v-if="kind === 'json-inspect'">
      <PayloadJsonEvidence :evidence="result" />
    </template>

    <template v-else-if="kind === 'text-inspect'">
      <pre
        class="select-text max-h-[36rem] overflow-auto rounded-xl border border-gray-200 bg-gray-50/50 p-4 font-mono text-xs leading-relaxed whitespace-pre-wrap break-words text-gray-800"
        tabindex="0"
      >{{ result.text }}</pre>
    </template>

    <template v-else-if="kind === 'json-side-by-side'">
      <div class="flex items-center justify-between gap-2 rounded-lg border border-gray-200/80 bg-gray-50/70 px-3.5 py-2.5 text-xs text-gray-700">
        <p class="font-medium text-gray-800">
          {{ t(`recordPage.payload.workbench.sideBySide.${String(result.reason)}`) }}
        </p>
        <HelpHint v-if="result.reason === 'cross-wire'" :label="t('common.details')" :content="t('recordPage.payload.workbench.transformHint')" />
      </div>
      <div class="grid grid-cols-1 gap-4 lg:grid-cols-2">
        <div v-for="side in ['left', 'right']" :key="side" class="min-w-0 space-y-2">
          <div class="flex items-center gap-2">
            <span class="rounded bg-gray-100 px-2 py-0.5 font-mono text-[11px] font-medium text-gray-700">
              {{ side === 'left' ? result.leftWireFamily : result.rightWireFamily }}
            </span>
          </div>
          <PayloadJsonEvidence :evidence="asRecord(result[side])" />
        </div>
      </div>
    </template>

    <template v-else-if="kind === 'json-diff'">
      <p class="text-xs font-medium text-gray-600">
        {{ t("recordPage.payload.workbench.diffSummary", { count: result.differencesReturned }) }}
      </p>
      <div class="divide-y divide-gray-100 overflow-hidden rounded-xl border border-gray-200 bg-white" tabindex="0">
        <div v-for="(entry, index) in visibleItems(result.differences)" :key="index" class="p-3.5">
          <div class="flex flex-wrap items-center justify-between gap-2">
            <div class="flex min-w-0 flex-wrap items-center gap-2">
              <span
                class="inline-flex items-center rounded-full px-2 py-0.5 font-mono text-[10px] font-semibold uppercase"
                :class="diffKindClass(String(entry.kind))"
              >{{ entry.kind }}</span>
              <code class="break-all rounded bg-gray-100/80 px-1.5 py-0.5 text-xs text-gray-800">{{ preview(entry.path) || "/" }}</code>
            </div>
            <Button variant="ghost" size="sm" class="h-7 min-h-0 sm:h-7 sm:min-h-0 px-2 text-xs text-gray-500 hover:text-gray-900" @click="copyPreview(entry.path)">
              {{ t("recordPage.payload.output.copyPath") }}
            </Button>
          </div>
          <div class="mt-2.5 grid grid-cols-1 gap-2.5 text-xs sm:grid-cols-2">
            <div
              v-for="side in ['left', 'right']"
              :key="side"
              class="flex min-w-0 items-start justify-between gap-2 rounded-lg border px-3 py-2"
              :class="side === 'left' ? 'border-red-100 bg-red-50/30' : 'border-emerald-100 bg-emerald-50/30'"
            >
              <p class="min-w-0 flex-1 break-words font-mono text-[11px] text-gray-700 select-text">
                <span class="mr-1.5 font-semibold" :class="side === 'left' ? 'text-red-600' : 'text-emerald-700'">{{ side === 'left' ? '−' : '+' }}</span>
                {{ valueSummary(entry[side]) }}
              </p>
              <Button
                v-if="preview(asRecord(entry[side]).scalar)"
                variant="ghost"
                size="sm"
                class="h-6 min-h-0 sm:h-6 sm:min-h-0 shrink-0 px-1.5 text-[11px] text-gray-500 hover:text-gray-900"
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
      <p class="text-xs font-medium text-gray-600">
        {{ t("recordPage.payload.workbench.searchSummary", { count: result.totalHits }) }}
      </p>
      <div class="space-y-3">
        <div v-for="stage in array(result.stages)" :key="String(stage.streamId)" class="overflow-hidden rounded-xl border border-gray-200 bg-white">
          <div class="flex flex-wrap items-center justify-between gap-2 border-b border-gray-100 bg-gray-50/70 px-3.5 py-2">
            <span class="font-mono text-xs font-medium text-gray-800">{{ stage.artifactKind }}</span>
            <span class="font-mono text-[11px] text-gray-500">
              [{{ asRecord(stage.scanRange).start }}, {{ asRecord(stage.scanRange).end }}) ·
              {{ readLabel(stage.readVerified) }}
            </span>
          </div>
          <div class="divide-y divide-gray-100" tabindex="0">
            <div v-for="hit in visibleItems(stage.hits)" :key="String(hit.occurrence)" class="flex items-start justify-between gap-3 px-3.5 py-2.5 text-xs hover:bg-gray-50/60">
              <div class="min-w-0 flex-1 space-y-1">
                <div class="flex flex-wrap items-center gap-1.5 font-mono text-[11px] text-gray-500">
                  <span class="rounded bg-gray-100 px-1.5 py-0.5 font-medium text-gray-700">#{{ hit.occurrence }}</span>
                  <span>{{ t("recordPage.payload.workbench.line", { line: hit.line }) }}</span>
                  <span class="text-gray-300">·</span>
                  <span>[{{ asRecord(hit.applicationByteRange).start }}, {{ asRecord(hit.applicationByteRange).end }})</span>
                </div>
                <p class="select-text break-words font-mono text-xs leading-relaxed text-gray-800">
                  <template v-for="(part, pIdx) in highlightSegments(preview(hit.snippet))" :key="pIdx">
                    <mark v-if="part.hit" class="rounded bg-amber-200/80 px-0.5 text-gray-900">{{ part.text }}</mark>
                    <template v-else>{{ part.text }}</template>
                  </template>
                  <span v-if="truncatedPreview(hit.snippet)" class="font-sans text-amber-700">{{ t("recordPage.payload.workbench.previewTruncated") }}</span>
                </p>
              </div>
              <Button variant="ghost" size="sm" class="h-7 min-h-0 sm:h-7 sm:min-h-0 shrink-0 px-2 text-xs text-gray-500 hover:text-gray-900" @click="copyPreview(hit.snippet)">
                {{ t("recordPage.payload.output.copySnippet") }}
              </Button>
            </div>
          </div>
        </div>
      </div>
    </template>

    <template v-else-if="kind === 'sse-events'">
      <p class="text-xs font-medium text-gray-600">
        {{ t("recordPage.payload.workbench.eventsSummary", { count: result.totalMatchedRecords }) }}
      </p>
      <div class="space-y-3">
        <div v-for="stage in array(result.stages)" :key="String(stage.streamId)" class="overflow-hidden rounded-xl border border-gray-200 bg-white">
          <div class="flex flex-wrap items-center justify-between gap-2 border-b border-gray-100 bg-gray-50/70 px-3.5 py-2">
            <span class="font-mono text-xs font-medium text-gray-800">{{ stage.direction }} · {{ stage.artifactKind }}</span>
            <span class="text-[11px] text-gray-500">
              {{ t("recordPage.payload.workbench.recordsScanned", { count: stage.recordsScanned }) }} ·
              {{ readLabel(stage.readVerified) }}
            </span>
          </div>
          <div class="divide-y divide-gray-100" tabindex="0">
            <SseEventRow
              v-for="event in sseItems(stage)"
              :key="String(event.order)"
              :event="event"
              :direction="stage.direction"
              :expand-token="sseExpandToken"
              @copy="copyPreview"
            />
          </div>
          <div v-if="stage.eofTail" class="border-t border-gray-100 bg-gray-50/70 p-3 text-xs">
            <p class="font-medium text-gray-700">{{ t("recordPage.payload.output.eofTail") }}</p>
            <p class="mt-1 select-text break-words font-mono text-gray-700">
              {{ preview(stage.eofTail.preview) }}
              <span v-if="truncatedPreview(stage.eofTail.preview)" class="font-sans text-amber-700">{{ t("recordPage.payload.workbench.previewTruncated") }}</span>
            </p>
            <Button variant="ghost" size="sm" class="mt-1 h-7 min-h-0 px-2 text-xs text-gray-600" @click="copyPreview(stage.eofTail.preview)">
              {{ t("recordPage.payload.output.copyEofTail") }}
            </Button>
          </div>
        </div>
      </div>
    </template>

    <div v-else class="rounded-lg border border-red-200/80 bg-red-50/80 p-3.5" role="alert">
      <p class="text-xs font-semibold text-red-700">
        {{ t("recordPage.payload.workbench.analysisUnavailable") }}
      </p>
      <p class="mt-1 break-all font-mono text-[11px] text-red-600">
        {{ String(result.code ?? slot.result.stopReason ?? kind) }}
      </p>
    </div>

    <Button
      v-if="itemCount > visibleCount"
      variant="outline"
      size="sm"
      class="h-8 min-h-0 text-xs"
      @click="visibleCount += 200"
    >
      {{ t("recordPage.payload.workbench.showMore", { count: itemCount - visibleCount }) }}
    </Button>
  </section>
</template>

<script setup lang="ts">
import HelpHint from "@/components/HelpHint.vue";
import { computed, ref, watch } from "vue";
import { ChevronsDownUp, ChevronsUpDown, Copy, Download } from "lucide-vue-next";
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
import { Button } from "@/components/ui/button";
import type { PayloadAnalysisResultSlot } from "../../composables/useRecordPayloadAnalysis";
import { canCopyText, copyText } from "@/utils/clipboard";
import {
  exportResultKind,
  markedPreviewText,
} from "../../payload-analysis/output";
import type { SseRecordView } from "../../payload-analysis/sse/parser";
import PayloadJsonEvidence from "./PayloadJsonEvidence.vue";
import SseEventRow from "./SseEventRow.vue";

const props = defineProps<{
  slot: PayloadAnalysisResultSlot;
  exportError?: string | null;
  searchHighlight?: string;
}>();
defineEmits<{ export: [] }>();
const { t } = useI18n();
const visibleCount = ref(200);
const copyStatus = ref("");
const sseAllExpanded = ref(false);
const sseExpandToken = ref<{ open: boolean; seq: number } | null>(null);
const result = computed(() => props.slot.result.result as Record<string, unknown>);
const kind = computed(() => String(result.value.kind ?? "unknown"));
const partialWarning = computed(() => result.value.partialEvidenceWarning === true);
const exportable = computed(() => exportResultKind(props.slot) !== null);
const parametersSummary = computed(() => JSON.stringify(props.slot.parameters, null, 2));
const completionBadgeClass = computed(() => {
  const c = props.slot.result.completion;
  if (c === "complete") return "bg-emerald-50 text-emerald-700";
  if (c === "truncated") return "bg-amber-50 text-amber-700";
  return "bg-gray-100 text-gray-600";
});
const completionDotClass = computed(() => {
  const c = props.slot.result.completion;
  if (c === "complete") return "bg-emerald-500";
  if (c === "truncated") return "bg-amber-500";
  return "bg-gray-400";
});
const diffKindClass = (diffKind: string) => {
  const lower = diffKind.toLowerCase();
  if (lower.includes("add")) return "bg-emerald-50 text-emerald-700";
  if (lower.includes("remov") || lower.includes("del")) return "bg-red-50 text-red-700";
  return "bg-amber-50 text-amber-700";
};
const highlightSegments = (text: string) => {
  const needle = props.searchHighlight ?? "";
  if (!needle) return [{ text, hit: false }];
  const lowerText = text.toLowerCase();
  const lowerNeedle = needle.toLowerCase();
  const out: Array<{ text: string; hit: boolean }> = [];
  let cursor = 0;
  while (cursor < text.length) {
    const idx = lowerText.indexOf(lowerNeedle, cursor);
    if (idx === -1) {
      out.push({ text: text.slice(cursor), hit: false });
      break;
    }
    if (idx > cursor) out.push({ text: text.slice(cursor, idx), hit: false });
    out.push({ text: text.slice(idx, idx + needle.length), hit: true });
    cursor = idx + needle.length;
  }
  return out.length ? out : [{ text, hit: false }];
};
const fullCopyText = computed(() => {
  const value =
    kind.value === "text-inspect"
      ? result.value.text
      : kind.value === "json-inspect"
        ? result.value.canonicalText
        : null;
  return typeof value === "string" && canCopyText(value) ? value : "";
});
const sseAllCopyText = computed(() => {
  if (kind.value !== "sse-events") return "";
  const lines: string[] = [];
  for (const stage of array(result.value.stages)) {
    for (const event of array(stage.matches) as SseRecordView[]) {
      const text = markedPreviewText(event.data);
      if (text) lines.push(text);
    }
  }
  const joined = lines.join("\n");
  return canCopyText(joined) ? joined : "";
});
const toggleAllSseEvents = () => {
  sseAllExpanded.value = !sseAllExpanded.value;
  sseExpandToken.value = {
    open: sseAllExpanded.value,
    seq: (sseExpandToken.value?.seq ?? 0) + 1,
  };
};
const array = (value: unknown): Array<Record<string, any>> =>
  Array.isArray(value) ? (value as Array<Record<string, any>>) : [];
const asRecord = (value: unknown): Record<string, any> =>
  value && typeof value === "object" ? (value as Record<string, any>) : {};
const visibleItems = (value: unknown) => array(value).slice(0, visibleCount.value);
const sseItems = (stage: Record<string, any>) =>
  array(stage.matches).slice(0, visibleCount.value) as SseRecordView[];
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
    copyStatus.value = "";
    sseAllExpanded.value = false;
    sseExpandToken.value = null;
  },
);
</script>
