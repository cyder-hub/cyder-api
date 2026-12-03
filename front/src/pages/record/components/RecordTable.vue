<template>
  <section
    ref="tableElement"
    class="flex min-h-0 flex-1 flex-col overflow-hidden rounded-xl border border-gray-200/80 bg-white shadow-2xs"
    @scroll.capture="rememberScroll"
  >
    <!-- Initial-Only Aligned Skeleton (no flicker on subsequent filter/page reloads) -->
    <template v-if="loading && records.length === 0">
      <div class="min-h-0 flex-1 divide-y divide-gray-100 overflow-y-auto p-4 md:hidden">
        <div v-for="i in 5" :key="i" class="space-y-3 py-3 first:pt-0">
          <div class="flex items-center justify-between">
            <div class="h-4 w-36 animate-pulse rounded bg-gray-100" />
            <div class="h-5 w-14 animate-pulse rounded-full bg-gray-100" />
          </div>
          <div class="grid grid-cols-2 gap-2.5">
            <div class="h-8 animate-pulse rounded bg-gray-50" />
            <div class="h-8 animate-pulse rounded bg-gray-50" />
          </div>
        </div>
      </div>
      <div class="app-table-region hidden md:block">
        <Table scroll>
          <TableHeader sticky>
            <TableRow class="bg-gray-50/90 hover:bg-gray-50/90">
              <TableHead class="w-px text-xs font-medium text-gray-500">{{ t("recordPage.table.model") }}</TableHead>
              <TableHead class="text-xs font-medium text-gray-500">{{ t("recordPage.table.operation") }}</TableHead>
              <TableHead class="text-xs font-medium text-gray-500">{{ t("recordPage.table.user") }}</TableHead>
              <TableHead class="text-xs font-medium text-gray-500">{{ t("recordPage.table.outcome") }}</TableHead>
              <TableHead class="text-xs font-medium text-gray-500">{{ t("recordPage.table.usage") }}</TableHead>
              <TableHead class="text-xs font-medium text-gray-500">{{ t("recordPage.table.duration") }}</TableHead>
              <TableHead class="text-xs font-medium text-gray-500">{{ t(`recordMoneyLabels.metrics.${moneyMetric}`) }}</TableHead>
              <TableHead class="text-xs font-medium text-gray-500">{{ t("recordPage.table.time") }}</TableHead>
              <TableHead class="text-right text-xs font-medium text-gray-500">{{ t("common.actions") }}</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            <TableRow v-for="i in 8" :key="i" class="border-gray-100 hover:bg-transparent">
              <TableCell><div class="h-4 w-32 animate-pulse rounded bg-gray-100" /></TableCell>
              <TableCell><div class="h-3.5 w-16 animate-pulse rounded bg-gray-100" /></TableCell>
              <TableCell><div class="h-3.5 w-20 animate-pulse rounded bg-gray-100" /></TableCell>
              <TableCell><div class="h-5 w-14 animate-pulse rounded-full bg-gray-100" /></TableCell>
              <TableCell><div class="h-3.5 w-28 animate-pulse rounded bg-gray-100" /></TableCell>
              <TableCell><div class="h-3.5 w-24 animate-pulse rounded bg-gray-100" /></TableCell>
              <TableCell><div class="h-3.5 w-16 animate-pulse rounded bg-gray-100" /></TableCell>
              <TableCell><div class="h-3.5 w-28 animate-pulse rounded bg-gray-100" /></TableCell>
              <TableCell class="text-right"><div class="ml-auto h-6 w-12 animate-pulse rounded bg-gray-100" /></TableCell>
            </TableRow>
          </TableBody>
        </Table>
      </div>
    </template>

    <!-- Initial Error State -->
    <div v-else-if="error && records.length === 0" class="flex flex-1 flex-col items-center justify-center px-4 py-14 text-center">
      <CircleAlert class="size-6 text-red-500" />
      <p class="mt-3 text-sm font-medium text-gray-900">{{ t("recordPage.loadFailed") }}</p>
      <p class="mt-1 max-w-xl text-xs text-gray-500">{{ error }}</p>
      <Button class="mt-4 h-8 rounded-md border-gray-200 bg-white text-xs shadow-none" variant="outline" size="sm" @click="$emit('retry')">
        {{ t("common.retry") }}
      </Button>
    </div>

    <!-- Empty State -->
    <div v-else-if="records.length === 0" class="flex flex-1 items-center justify-center px-4 py-16 text-sm text-gray-500">
      {{ t("recordPage.table.noRecordsMatch") }}
    </div>

    <!-- Loaded Rows (subtle dimming during reload, no skeleton flash) -->
    <template v-else>
      <div
        class="min-h-0 flex-1 divide-y divide-gray-100 overflow-y-auto overscroll-contain transition-opacity md:hidden"
        :class="loading ? 'pointer-events-none opacity-60' : 'opacity-100'"
        data-record-list-scroll
      >
        <div
          v-for="record in records"
          :key="record.request_id"
          :data-record-id="record.request_id"
          role="button"
          tabindex="0"
          class="flex w-full flex-col gap-3 p-4 text-left transition-colors hover:bg-gray-50/80 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset"
          @click="$emit('open', record.request_id)"
          @keydown.enter.self="$emit('open', record.request_id)"
          @keydown.space.self.prevent="$emit('open', record.request_id)"
        >
          <div class="flex items-start justify-between gap-3">
            <div class="min-w-0">
              <div class="flex items-center gap-1.5">
                <p class="min-w-0 truncate text-sm font-semibold text-gray-900">{{ record.requested_model_name }}</p>
                <RecordDiagnosticHint v-if="record.request_source === 'ADMIN_DIAGNOSTIC'" :record="record" />
              </div>
            </div>
            <span
              class="inline-flex shrink-0 items-center gap-1.5 rounded-full border px-2 py-0.5 text-[11px] font-medium"
              :class="statusBadgeClass(record.status)"
            >
              <span class="size-1.5 rounded-full" :class="statusDotClass(record.status)" />
              {{ enumLabel(record.status) }}
            </span>
          </div>
          <dl class="grid grid-cols-2 gap-3 text-xs">
            <CompactValue :label="t('recordPage.table.operation')" :value="enumLabel(record.operation)" />
            <CompactValue :label="t(recordOwner(record).label)" :value="recordOwner(record).name" />
            <div class="col-span-2 min-w-0">
              <dt class="text-[11px] text-gray-500">{{ t('recordPage.table.usage') }}</dt>
              <dd class="mt-1 flex items-center gap-3 overflow-x-auto whitespace-nowrap">
                <span v-for="item in usageItems(record)" :key="item.key" class="inline-flex shrink-0 items-center gap-1 font-mono text-xs text-gray-800 tabular-nums">
                  <component :is="item.icon" class="size-3.5 text-gray-400" aria-hidden="true" />
                  <span class="sr-only">{{ item.label }}</span><span aria-hidden="true">{{ item.value }}</span>
                </span>
              </dd>
            </div>
            <CompactValue :label="t('recordPage.table.duration')" :value="timingSummary(record)" mono />
            <div class="min-w-0">
              <dt class="text-[11px] text-gray-500">{{ t(`recordMoneyLabels.metrics.${moneyMetric}`) }}</dt>
              <dd class="mt-1 font-mono text-gray-900 tabular-nums"><p v-for="amount in costAmounts(record)" :key="amount">{{ amount }}</p><span v-if="!costAmounts(record).length" class="text-gray-400">/</span></dd>
            </div>
            <CompactValue :label="t('recordPage.table.time')" :value="formatDate(record.received_at)" />
          </dl>
          <Button variant="ghost" size="sm" class="h-7 self-end px-2.5 text-xs text-gray-600 hover:bg-gray-100 hover:text-gray-900" @click.stop="$emit('open', record.request_id)">
            {{ t('recordPage.table.view') }}
          </Button>
        </div>
      </div>

      <div
        class="app-table-region hidden md:block transition-opacity"
        :class="loading ? 'pointer-events-none opacity-60' : 'opacity-100'"
      >
        <Table scroll>
          <TableHeader sticky>
            <TableRow class="bg-gray-50/90 hover:bg-gray-50/90">
              <TableHead class="w-px text-xs font-medium text-gray-500">{{ t("recordPage.table.model") }}</TableHead>
              <TableHead class="text-xs font-medium text-gray-500">{{ t("recordPage.table.operation") }}</TableHead>
              <TableHead class="text-xs font-medium text-gray-500">{{ t("recordPage.table.user") }}</TableHead>
              <TableHead class="text-xs font-medium text-gray-500">{{ t("recordPage.table.outcome") }}</TableHead>
              <TableHead class="text-xs font-medium text-gray-500">{{ t("recordPage.table.usage") }}</TableHead>
              <TableHead class="text-xs font-medium text-gray-500">{{ t("recordPage.table.duration") }}</TableHead>
              <TableHead class="text-xs font-medium text-gray-500">{{ t(`recordMoneyLabels.metrics.${moneyMetric}`) }}</TableHead>
              <TableHead class="text-xs font-medium text-gray-500">{{ t("recordPage.table.time") }}</TableHead>
              <TableHead class="text-right text-xs font-medium text-gray-500">{{ t("common.actions") }}</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            <TableRow
              v-for="record in records"
              :key="record.request_id"
              :data-record-id="record.request_id"
              class="cursor-pointer border-gray-100 transition-colors hover:bg-gray-50/80"
              tabindex="0"
              @click="$emit('open', record.request_id)"
              @keydown.enter.self="$emit('open', record.request_id)"
              @keydown.space.self.prevent="$emit('open', record.request_id)"
            >
              <TableCell class="w-px max-w-72 py-2.5">
                <div class="flex w-max max-w-68 items-center gap-1.5">
                  <p class="min-w-0 truncate text-sm font-medium text-gray-900">{{ record.requested_model_name }}</p>
                  <RecordDiagnosticHint v-if="record.request_source === 'ADMIN_DIAGNOSTIC'" :record="record" />
                  <RecordModelIdentityHint :record="record" />
                </div>
              </TableCell>
              <TableCell class="py-2.5 text-xs text-gray-600">{{ enumLabel(record.operation) }}</TableCell>
              <TableCell class="max-w-40 py-2.5 text-sm text-gray-800"><p class="truncate">{{ recordOwner(record).name }}</p></TableCell>
              <TableCell class="py-2.5">
                <span
                  class="inline-flex items-center gap-1.5 rounded-full border px-2 py-0.5 text-[11px] font-medium"
                  :class="statusBadgeClass(record.status)"
                >
                  <span class="size-1.5 rounded-full" :class="statusDotClass(record.status)" />
                  {{ enumLabel(record.status) }}
                </span>
              </TableCell>
              <TableCell class="py-2.5 text-xs">
                <div class="flex items-center gap-3 whitespace-nowrap" data-record-usage>
                  <span v-for="item in usageItems(record)" :key="item.key" class="inline-flex shrink-0 items-center gap-1 font-mono text-xs text-gray-800 tabular-nums">
                    <component :is="item.icon" class="size-3.5 text-gray-400" aria-hidden="true" />
                    <span class="sr-only">{{ item.label }}</span><span aria-hidden="true">{{ item.value }}</span>
                  </span>
                </div>
              </TableCell>
              <TableCell class="whitespace-nowrap py-2.5 font-mono text-xs text-gray-700 tabular-nums">{{ timingSummary(record) }}</TableCell>
              <TableCell class="whitespace-nowrap py-2.5 font-mono text-xs font-medium text-gray-900 tabular-nums" data-record-money>
                <p v-for="amount in costAmounts(record)" :key="amount">{{ amount }}</p>
                <span v-if="!costAmounts(record).length" class="text-gray-400">/</span>
              </TableCell>
              <TableCell class="whitespace-nowrap py-2.5 text-xs text-gray-500 tabular-nums">{{ formatDate(record.received_at) }}</TableCell>
              <TableCell class="py-2.5 text-right">
                <Button variant="ghost" size="sm" class="h-7 px-2.5 text-xs text-gray-600 hover:bg-gray-100 hover:text-gray-900" @click.stop="$emit('open', record.request_id)">
                  {{ t("recordPage.table.view") }}
                </Button>
              </TableCell>
            </TableRow>
          </TableBody>
        </Table>
      </div>

      <div v-if="error" class="flex items-center justify-between gap-3 border-t border-red-200/70 bg-red-50/50 px-4 py-2.5">
        <p class="text-xs text-red-700">{{ error }}</p>
        <Button size="sm" variant="outline" class="h-7 border-red-200 bg-white text-xs text-red-700 shadow-none" @click="$emit('retry')">{{ t("common.retry") }}</Button>
      </div>
    </template>

    <div data-table-pagination class="mt-auto flex shrink-0 flex-col gap-2 border-t border-gray-100 bg-gray-50/40 px-3.5 py-2 sm:flex-row sm:items-center sm:justify-between">
      <span class="text-xs text-gray-500 tabular-nums">{{ t("recordPage.pagination.total", { total }) }}</span>
      <Pagination
        v-slot="{ page }"
        :total="total"
        :items-per-page="pageSize"
        :page="currentPage"
        :sibling-count="1"
        show-edges
        class="mx-0 w-auto"
        @update:page="$emit('page', $event)"
      >
        <PaginationContent v-slot="{ items }">
          <PaginationFirst :disabled="loading || loadingMore" />
          <PaginationPrevious :disabled="loading || loadingMore" />
          <template v-for="(item, index) in items" :key="index">
            <PaginationItem v-if="item.type === 'page'" :value="item.value" :is-active="item.value === page">
              {{ item.value }}
            </PaginationItem>
            <PaginationEllipsis v-else :index="index" />
          </template>
          <PaginationNext :disabled="loading || loadingMore" />
          <PaginationLast :disabled="loading || loadingMore" />
        </PaginationContent>
      </Pagination>
    </div>
  </section>
