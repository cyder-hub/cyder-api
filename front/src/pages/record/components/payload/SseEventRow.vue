<template>
  <Collapsible
    v-model:open="open"
    class="bg-white transition-colors"
    data-sse-event-row
    :data-sse-event-order="event.order"
  >
    <div class="group flex w-full min-w-0 items-center hover:bg-gray-50/80">
      <CollapsibleTrigger
        class="flex min-w-0 flex-1 items-center gap-2 px-3 py-2 text-left transition-colors"
        data-sse-event-summary
        :aria-label="t(open ? 'recordPage.payload.workbench.sse.collapse' : 'recordPage.payload.workbench.sse.expand', { order: event.order })"
      >
        <span class="flex min-w-0 flex-1 items-center gap-2 overflow-hidden text-xs">
          <span class="shrink-0 font-mono text-[11px] font-medium text-gray-400 tabular-nums">#{{ event.order }}</span>
          <span class="shrink-0 rounded border border-gray-200 bg-gray-50 px-1.5 py-0.5 text-[10px] font-medium text-gray-600">
            {{ t(`recordPage.payload.workbench.directions.${direction}`) }}
          </span>
          <span
            class="shrink-0 rounded-full px-1.5 py-0.5 text-[10px] font-medium"
            :class="event.dispatched ? 'bg-emerald-50 text-emerald-700' : 'bg-gray-100 text-gray-500'"
          >
            {{ event.dispatched ? t("recordPage.payload.workbench.dispatched") : t("recordPage.payload.workbench.notDispatched") }}
          </span>
          <span v-if="event.event !== null" class="shrink-0 rounded bg-gray-100 px-1.5 py-0.5 font-mono text-[11px] text-gray-700">
            {{ t("recordPage.payload.workbench.sse.field.event") }}={{ preview(event.event) }}
          </span>
          <span v-if="event.id !== null" class="shrink-0 font-mono text-[11px] text-gray-500">
            {{ t("recordPage.payload.workbench.sse.field.id") }}={{ preview(event.id) }}
          </span>
          <span class="min-w-0 truncate font-mono text-[11px] text-gray-700">
            {{ t("recordPage.payload.workbench.sse.field.data") }}={{ dataPreview }}
          </span>
        </span>
      </CollapsibleTrigger>

      <Tooltip :delay-duration="250">
        <TooltipTrigger as-child>
          <Button
            type="button"
            variant="ghost"
            size="icon"
            class="mr-2 size-6 min-h-0 sm:size-6 sm:min-h-0 shrink-0 rounded text-gray-400 opacity-0 transition-opacity group-hover:opacity-100 focus-visible:opacity-100 hover:bg-gray-200/70 hover:text-gray-800"
            :aria-label="t('recordPage.payload.output.copyField', { field: t('recordPage.payload.workbench.sse.field.data') })"
            @click.stop="quickCopyData"
          >
            <Check v-if="copiedQuick" class="size-3 text-emerald-600" aria-hidden="true" />
            <Copy v-else class="size-3" aria-hidden="true" />
          </Button>
        </TooltipTrigger>
        <TooltipContent class="text-xs">
          {{ t("recordPage.payload.output.copyField", { field: t("recordPage.payload.workbench.sse.field.data") }) }}
        </TooltipContent>
      </Tooltip>
    </div>

    <CollapsibleContent data-sse-event-expanded class="select-text border-t border-gray-100 bg-gray-50/40">
      <div class="space-y-3 px-4 py-3 text-xs">
        <dl class="grid min-w-0 gap-3 sm:grid-cols-2">
          <div v-if="event.event !== null" class="min-w-0">
            <dt class="text-[11px] font-medium text-gray-500">{{ t("recordPage.payload.workbench.sse.field.event") }}</dt>
            <dd class="mt-1 flex min-w-0 items-start gap-2">
              <code class="select-text min-w-0 flex-1 rounded-md border border-gray-200/80 bg-white px-2 py-1 font-mono text-xs break-words text-gray-800">{{ preview(event.event) || emptyValue }}</code>
              <Button size="sm" variant="ghost" class="h-7 min-h-0 sm:h-7 sm:min-h-0 shrink-0 px-2 text-xs text-gray-600" @click.stop="emit('copy', event.event, 'event')">
                {{ t("recordPage.payload.output.copyField", { field: t("recordPage.payload.workbench.sse.field.event") }) }}
              </Button>
            </dd>
          </div>
          <div v-if="event.id !== null" class="min-w-0">
            <dt class="text-[11px] font-medium text-gray-500">{{ t("recordPage.payload.workbench.sse.field.id") }}</dt>
            <dd class="mt-1 flex min-w-0 items-start gap-2">
              <code class="select-text min-w-0 flex-1 rounded-md border border-gray-200/80 bg-white px-2 py-1 font-mono text-xs break-words text-gray-800">{{ preview(event.id) || emptyValue }}</code>
              <Button size="sm" variant="ghost" class="h-7 min-h-0 sm:h-7 sm:min-h-0 shrink-0 px-2 text-xs text-gray-600" @click.stop="emit('copy', event.id, 'id')">
                {{ t("recordPage.payload.output.copyField", { field: t("recordPage.payload.workbench.sse.field.id") }) }}
              </Button>
            </dd>
          </div>
          <div class="min-w-0 sm:col-span-2">
            <div class="flex flex-wrap items-center justify-between gap-2">
              <dt class="text-[11px] font-medium text-gray-500">{{ t("recordPage.payload.workbench.sse.field.data") }}</dt>
              <div class="flex items-center gap-1">
                <Button
                  v-if="prettyJson !== null"
                  type="button"
                  variant="ghost"
                  size="sm"
                  class="h-6 min-h-0 sm:h-6 sm:min-h-0 rounded-md px-2 text-[11px] text-gray-600 hover:bg-gray-200/60"
                  @click.stop="showPretty = !showPretty"
                >
                  {{ t(showPretty ? "recordPage.payload.workbench.viewer.raw" : "recordPage.payload.workbench.viewer.formatted") }}
                </Button>
                <Button size="sm" variant="ghost" class="h-6 min-h-0 sm:h-6 sm:min-h-0 shrink-0 px-2 text-[11px] text-gray-600 hover:bg-gray-200/60" @click.stop="emit('copy', event.data, 'data')">
                  {{ t("recordPage.payload.output.copyField", { field: t("recordPage.payload.workbench.sse.field.data") }) }}
                </Button>
              </div>
            </div>
            <dd class="mt-1 min-w-0">
              <pre class="select-text max-h-64 overflow-auto rounded-lg border border-gray-200/80 bg-white p-2.5 font-mono text-xs leading-relaxed whitespace-pre-wrap break-words text-gray-800">{{ showPretty && prettyJson !== null ? prettyJson : dataPreview }}</pre>
            </dd>
          </div>
        </dl>

        <p v-if="hasTruncatedField" class="rounded-md border border-amber-200/80 bg-amber-50/70 px-2.5 py-1.5 text-[11px] text-amber-800">
          {{ t("recordPage.payload.workbench.sse.previewOnly") }}
        </p>

        <div class="flex flex-wrap gap-x-3 gap-y-1 border-t border-gray-200/70 pt-2 font-mono text-[11px] text-gray-500">
          <span>{{ t("recordPage.payload.workbench.sse.range", event.rawApplicationByteRange) }}</span>
          <span>{{ event.dispatched ? t("recordPage.payload.workbench.dispatched") : t("recordPage.payload.workbench.notDispatched") }}</span>
          <span v-if="event.retry !== null">{{ t("recordPage.payload.workbench.sse.retry", { milliseconds: event.retry }) }}</span>
        </div>
      </div>
    </CollapsibleContent>
  </Collapsible>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { Check, Copy } from "lucide-vue-next";
