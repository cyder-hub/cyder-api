<template>
  <div class="min-w-0 overflow-hidden rounded-xl border border-gray-200 bg-white" data-json-evidence>
    <template v-if="canonicalText !== null">
      <!-- Interactive JSON Viewer Toolbar -->
      <div class="flex flex-wrap items-center justify-between gap-2 border-b border-gray-100 bg-gray-50/70 px-3 py-2">
        <div class="flex flex-wrap items-center gap-1.5">
          <div v-if="parsedJson.ok" class="inline-flex rounded-lg border border-gray-200/80 bg-white p-0.5">
            <Button
              type="button"
              variant="ghost"
              size="sm"
              class="h-6 min-h-0 sm:h-6 sm:min-h-0 rounded-md px-2 text-[11px] font-medium"
              :class="viewMode === 'tree' ? 'bg-gray-900 text-white hover:bg-gray-900 hover:text-white' : 'text-gray-600 hover:text-gray-900'"
              @click="viewMode = 'tree'"
            >
              {{ t("recordPage.payload.workbench.viewer.treeView") }}
            </Button>
            <Button
              type="button"
              variant="ghost"
              size="sm"
              class="h-6 min-h-0 sm:h-6 sm:min-h-0 rounded-md px-2 text-[11px] font-medium"
              :class="viewMode === 'source' ? 'bg-gray-900 text-white hover:bg-gray-900 hover:text-white' : 'text-gray-600 hover:text-gray-900'"
              @click="viewMode = 'source'"
            >
              {{ t("recordPage.payload.workbench.viewer.rawView") }}
            </Button>
          </div>

          <template v-if="parsedJson.ok && viewMode === 'tree'">
            <Button
              type="button"
              variant="ghost"
              size="sm"
              class="h-7 min-h-0 sm:h-7 sm:min-h-0 gap-1 rounded-md px-2 text-[11px] text-gray-600 hover:bg-gray-200/60 hover:text-gray-900"
              @click="expandAll"
            >
              <ChevronsUpDown class="size-3" aria-hidden="true" />
              <span>{{ t("recordPage.payload.workbench.viewer.expandAll") }}</span>
            </Button>
            <Button
              type="button"
              variant="ghost"
              size="sm"
              class="h-7 min-h-0 sm:h-7 sm:min-h-0 gap-1 rounded-md px-2 text-[11px] text-gray-600 hover:bg-gray-200/60 hover:text-gray-900"
              @click="collapseAll"
            >
              <ChevronsDownUp class="size-3" aria-hidden="true" />
              <span>{{ t("recordPage.payload.workbench.viewer.collapseAll") }}</span>
            </Button>
          </template>

          <Button
            v-if="viewMode === 'source' || !parsedJson.ok"
            type="button"
            variant="ghost"
            size="sm"
            class="h-7 min-h-0 sm:h-7 sm:min-h-0 gap-1 rounded-md px-2 text-[11px]"
            :class="wrapLines ? 'bg-gray-200/70 font-medium text-gray-900' : 'text-gray-600 hover:bg-gray-200/60 hover:text-gray-900'"
            @click="wrapLines = !wrapLines"
          >
            <WrapText class="size-3" aria-hidden="true" />
            <span>{{ t("recordPage.payload.workbench.viewer.wrapLines") }}</span>
          </Button>

          <Button
            v-if="formattedSourceText"
            type="button"
            variant="ghost"
            size="sm"
            class="h-7 min-h-0 sm:h-7 sm:min-h-0 gap-1 rounded-md px-2 text-[11px] text-gray-600 hover:bg-gray-200/60 hover:text-gray-900"
            @click="copyAllFormatted"
          >
            <Check v-if="copiedAll" class="size-3 text-emerald-600" aria-hidden="true" />
            <Copy v-else class="size-3" aria-hidden="true" />
            <span>{{ copiedAll ? t("recordPage.payload.output.copied") : t("recordPage.payload.workbench.viewer.copyFormatted") }}</span>
          </Button>
        </div>

        <div v-if="parsedJson.ok && viewMode === 'tree'" class="relative w-full sm:w-56">
          <Search class="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-gray-400" aria-hidden="true" />
          <Input
            v-model="filterText"
            :placeholder="t('recordPage.payload.workbench.viewer.filterPlaceholder')"
            class="h-7 bg-white pr-7 pl-7 text-xs"
          />
          <Button
            v-if="filterText"
            type="button"
            variant="ghost"
            size="icon"
            class="absolute top-0 right-0 size-7 min-h-0 sm:size-7 sm:min-h-0 text-gray-400 hover:text-gray-700"
            :aria-label="t('common.clear')"
            @click="filterText = ''"
          >
            <X class="size-3" aria-hidden="true" />
          </Button>
        </div>
      </div>

      <!-- Collapsible Tree View -->
      <div
        v-if="parsedJson.ok && viewMode === 'tree'"
        class="select-text max-h-[36rem] overflow-auto bg-white p-2 font-mono text-xs leading-6"
        data-json-tree
        tabindex="0"
      >
        <p v-if="visibleTreeRows.length === 0" class="py-8 text-center font-sans text-xs text-gray-400">
          {{ t("recordPage.payload.workbench.viewer.noFilterMatch") }}
        </p>
        <div
          v-for="row in visibleTreeRows"
          :key="row.path"
          class="group flex min-w-0 items-start gap-1 rounded-md px-1.5 py-0.5 transition-colors hover:bg-gray-50"
          :style="{ paddingLeft: `${row.depth * 16 + 6}px` }"
        >
          <Button
            v-if="row.isBranch"
            type="button"
            variant="ghost"
            size="icon"
            class="mt-0.5 size-5 min-h-0 sm:size-5 sm:min-h-0 shrink-0 rounded text-gray-400 hover:bg-gray-200/70 hover:text-gray-800"
            :aria-label="row.open ? 'Collapse' : 'Expand'"
            @click="togglePath(row.path)"
          >
            <ChevronDown v-if="row.open" class="size-3.5" aria-hidden="true" />
            <ChevronRight v-else class="size-3.5" aria-hidden="true" />
          </Button>
          <span v-else class="inline-block size-5 shrink-0" aria-hidden="true" />

          <div class="min-w-0 flex-1 break-words select-text">
            <span v-if="row.keyLabel !== null" class="font-medium text-gray-800">{{ row.keyLabel }}</span>
            <span v-if="row.keyLabel !== null" class="mr-1.5 text-gray-400">:</span>

            <template v-if="row.isBranch">
              <span
                class="cursor-pointer rounded bg-gray-100 px-1.5 py-0.5 text-[11px] text-gray-500 hover:bg-gray-200/70 hover:text-gray-800"
                @click="togglePath(row.path)"
              >{{ row.summary }}</span>
            </template>
            <span v-else :class="primitiveClass(row.valueType)" class="whitespace-pre-wrap break-all">{{ row.displayValue }}</span>
          </div>

          <div class="mt-0.5 flex shrink-0 items-center gap-0.5 opacity-0 transition-opacity group-hover:opacity-100 focus-within:opacity-100">
            <Tooltip :delay-duration="250">
              <TooltipTrigger as-child>
                <Button
                  type="button"
                  variant="ghost"
                  size="icon"
                  class="size-5 min-h-0 sm:size-5 sm:min-h-0 rounded text-gray-400 hover:bg-gray-200/70 hover:text-gray-800"
                  :aria-label="t('recordPage.payload.output.copyValue')"
                  @click="copyNodeValue(`val:${row.path}`, row.rawValue)"
                >
                  <Check v-if="copiedKey === `val:${row.path}`" class="size-3 text-emerald-600" aria-hidden="true" />
                  <Copy v-else class="size-3" aria-hidden="true" />
                </Button>
              </TooltipTrigger>
              <TooltipContent class="text-xs">{{ t("recordPage.payload.output.copyValue") }}</TooltipContent>
            </Tooltip>
            <Tooltip v-if="row.path !== '$'" :delay-duration="250">
              <TooltipTrigger as-child>
                <Button
                  type="button"
                  variant="ghost"
                  size="icon"
                  class="size-5 min-h-0 sm:size-5 sm:min-h-0 rounded text-gray-400 hover:bg-gray-200/70 hover:text-gray-800"
                  :aria-label="t('recordPage.payload.output.copyPath')"
                  @click="copyNodeText(`path:${row.path}`, row.path)"
                >
                  <Check v-if="copiedKey === `path:${row.path}`" class="size-3 text-emerald-600" aria-hidden="true" />
                  <Link2 v-else class="size-3" aria-hidden="true" />
                </Button>
              </TooltipTrigger>
              <TooltipContent class="text-xs">{{ t("recordPage.payload.output.copyPath") }}</TooltipContent>
            </Tooltip>
          </div>
        </div>

        <div v-if="filteredTreeRows.length > visibleCount" class="mt-2 border-t border-gray-100 pt-2 text-center font-sans">
          <Button variant="ghost" size="sm" class="h-7 min-h-0 text-xs text-gray-600" @click="visibleCount += 300">
            {{ t("recordPage.payload.workbench.showMore", { count: filteredTreeRows.length - visibleCount }) }}
          </Button>
        </div>
      </div>

      <!-- Line-Numbered Formatted Source View -->
      <div
        v-else
        class="select-text max-h-[36rem] overflow-auto bg-gray-50/40 font-mono text-xs leading-5"
        data-json-source
        tabindex="0"
      >
        <div class="table w-full py-2">
          <div
            v-for="(line, index) in sourceLines"
            :key="index"
            class="table-row hover:bg-gray-100/60"
          >
            <span class="table-cell w-11 select-none border-r border-gray-100 pr-2.5 pl-2 text-right text-[11px] text-gray-300 tabular-nums">
              {{ index + 1 }}
            </span>
            <span
              class="table-cell px-3 text-gray-800 select-text"
              :class="wrapLines ? 'whitespace-pre-wrap break-all' : 'whitespace-pre'"
            >{{ line }}</span>
          </div>
        </div>
        <div v-if="allSourceLines.length > visibleLines" class="border-t border-gray-100 bg-white p-2 text-center font-sans">
          <Button variant="ghost" size="sm" class="h-7 min-h-0 text-xs text-gray-600" @click="visibleLines += 400">
            {{ t("recordPage.payload.workbench.showMore", { count: allSourceLines.length - visibleLines }) }}
          </Button>
        </div>
      </div>
    </template>

    <!-- Bounded Worker Nodes Fallback Table -->
    <div v-else class="select-text">
      <div class="flex flex-wrap items-center justify-between gap-2 border-b border-gray-100 bg-gray-50/70 px-3 py-2">
        <div class="relative w-full sm:w-64">
          <Search class="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-gray-400" aria-hidden="true" />
          <Input
            v-model="filterText"
            :placeholder="t('recordPage.payload.workbench.viewer.filterPlaceholder')"
            class="h-7 bg-white pr-7 pl-7 text-xs"
          />
          <Button
            v-if="filterText"
            type="button"
            variant="ghost"
            size="icon"
            class="absolute top-0 right-0 size-7 min-h-0 sm:size-7 sm:min-h-0 text-gray-400 hover:text-gray-700"
            :aria-label="t('common.clear')"
            @click="filterText = ''"
          >
            <X class="size-3" aria-hidden="true" />
          </Button>
        </div>
      </div>

      <div class="grid grid-cols-[minmax(8rem,1fr)_5rem_minmax(8rem,1fr)_auto] gap-3 border-b border-gray-100 bg-gray-50/50 px-3 py-2 text-[11px] font-medium text-gray-500">
        <span>{{ t("recordPage.payload.workbench.path") }}</span>
        <span>{{ t("recordPage.payload.workbench.type") }}</span>
        <span>{{ t("recordPage.payload.workbench.value") }}</span>
        <span class="sr-only">{{ t("common.actions") }}</span>
      </div>
      <div class="max-h-[32rem] divide-y divide-gray-100 overflow-y-auto" tabindex="0">
        <div
          v-for="node in visibleNodes"
          :key="node.id"
          class="group grid grid-cols-[minmax(8rem,1fr)_5rem_minmax(8rem,1fr)_auto] items-start gap-3 px-3 py-2 font-mono text-xs hover:bg-gray-50/70"
        >
          <span class="break-all text-gray-800">{{ previewText(node.path) || "/" }}</span>
          <span class="rounded bg-gray-100 px-1.5 py-0.5 text-center text-[10px] text-gray-600">{{ node.type }}</span>
          <span class="break-words text-gray-700">
            {{ node.scalar ? previewText(node.scalar) : childSummary(node) }}
            <span v-if="node.scalar && node.scalar.truncated" class="font-sans text-amber-700">
              {{ t("recordPage.payload.workbench.previewTruncated") }}
            </span>
          </span>
          <Button
            type="button"
            variant="ghost"
            size="icon"
            class="size-6 min-h-0 sm:size-6 sm:min-h-0 text-gray-400 opacity-0 transition-opacity group-hover:opacity-100 focus-visible:opacity-100 hover:text-gray-800"
            :aria-label="t('recordPage.payload.output.copyValue')"
            @click="copyNodeText(`node:${node.id}`, node.scalar ? previewText(node.scalar) : (previewText(node.path) || '/'))"
          >
            <Check v-if="copiedKey === `node:${node.id}`" class="size-3 text-emerald-600" aria-hidden="true" />
            <Copy v-else class="size-3" aria-hidden="true" />
          </Button>
        </div>
      </div>
      <div v-if="filteredNodes.length > visibleCount" class="border-t border-gray-100 p-2 text-center">
        <Button variant="ghost" size="sm" class="h-7 min-h-0 text-xs text-gray-600" @click="visibleCount += 200">
          {{ t("recordPage.payload.workbench.showMore", { count: filteredNodes.length - visibleCount }) }}
        </Button>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import {
  Check,
  ChevronDown,
  ChevronRight,
  ChevronsDownUp,
  ChevronsUpDown,
  Copy,
  Link2,
  Search,
  WrapText,
  X,
} from "lucide-vue-next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { copyText } from "@/utils/clipboard";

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
type TreeRow = {
  path: string;
  depth: number;
  keyLabel: string | null;
  isBranch: boolean;
  open: boolean;
  summary: string;
  valueType: "string" | "number" | "boolean" | "null" | "branch";
  displayValue: string;
  rawValue: unknown;
};

