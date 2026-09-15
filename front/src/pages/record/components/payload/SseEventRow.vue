<template>
  <Collapsible
    v-model:open="open"
    class="rounded-md border border-gray-200 bg-white"
    data-sse-event-row
    :data-sse-event-order="event.order"
  >
    <CollapsibleTrigger
      class="min-w-0 px-3 py-2"
      data-sse-event-summary
      :aria-label="t(open ? 'recordPage.payload.workbench.sse.collapse' : 'recordPage.payload.workbench.sse.expand', { order: event.order })"
    >
      <span class="flex min-w-0 flex-1 items-center gap-2 overflow-hidden text-xs">
        <span class="shrink-0 font-mono text-gray-500">#{{ event.order }}</span>
        <Badge variant="outline" class="shrink-0 text-[10px]">
          {{ t(`recordPage.payload.workbench.directions.${direction}`) }}
        </Badge>
        <span class="shrink-0 text-gray-500">
          {{ event.dispatched ? t("recordPage.payload.workbench.dispatched") : t("recordPage.payload.workbench.notDispatched") }}
        </span>
        <span v-if="event.event !== null" class="shrink-0 font-mono text-gray-700">
          {{ t("recordPage.payload.workbench.sse.field.event") }}={{ preview(event.event) }}
        </span>
        <span v-if="event.id !== null" class="shrink-0 font-mono text-gray-700">
          {{ t("recordPage.payload.workbench.sse.field.id") }}={{ preview(event.id) }}
        </span>
        <span class="min-w-0 truncate font-mono text-gray-700" :title="preview(event.data)">
          {{ t("recordPage.payload.workbench.sse.field.data") }}={{ dataPreview }}
        </span>
      </span>
    </CollapsibleTrigger>

    <CollapsibleContent data-sse-event-expanded class="border-t border-gray-100">
      <div class="space-y-3 px-3 py-3 text-xs">
        <dl class="grid min-w-0 gap-3 sm:grid-cols-2">
          <div v-if="event.event !== null" class="min-w-0">
            <dt class="text-gray-500">{{ t("recordPage.payload.workbench.sse.field.event") }}</dt>
            <dd class="mt-1 flex min-w-0 items-start gap-2">
              <code class="min-w-0 flex-1 break-words font-mono text-gray-800">{{ preview(event.event) || emptyValue }}</code>
              <Button size="sm" variant="ghost" class="h-7 shrink-0 px-2" @click.stop="emit('copy', event.event, 'event')">
                {{ t("recordPage.payload.output.copyField", { field: t("recordPage.payload.workbench.sse.field.event") }) }}
              </Button>
            </dd>
          </div>
          <div v-if="event.id !== null" class="min-w-0">
            <dt class="text-gray-500">{{ t("recordPage.payload.workbench.sse.field.id") }}</dt>
            <dd class="mt-1 flex min-w-0 items-start gap-2">
              <code class="min-w-0 flex-1 break-words font-mono text-gray-800">{{ preview(event.id) || emptyValue }}</code>
              <Button size="sm" variant="ghost" class="h-7 shrink-0 px-2" @click.stop="emit('copy', event.id, 'id')">
                {{ t("recordPage.payload.output.copyField", { field: t("recordPage.payload.workbench.sse.field.id") }) }}
              </Button>
            </dd>
          </div>
          <div class="min-w-0 sm:col-span-2">
            <dt class="text-gray-500">{{ t("recordPage.payload.workbench.sse.field.data") }}</dt>
            <dd class="mt-1 flex min-w-0 items-start gap-2">
              <code class="min-w-0 flex-1 break-words whitespace-pre-wrap font-mono text-gray-800">{{ dataPreview }}</code>
              <Button size="sm" variant="ghost" class="h-7 shrink-0 px-2" @click.stop="emit('copy', event.data, 'data')">
                {{ t("recordPage.payload.output.copyField", { field: t("recordPage.payload.workbench.sse.field.data") }) }}
              </Button>
            </dd>
          </div>
        </dl>

        <p v-if="hasTruncatedField" class="text-amber-700">
          {{ t("recordPage.payload.workbench.sse.previewOnly") }}
        </p>

        <div class="flex flex-wrap gap-x-3 gap-y-1 border-t border-gray-100 pt-2 text-gray-500">
          <span>{{ t("recordPage.payload.workbench.sse.range", event.rawApplicationByteRange) }}</span>
          <span>{{ event.dispatched ? t("recordPage.payload.workbench.dispatched") : t("recordPage.payload.workbench.notDispatched") }}</span>
          <span v-if="event.retry !== null">{{ t("recordPage.payload.workbench.sse.retry", { milliseconds: event.retry }) }}</span>
        </div>
      </div>
    </CollapsibleContent>
  </Collapsible>
</template>

<script setup lang="ts">
import { computed, ref } from "vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
} from "@/components/ui/collapsible";
import { useI18n } from "vue-i18n";
import type { SseRecordView } from "../../payload-analysis/sse/parser";

const props = defineProps<{
  event: SseRecordView;
  direction: "upstream" | "downstream";
}>();
const emit = defineEmits<{
  copy: [value: unknown, field: "event" | "id" | "data"];
}>();
const { t } = useI18n();
const open = ref(false);
const preview = (value: { text: string } | null) => value?.text ?? "";
const emptyValue = computed(() => t("recordPage.payload.workbench.sse.emptyValue"));
const dataPreview = computed(() => preview(props.event.data) || emptyValue.value);
const hasTruncatedField = computed(
  () =>
    props.event.event?.truncated === true ||
    props.event.id?.truncated === true ||
    props.event.data.truncated === true,
);
</script>