</template>

<script setup lang="ts">
import { defineComponent, h, ref } from "vue";
import { useI18n } from "vue-i18n";
import { ArrowDownToLine, ArrowUpFromLine, CircleAlert, DatabaseZap, ImageDown, ImageUp, Sigma } from "lucide-vue-next";
import { Button } from "@/components/ui/button";
import {
  Pagination,
  PaginationContent,
  PaginationEllipsis,
  PaginationFirst,
  PaginationItem,
  PaginationLast,
  PaginationNext,
  PaginationPrevious,
} from "@/components/ui/pagination";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import type { RequestRecordListItem, RequestMoneyMetric } from "@/services/types";
import { formatDate, formatMilliseconds } from "../composables/recordFormat";
import { requestMoney } from "../composables/costPresentation";
import {
  calculateRecordCacheRate,
  calculateRecordTokensPerSecond,
  buildRecordUsageMetrics,
  recordOwner,
} from "../composables/recordListPresentation";
import { formatIntegerString, formatPicoAmountString, formatTps } from "@/utils/exactAmounts";
import RecordModelIdentityHint from "./RecordModelIdentityHint.vue";
import RecordDiagnosticHint from "./RecordDiagnosticHint.vue";

const props = withDefaults(defineProps<{
  records: RequestRecordListItem[];
  loading: boolean;
  loadingMore: boolean;
  error: string | null;
  currentPage: number;
  pageSize: number;
  total: number;
  moneyMetric?: RequestMoneyMetric;
}>(), { moneyMetric: "VALUATION" });
const emit = defineEmits<{ open: [requestId: string]; page: [page: number]; retry: []; scroll: [top: number] }>();
const tableElement = ref<HTMLElement | null>(null);
const scrollElement = () => Array.from(tableElement.value?.querySelectorAll<HTMLElement>("[data-record-list-scroll], [data-scroll-owner='table']") ?? []).find(element => element.clientHeight > 0);
const rememberScroll = (event: Event) => {
  if (event.target === scrollElement()) emit("scroll", (event.target as HTMLElement).scrollTop);
};
defineExpose({
  scrollTo: (top: number) => scrollElement()?.scrollTo({ top }),
  scrollTop: () => scrollElement()?.scrollTop ?? 0,
});

