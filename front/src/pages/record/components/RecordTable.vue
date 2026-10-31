<template>
  <section class="flex min-h-[20rem] flex-1 flex-col overflow-hidden border border-border bg-background">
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
      <div class="divide-y divide-border md:hidden">
        <div
          v-for="record in records"
          :key="record.request_id"
          :data-record-id="record.request_id"
          role="button"
          tabindex="0"
          class="w-full space-y-3 p-4 text-left hover:bg-muted/50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset"
          @click="$emit('open', record.request_id)"
          @keydown.enter="$emit('open', record.request_id)"
          @keydown.space.prevent="$emit('open', record.request_id)"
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
            <template v-if="modelIdentity(record).hasDetails">
              <CompactValue v-if="identityText(record, 'logicalModelName')" :label="t('recordPage.table.logicalModel')" :value="identityText(record, 'logicalModelName')" mono />
              <CompactValue v-if="identityText(record, 'physicalModelName')" :label="t('recordPage.table.physicalModel')" :value="identityText(record, 'physicalModelName')" mono />
              <CompactValue v-if="identityText(record, 'upstreamModelName')" :label="t('recordPage.table.upstreamModel')" :value="identityText(record, 'upstreamModelName')" mono />
            </template>
            <CompactValue :label="t('recordPage.table.operation')" :value="enumLabel(record.operation)" />
            <CompactValue :label="t('recordV23.request')" :value="transformStatus(record.request_transform_status)" :data-request-transform-status="record.request_transform_status" />
            <CompactValue :label="t('recordV23.response')" :value="transformStatus(record.response_transform_status)" :data-response-transform-status="record.response_transform_status" />
            <CompactValue :label="t('recordPage.table.user')" :value="record.user_name" />
            <CompactValue :label="t('recordPage.detail.fields.apiKey')" :value="`${record.api_key_name} · ${record.api_key_mask}`" mono />
            <CompactValue v-if="record.provider_name" :label="t('recordPage.detail.fields.provider')" :value="record.provider_name" />
            <CompactValue :label="t('recordV22.upstreamReportedModel')" :value="record.upstream_reported_model ?? '—'" />
            <CompactValue v-if="usageSummary(record)" :label="t('recordPage.table.usage')" :value="usageSummary(record)" :detail="usageSummary(record, true)" mono />
            <CompactValue :label="t('recordPage.table.duration')" :value="timingSummary(record)" mono />
            <CompactValue :label="t(`recordV22.metrics.${moneyMetric}`)" :value="cost(record)" mono />
            <CompactValue :label="t('recordPage.table.time')" :value="formatDate(record.received_at)" />
          </dl>
        </div>
      </div>

      <div class="app-table-region hidden md:block">
        <Table scroll>
          <TableHeader sticky>
            <TableRow class="bg-muted/50 hover:bg-muted/50">
              <TableHead>{{ t("recordPage.table.model") }}</TableHead>
              <TableHead>{{ t("recordPage.table.operation") }}</TableHead>
              <TableHead>{{ t("recordPage.table.user") }}</TableHead>
              <TableHead>{{ t("recordPage.table.outcome") }}</TableHead>
              <TableHead>{{ t("recordV23.request") }}</TableHead>
              <TableHead>{{ t("recordV23.response") }}</TableHead>
              <TableHead>{{ t("recordV22.upstreamReportedModel") }}</TableHead>
              <TableHead>{{ t("recordPage.table.usage") }}</TableHead>
              <TableHead>{{ t("recordPage.table.duration") }}</TableHead>
              <TableHead>{{ t(`recordV22.metrics.${moneyMetric}`) }}</TableHead>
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
              @keydown.enter="$emit('open', record.request_id)"
              @keydown.space.prevent="$emit('open', record.request_id)"
            >
              <TableCell>
                <div class="flex items-center gap-1">
                  <p class="min-w-0 max-w-64 truncate text-sm font-medium">{{ record.requested_model_name }}</p>
                  <RecordDiagnosticHint v-if="record.request_source === 'ADMIN_DIAGNOSTIC'" :record="record" />
                  <RecordModelIdentityHint :record="record" />
                </div>
                <p v-if="record.provider_name" class="mt-1 text-xs text-muted-foreground">{{ record.provider_name }}</p>
              </TableCell>
              <TableCell class="text-xs">{{ enumLabel(record.operation) }}</TableCell>
              <TableCell class="max-w-52 text-sm"><p class="truncate">{{ record.user_name }}</p><p class="mt-1 truncate text-xs text-muted-foreground">{{ record.api_key_name }}</p><p class="mt-1 break-all font-mono text-xs text-muted-foreground">{{ record.api_key_mask }}</p></TableCell>
              <TableCell>
                <Badge :variant="getStatusBadgeVariant(record.status)">{{ enumLabel(record.status) }}</Badge>
                <p v-if="record.error_code" class="mt-1 text-xs text-destructive">{{ enumLabel(record.error_code) }}</p>
              </TableCell>
              <TableCell :data-request-transform-status="record.request_transform_status"><Badge variant="outline">{{ transformStatus(record.request_transform_status) }}</Badge></TableCell>
              <TableCell :data-response-transform-status="record.response_transform_status"><Badge variant="outline">{{ transformStatus(record.response_transform_status) }}</Badge></TableCell>
              <TableCell class="max-w-44 break-words text-xs">{{ record.upstream_reported_model ?? "—" }}</TableCell>
              <TableCell class="text-xs">
                <p v-if="usageSummary(record)" class="whitespace-nowrap font-mono text-foreground"><HelpHint text :label="t('recordPage.table.usage')" :content="usageSummary(record, true)" class="h-auto w-auto justify-start p-0 text-inherit hover:bg-transparent"><template #icon>{{ usageSummary(record) }}</template></HelpHint></p>
              </TableCell>
              <TableCell class="whitespace-nowrap font-mono text-xs">{{ timingSummary(record) }}</TableCell>
              <TableCell class="whitespace-nowrap font-mono text-xs">{{ cost(record) }}</TableCell>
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
import { defineComponent, h } from "vue";
import { useI18n } from "vue-i18n";
import { CircleAlert, Loader2 } from "lucide-vue-next";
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
import { buildRecordModelIdentity } from "../composables/recordModelIdentity";
import {
  calculateRecordCacheRate,
  buildRecordTimingMetrics,
  buildRecordUsageMetrics,
} from "../composables/recordListPresentation";
import HelpHint from "@/components/HelpHint.vue";
import { formatIntegerString, formatTps } from "@/utils/exactAmounts";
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
defineEmits<{ open: [requestId: string]; page: [page: number]; retry: [] }>();

