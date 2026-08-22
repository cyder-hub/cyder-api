<template>
  <div class="min-w-0">
    <pre
      v-if="canonicalText !== null"
      class="max-h-[32rem] overflow-auto rounded-md border border-gray-200 bg-gray-50 p-3 font-mono text-xs leading-5 whitespace-pre-wrap break-words text-gray-700"
      tabindex="0"
    >{{ canonicalText }}</pre>
    <div v-else class="overflow-hidden rounded-md border border-gray-200">
      <div class="grid grid-cols-[minmax(8rem,1fr)_5rem_minmax(8rem,1fr)] gap-3 border-b border-gray-200 bg-gray-50 px-3 py-2 text-[10px] text-gray-500 uppercase">
        <span>{{ t("recordPage.payload.workbench.path") }}</span>
        <span>{{ t("recordPage.payload.workbench.type") }}</span>
        <span>{{ t("recordPage.payload.workbench.value") }}</span>
      </div>
      <div class="max-h-[32rem] divide-y divide-gray-100 overflow-auto" tabindex="0">
        <div
          v-for="node in visibleNodes"
          :key="node.id"
          class="grid grid-cols-[minmax(8rem,1fr)_5rem_minmax(8rem,1fr)] gap-3 px-3 py-2 font-mono text-xs"
        >
          <span class="break-all text-gray-700">{{ previewText(node.path) || "/" }}</span>
          <span class="text-gray-500">{{ node.type }}</span>
          <span class="break-words text-gray-700">
            {{ node.scalar ? previewText(node.scalar) : childSummary(node) }}
            <span v-if="node.scalar && node.scalar.truncated" class="text-amber-700">
              {{ t("recordPage.payload.workbench.previewTruncated") }}
            </span>
          </span>
        </div>
      </div>
      <div v-if="nodes.length > visibleCount" class="border-t border-gray-200 p-2 text-center">
        <Button variant="ghost" size="sm" @click="visibleCount += 200">
          {{ t("recordPage.payload.workbench.showMore", { count: nodes.length - visibleCount }) }}
        </Button>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { Button } from "@/components/ui/button";

type Preview = {
  text: string;
  truncated: boolean;
  originalUtf8Bytes: number;
  originalCodePoints: number;
};
type NodeView = {
  id: number;
  type: string;
  path: Preview;
  scalar: Preview | null;
  childIds: number[];
};

const props = defineProps<{ evidence: Record<string, unknown> }>();
const { t } = useI18n();
const visibleCount = ref(200);
const canonicalText = computed(() =>
  typeof props.evidence.canonicalText === "string"
    ? props.evidence.canonicalText
    : null,
);
const nodes = computed(() =>
  Array.isArray(props.evidence.nodes)
    ? (props.evidence.nodes as NodeView[])
    : [],
);
const visibleNodes = computed(() => nodes.value.slice(0, visibleCount.value));
const previewText = (value: Preview) => value.text;
const childSummary = (node: NodeView) =>
  t("recordPage.payload.workbench.children", { count: node.childIds.length });

watch(
  () => props.evidence,
  () => {
    visibleCount.value = 200;
  },
);
</script>