const { t, te, locale } = useI18n();
const enumLabel = (value: string | null) => {
  if (!value) return t("common.notAvailable");
  const key = `recordPage.diagnostics.enum.${value}`;
  return te(key) ? t(key) : t("common.notAvailable");
};

const statusBadgeClass = (status: string) => {
  if (status === "SUCCESS") return "border-emerald-200/80 bg-emerald-50/80 text-emerald-700";
  if (status === "ERROR") return "border-red-200/80 bg-red-50/80 text-red-700";
  if (status === "CANCELLED") return "border-amber-200/80 bg-amber-50/80 text-amber-700";
  return "border-gray-200 bg-gray-50 text-gray-700";
};

const statusDotClass = (status: string) => {
  if (status === "SUCCESS") return "bg-emerald-500";
  if (status === "ERROR") return "bg-red-500";
  if (status === "CANCELLED") return "bg-amber-500";
  return "bg-gray-400";
};

const usageIcons = { inputTokens: ArrowDownToLine, outputTokens: ArrowUpFromLine, inputImages: ImageDown, outputImages: ImageUp, knownTokenLowerBound: Sigma };
const usageItems = (record: RequestRecordListItem) => {
  const metrics = buildRecordUsageMetrics(record.totals.usage)
    .filter(item => (item.key !== "inputImages" && item.key !== "outputImages") || BigInt(item.value) > 0n)
    .map(item => {
      const value = formatIntegerString(String(item.value), locale.value) ?? String(item.value);
      return { key: item.key, value, label: t(`recordUsageLabels.usageMetric.${item.key}`, { value }), icon: usageIcons[item.key] };
    });
  const rate = calculateRecordCacheRate(record.totals.usage.known_cache_read_input_tokens, record.totals.usage.known_input_tokens);
  return [...metrics, ...(rate == null ? [] : [{ key: "cacheRate", value: `${(rate * 100).toFixed(1)}%`, label: `${t("recordPage.table.cacheRate")} ${(rate * 100).toFixed(1)}%`, icon: DatabaseZap }])];
};
const timingSummary = (record: RequestRecordListItem) => {
  const speed = calculateRecordTokensPerSecond({ ...record, primary_output_tokens: record.totals.usage.primary_output_tokens });
  return `${formatMilliseconds(record.total_duration_ms)}${speed ? ` | ${speed.approximate ? "≈" : ""}${formatTps(speed.value)} tok/s` : ""}`;
};
const costAmounts = (record: RequestRecordListItem) =>
  requestMoney(record, props.moneyMetric).amounts.map(amount => formatPicoAmountString(amount.amount_picos, amount.currency)!);

const CompactValue = defineComponent({
  props: { label: { type: String, required: true }, value: { type: String, required: true }, mono: { type: Boolean, default: false } },
  setup(props) {
    return () => h("div", { class: "min-w-0" }, [
      h("dt", { class: "text-[11px] text-gray-500" }, props.label),
      h("dd", { class: ["mt-1 break-words text-gray-900", props.mono && "font-mono tabular-nums"] }, props.value),
    ]);
  },
});
</script>