const props = defineProps<{ evidence: Record<string, unknown> }>();
const { t } = useI18n();

const viewMode = ref<"tree" | "source">("tree");
const wrapLines = ref(true);
const filterText = ref("");
const visibleCount = ref(300);
const visibleLines = ref(400);
const collapsed = ref<Set<string>>(new Set());
const copiedKey = ref<string | null>(null);
const copiedAll = ref(false);
let copyTimer: ReturnType<typeof setTimeout> | undefined;
let copyAllTimer: ReturnType<typeof setTimeout> | undefined;
onBeforeUnmount(() => {
  clearTimeout(copyTimer);
  clearTimeout(copyAllTimer);
});

const canonicalText = computed(() =>
  typeof props.evidence.canonicalText === "string"
    ? props.evidence.canonicalText
    : null,
);

const parsedJson = computed<{ ok: boolean; value: unknown }>(() => {
  if (!canonicalText.value || canonicalText.value.length > 512 * 1024) {
    return { ok: false, value: null };
  }
  try {
    return { ok: true, value: JSON.parse(canonicalText.value) };
  } catch {
    return { ok: false, value: null };
  }
});

const allBranchPaths = computed(() => {
  const paths: string[] = [];
  if (!parsedJson.value.ok) return paths;
  const walk = (value: unknown, path: string, depth: number) => {
    if (paths.length > 4000 || depth > 24) return;
    if (Array.isArray(value)) {
      if (value.length > 0) {
        paths.push(path);
        for (let i = 0; i < value.length; i++) walk(value[i], `${path}[${i}]`, depth + 1);
      }
    } else if (value !== null && typeof value === "object") {
      const entries = Object.entries(value as Record<string, unknown>);
      if (entries.length > 0) {
        paths.push(path);
        for (const [k, v] of entries) walk(v, `${path}.${k}`, depth + 1);
      }
    }
  };
  walk(parsedJson.value.value, "$", 0);
  return paths;
});

