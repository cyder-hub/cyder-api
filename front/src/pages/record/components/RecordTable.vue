<template>
  <section ref="tableElement" class="flex min-h-0 flex-1 flex-col overflow-hidden border border-border bg-background" @scroll.capture="rememberScroll">
    <div v-if="loading" class="flex flex-1 items-center justify-center px-4 py-16">
      <Loader2 class="mr-2 size-5 animate-spin text-muted-foreground" />
      <span class="text-sm text-muted-foreground">{{ t("recordPage.loading") }}</span>
    </div>
    <div v-else-if="error && records.length === 0" class="flex flex-1 flex-col items-center justify-center px-4 py-14 text-center">
      <CircleAlert class="size-6 text-destructive" />
      <p class="mt-3 text-sm font-medium">{{ t("recordPage.loadFailed") }}</p>
      <p class="mt-1 max-w-xl text-xs text-muted-foreground">{{ error }}</p>
      <Button class="mt-4" variant="outline" @click="$emit('retry')">{{ t("common.retry") }}</Button>
    </div>
    <div v-else-if="records.length === 0" class="flex flex-1 items-center justify-center px-4 py-16 text-sm text-muted-foreground">
      {{ t("recordPage.table.noRecordsMatch") }}
    </div>

    <template v-else>
      <div class="min-h-0 flex-1 divide-y divide-border overflow-y-auto overscroll-contain md:hidden" data-record-list-scroll>
        <div
          v-for="record in records"
          :key="record.request_id"
          :data-record-id="record.request_id"
          role="button"
          tabindex="0"
          class="flex w-full flex-col gap-3 p-4 text-left hover:bg-muted/50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset"
          @click="$emit('open', record.request_id)"
          @keydown.enter.self="$emit('open', record.request_id)"
          @keydown.space.self.prevent="$emit('open', record.request_id)"
        >
          <div class="flex items-start justify-between gap-3">
            <div class="min-w-0">
              <div class="flex items-center gap-1">
                <p class="min-w-0 truncate text-sm font-semibold">{{ record.requested_model_name }}</p>
                <RecordDiagnosticHint v-if="record.request_source === 'ADMIN_DIAGNOSTIC'" :record="record" />
              </div>
            </div>
            <Badge :variant="getStatusBadgeVariant(record.status)">{{ enumLabel(record.status) }}</Badge>
          </div>
          <dl class="grid grid-cols-2 gap-3 text-xs">
            <CompactValue :label="t('recordPage.table.operation')" :value="enumLabel(record.operation)" />
            <CompactValue :label="t('recordPage.table.user')" :value="record.user_name" />
            <div class="col-span-2 min-w-0">
              <dt class="text-muted-foreground">{{ t('recordPage.table.usage') }}</dt>
              <dd class="mt-1 flex items-center gap-3 overflow-x-auto whitespace-nowrap">
                <span v-for="item in usageItems(record)" :key="item.key" class="inline-flex shrink-0 items-center gap-1 font-mono text-xs text-foreground">
                  <component :is="item.icon" class="size-3.5 text-muted-foreground" aria-hidden="true" />
                  <span class="sr-only">{{ item.label }}</span><span aria-hidden="true">{{ item.value }}</span>
                </span>
              </dd>
            </div>
            <CompactValue :label="t('recordPage.table.duration')" :value="timingSummary(record)" mono />
            <div class="min-w-0">
              <dt class="text-muted-foreground">{{ t(`recordMoneyLabels.metrics.${moneyMetric}`) }}</dt>
              <dd class="mt-1 font-mono"><p v-for="amount in costAmounts(record)" :key="amount">{{ amount }}</p><span v-if="!costAmounts(record).length">/</span></dd>
            </div>
            <CompactValue :label="t('recordPage.table.time')" :value="formatDate(record.received_at)" />
          </dl>
          <Button variant="ghost" size="sm" class="self-end" @click.stop="$emit('open', record.request_id)">{{ t('recordPage.table.view') }}</Button>
        </div>
      </div>

      <div class="app-table-region hidden md:block">
        <Table scroll>
          <TableHeader sticky>
            <TableRow class="bg-muted/50 hover:bg-muted/50">
              <TableHead class="w-px">{{ t("recordPage.table.model") }}</TableHead>
              <TableHead>{{ t("recordPage.table.operation") }}</TableHead>
              <TableHead>{{ t("recordPage.table.user") }}</TableHead>
              <TableHead>{{ t("recordPage.table.outcome") }}</TableHead>
              <TableHead>{{ t("recordPage.table.usage") }}</TableHead>
              <TableHead>{{ t("recordPage.table.duration") }}</TableHead>
              <TableHead>{{ t(`recordMoneyLabels.metrics.${moneyMetric}`) }}</TableHead>
              <TableHead>{{ t("recordPage.table.time") }}</TableHead>
              <TableHead class="text-right">{{ t("common.actions") }}</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            <TableRow
              v-for="record in records"
              :key="record.request_id"
              :data-record-id="record.request_id"
              class="cursor-pointer"
              tabindex="0"
              @click="$emit('open', record.request_id)"
              @keydown.enter.self="$emit('open', record.request_id)"
              @keydown.space.self.prevent="$emit('open', record.request_id)"
            >
              <TableCell class="w-px max-w-72">
                <div class="flex w-max max-w-68 items-center gap-1">
                  <p class="min-w-0 truncate text-sm font-medium">{{ record.requested_model_name }}</p>
                  <RecordDiagnosticHint v-if="record.request_source === 'ADMIN_DIAGNOSTIC'" :record="record" />
                  <RecordModelIdentityHint :record="record" />
                </div>
              </TableCell>
              <TableCell class="text-xs">{{ enumLabel(record.operation) }}</TableCell>
              <TableCell class="max-w-40 text-sm"><p class="truncate">{{ record.user_name }}</p></TableCell>
              <TableCell>
                <Badge :variant="getStatusBadgeVariant(record.status)">{{ enumLabel(record.status) }}</Badge>
              </TableCell>
              <TableCell class="text-xs">
                <div class="flex items-center gap-3 whitespace-nowrap" data-record-usage>
                  <span v-for="item in usageItems(record)" :key="item.key" class="inline-flex shrink-0 items-center gap-1 font-mono text-xs text-foreground">
                    <component :is="item.icon" class="size-3.5 text-muted-foreground" aria-hidden="true" />
                    <span class="sr-only">{{ item.label }}</span><span aria-hidden="true">{{ item.value }}</span>
                  </span>
                </div>
              </TableCell>
              <TableCell class="whitespace-nowrap font-mono text-xs">{{ timingSummary(record) }}</TableCell>
              <TableCell class="whitespace-nowrap font-mono text-xs" data-record-money><p v-for="amount in costAmounts(record)" :key="amount">{{ amount }}</p><span v-if="!costAmounts(record).length">/</span></TableCell>
              <TableCell class="whitespace-nowrap text-xs text-muted-foreground">{{ formatDate(record.received_at) }}</TableCell>
              <TableCell class="text-right">
                <Button variant="ghost" size="sm" @click.stop="$emit('open', record.request_id)">{{ t("recordPage.table.view") }}</Button>
              </TableCell>
            </TableRow>
          </TableBody>
        </Table>
      </div>

      <div v-if="error" class="flex items-center justify-between gap-3 border-t border-destructive/20 bg-destructive/5 px-4 py-3">
        <p class="text-xs text-destructive">{{ error }}</p>
        <Button size="sm" variant="outline" @click="$emit('retry')">{{ t("common.retry") }}</Button>
      </div>
    </template>

    <div data-table-pagination class="mt-auto flex shrink-0 flex-col gap-2 border-t border-border bg-background px-3 py-2 sm:flex-row sm:items-center sm:justify-between">
      <span class="text-xs text-muted-foreground">{{ t("recordPage.pagination.total", { total }) }}</span>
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
import { ArrowDownToLine, ArrowUpFromLine, CircleAlert, DatabaseZap, ImageDown, ImageUp, Loader2, Sigma } from "lucide-vue-next";
import { Badge } from "@/components/ui/badge";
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
import { formatDate, formatMilliseconds, getStatusBadgeVariant } from "../composables/recordFormat";
import { requestMoney } from "../composables/costPresentation";
import {
  calculateRecordCacheRate,
  calculateRecordTokensPerSecond,
  buildRecordUsageMetrics,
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
      h("dt", { class: "text-muted-foreground" }, props.label),
      h("dd", { class: ["mt-1 break-words", props.mono && "font-mono"] }, props.value),
    ]);
  },
});
</script>