const { t, te, locale } = useI18n();
const enumLabel = (value: string | null) => {
  if (!value) return t("common.notAvailable");
  const key = `recordPage.diagnostics.enum.${value}`;
  return te(key) ? t(key) : t("common.notAvailable");
};
const transformStatus = (value: string) => te(`recordV23.statuses.${value}`) ? t(`recordV23.statuses.${value}`) : t("common.notAvailable");
const integer = (value: number | string) => new Intl.NumberFormat().format(typeof value === "string" ? BigInt(value) : value);
const modelIdentity = (record: RequestRecordListItem) =>
  buildRecordModelIdentity(record);
const identityText = (
  record: RequestRecordListItem,
  key: "logicalModelName" | "physicalModelName" | "upstreamModelName",
) => modelIdentity(record)[key] ?? "";
const usageSummary = (record: RequestRecordListItem, exact = false) =>
  [
    ...buildRecordUsageMetrics(record.totals.usage)
      .map((item) => t(`recordV2.usageMetric.${item.key}`, { value: !exact && (item.key === "inputTokens" || item.key === "outputTokens") ? formatIntegerString(String(item.value), locale.value) ?? integer(item.value) : integer(item.value) })),
    (() => {
      const rate = calculateRecordCacheRate(
        record.totals.usage.known_cache_read_input_tokens,
        record.totals.usage.known_input_tokens,
      );
      return rate == null ? null : `${t("recordPage.table.cacheRate")} ${(rate * 100).toFixed(1)}%`;
    })(),
  ].filter(Boolean).join(" · ");
const timingSummary = (record: RequestRecordListItem) =>
  buildRecordTimingMetrics({...record,primary_output_tokens:record.totals.usage.primary_output_tokens})
    .map((item) => item.unit === "ms"
      ? t(`recordV2.timingMetric.${item.key}`, { value: formatMilliseconds(item.value) })
      : t(`recordV2.timingMetric.${item.key}`, { value: formatTps(item.value) }))
    .join(" · ");
const cost = (record: RequestRecordListItem) => {
  const summary = requestMoney(record, props.moneyMetric);
  const amount = summary.amount ?? t("recordV22.unknownAmount");
  return `${amount}${summary.usd ? ` · ${summary.usd}` : ""} · ${t(`recordV22.status.${summary.status}`)}`;
};

const CompactValue = defineComponent({
  props: { label: { type: String, required: true }, value: { type: String, required: true }, mono: { type: Boolean, default: false }, detail: { type: String, default: "" } },
  setup(props) {
    return () => h("div", { class: "min-w-0" }, [
      h("dt", { class: "text-muted-foreground" }, props.label),
      h("dd", { class: ["mt-1 break-words", props.mono && "font-mono"] }, props.detail ? h(HelpHint, {text:true,label:props.label,content:props.detail,class:"h-auto w-auto p-0 text-inherit hover:bg-transparent"}, {icon:()=>props.value}) : props.value),
    ]);
  },
});
</script>