const treeRows = computed<TreeRow[]>(() => {
  if (!parsedJson.value.ok) return [];
  const rows: TreeRow[] = [];
  const hasFilter = filterText.value.trim().length > 0;
  const walk = (value: unknown, keyLabel: string | null, path: string, depth: number) => {
    if (rows.length >= 6000 || depth > 24) return;
    if (Array.isArray(value)) {
      const isEmpty = value.length === 0;
      const isOpen = hasFilter || !collapsed.value.has(path);
      rows.push({
        path,
        depth,
        keyLabel,
        isBranch: !isEmpty,
        open: isOpen,
        summary: isEmpty ? "[]" : `[ ${value.length} ]`,
        valueType: isEmpty ? "null" : "branch",
        displayValue: "[]",
        rawValue: value,
      });
      if (!isEmpty && isOpen) {
        for (let i = 0; i < value.length; i++) walk(value[i], String(i), `${path}[${i}]`, depth + 1);
      }
    } else if (value !== null && typeof value === "object") {
      const entries = Object.entries(value as Record<string, unknown>);
      const isEmpty = entries.length === 0;
      const isOpen = hasFilter || !collapsed.value.has(path);
      rows.push({
        path,
        depth,
        keyLabel,
        isBranch: !isEmpty,
        open: isOpen,
        summary: isEmpty ? "{}" : `{ ${entries.length} }`,
        valueType: isEmpty ? "null" : "branch",
        displayValue: "{}",
        rawValue: value,
      });
      if (!isEmpty && isOpen) {
        for (const [k, v] of entries) walk(v, k, `${path}.${k}`, depth + 1);
      }
    } else if (typeof value === "string") {
      rows.push({
        path,
        depth,
        keyLabel,
        isBranch: false,
        open: false,
        summary: "",
        valueType: "string",
        displayValue: JSON.stringify(value),
        rawValue: value,
      });
    } else if (typeof value === "number") {
      rows.push({
        path,
        depth,
        keyLabel,
        isBranch: false,
        open: false,
        summary: "",
        valueType: "number",
        displayValue: String(value),
        rawValue: value,
      });
    } else if (typeof value === "boolean") {
      rows.push({
        path,
        depth,
        keyLabel,
        isBranch: false,
        open: false,
        summary: "",
        valueType: "boolean",
        displayValue: String(value),
        rawValue: value,
      });
    } else {
      rows.push({
        path,
        depth,
        keyLabel,
        isBranch: false,
        open: false,
        summary: "",
        valueType: "null",
        displayValue: "null",
        rawValue: null,
      });
    }
  };
  walk(parsedJson.value.value, null, "$", 0);
  return rows;
});