import { Button } from "@/components/ui/button";
import {
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
} from "@/components/ui/collapsible";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { useI18n } from "vue-i18n";
import type { SseRecordView } from "../../payload-analysis/sse/parser";

const props = defineProps<{
  event: SseRecordView;
  direction: "upstream" | "downstream";
  expandToken?: { open: boolean; seq: number } | null;
}>();
const emit = defineEmits<{
  copy: [value: unknown, field: "event" | "id" | "data"];
}>();
const { t } = useI18n();
const open = ref(false);
const showPretty = ref(true);
const copiedQuick = ref(false);
let copyTimer: ReturnType<typeof setTimeout> | undefined;
onBeforeUnmount(() => clearTimeout(copyTimer));

watch(
  () => props.expandToken,
  (token) => {
    if (token) open.value = token.open;
  },
);

const quickCopyData = () => {
  emit("copy", props.event.data, "data");
  copiedQuick.value = true;
  clearTimeout(copyTimer);
  copyTimer = setTimeout(() => { copiedQuick.value = false; }, 1400);
};

const preview = (value: { text: string } | null) => value?.text ?? "";
const emptyValue = computed(() => t("recordPage.payload.workbench.sse.emptyValue"));
const dataPreview = computed(() => preview(props.event.data) || emptyValue.value);
const hasTruncatedField = computed(
  () =>
    props.event.event?.truncated === true ||
    props.event.id?.truncated === true ||
    props.event.data.truncated === true,
);
const prettyJson = computed(() => {
  if (props.event.data.truncated) return null;
  const raw = props.event.data.text.trim();
  if (!raw || (!raw.startsWith("{") && !raw.startsWith("["))) return null;
  try {
    return JSON.stringify(JSON.parse(raw), null, 2);
  } catch {
    return null;
  }
});
</script>