const filteredTreeRows = computed(() => {
  const q = filterText.value.trim().toLocaleLowerCase();
  if (!q) return treeRows.value;
  return treeRows.value.filter(
    (row) =>
      (row.keyLabel?.toLocaleLowerCase().includes(q) ?? false) ||
      (!row.isBranch && row.displayValue.toLocaleLowerCase().includes(q)),
  );
});
const visibleTreeRows = computed(() => filteredTreeRows.value.slice(0, visibleCount.value));

const formattedSourceText = computed(() => {
  if (parsedJson.value.ok) {
    return JSON.stringify(parsedJson.value.value, null, 2);
  }
  return canonicalText.value ?? "";
});
const allSourceLines = computed(() => (formattedSourceText.value ? formattedSourceText.value.split("\n") : []));
const sourceLines = computed(() => allSourceLines.value.slice(0, visibleLines.value));

const nodes = computed(() =>
  Array.isArray(props.evidence.nodes)
    ? (props.evidence.nodes as NodeView[])
    : [],
);
const filteredNodes = computed(() => {
  const q = filterText.value.trim().toLocaleLowerCase();
  if (!q) return nodes.value;
  return nodes.value.filter(
    (node) =>
      node.path.text.toLocaleLowerCase().includes(q) ||
      (node.scalar?.text.toLocaleLowerCase().includes(q) ?? false),
  );
});
const visibleNodes = computed(() => filteredNodes.value.slice(0, visibleCount.value));
const previewText = (value: Preview) => value.text;
const childSummary = (node: NodeView) =>
  t("recordPage.payload.workbench.children", { count: node.childIds.length });

const primitiveClass = (type: TreeRow["valueType"]) => {
  if (type === "string") return "text-emerald-700";
  if (type === "number") return "text-amber-700";
  if (type === "boolean" || type === "null") return "font-medium text-indigo-600";
  return "text-gray-700";
};

const togglePath = (path: string) => {
  const next = new Set(collapsed.value);
  if (next.has(path)) next.delete(path);
  else next.add(path);
  collapsed.value = next;
};
const expandAll = () => {
  collapsed.value = new Set();
};
const collapseAll = () => {
  collapsed.value = new Set(allBranchPaths.value.filter((p) => p !== "$"));
};
const copyNodeText = async (key: string, text: string) => {
  if (await copyText(text)) {
    copiedKey.value = key;
    clearTimeout(copyTimer);
    copyTimer = setTimeout(() => { copiedKey.value = null; }, 1400);
  }
};
const copyNodeValue = (key: string, raw: unknown) => {
  const text = typeof raw === "string" ? raw : JSON.stringify(raw, null, 2);
  return copyNodeText(key, text);
};
const copyAllFormatted = async () => {
  if (!formattedSourceText.value) return;
  if (await copyText(formattedSourceText.value)) {
    copiedAll.value = true;
    clearTimeout(copyAllTimer);
    copyAllTimer = setTimeout(() => { copiedAll.value = false; }, 1400);
  }
};

watch(
  () => props.evidence,
  () => {
    visibleCount.value = 300;
    visibleLines.value = 400;
    filterText.value = "";
    collapsed.value = new Set();
    viewMode.value = parsedJson.value.ok ? "tree" : "source";
  },
  { immediate: true },
);
</script>
