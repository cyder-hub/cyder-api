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
        <Button
          v-for="record in records"
          :key="record.identity.request_id"
          variant="ghost"
          class="h-auto w-full flex-col items-stretch space-y-3 rounded-none p-4 text-left hover:bg-muted/50"
          @click="$emit('open', record.identity.request_id)"
        >
          <div class="flex items-start justify-between gap-3">
            <div class="min-w-0">
              <p class="truncate text-sm font-semibold">{{ requestIdentity(record).fullName || t("recordPage.value.unavailable") }}</p>
              <p class="mt-1 truncate text-xs text-muted-foreground">{{ target(record) }}</p>
            </div>
            <Badge :variant="getStatusBadgeVariant(record.outcome.status)">{{ enumLabel(record.outcome.status) }}</Badge>
          </div>
          <div class="grid grid-cols-2 gap-3 text-xs">
            <CompactValue :label="t('recordPage.table.apiKey')" :value="record.api_key.name" />
            <CompactValue v-if="usage(record)" :label="t('recordPage.table.usage')" :value="usage(record)" mono />
            <CompactValue :label="t('recordPage.table.duration')" :value="latency(record)" mono />
            <CompactValue v-if="cost(record)" :label="t('recordPage.table.cost')" :value="cost(record)!" mono />
            <CompactValue :label="t('recordPage.table.time')" :value="formatDate(record.timing.received_at)" />
          </div>
        </Button>
      </div>

      <div class="app-table-region hidden md:block">
        <Table scroll>
          <TableHeader sticky>
            <TableRow class="bg-muted/50 hover:bg-muted/50">
              <TableHead>{{ t("recordPage.table.model") }}</TableHead>
              <TableHead>{{ t("recordPage.table.target") }}</TableHead>
              <TableHead>{{ t("recordPage.table.apiKey") }}</TableHead>
              <TableHead>{{ t("recordPage.table.outcome") }}</TableHead>
              <TableHead>{{ t("recordPage.table.usage") }}</TableHead>
              <TableHead>{{ t("recordPage.table.duration") }}</TableHead>
              <TableHead>{{ t("recordPage.table.cost") }}</TableHead>
              <TableHead>{{ t("recordPage.table.time") }}</TableHead>
              <TableHead class="text-right">{{ t("common.actions") }}</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            <TableRow
              v-for="record in records"
              :key="record.identity.request_id"
              class="cursor-pointer"
              tabindex="0"
              @click="$emit('open', record.identity.request_id)"
              @keydown.enter="$emit('open', record.identity.request_id)"
            >
              <TableCell>
                <div class="max-w-[16rem]">
                  <p class="truncate text-sm font-medium">{{ requestIdentity(record).fullName || t("recordPage.value.unavailable") }}</p>
                  <p class="mt-1 text-xs text-muted-foreground">{{ enumLabel(record.request.operation) }} · {{ enumLabel(record.request.downstream_protocol) }}</p>
                </div>
              </TableCell>
              <TableCell>
                <p class="text-sm font-medium">{{ record.target?.provider.name || t("recordPage.value.notFormed") }}</p>
                <p v-if="record.target" class="mt-1 text-xs text-muted-foreground">{{ record.target.model.public_name }}<span v-if="record.target.channel_api"> · {{ record.target.channel_api.identity.api.api_id }}</span></p>
              </TableCell>
              <TableCell class="max-w-40 truncate text-sm">{{ record.api_key.name }}</TableCell>
              <TableCell>
                <Badge :variant="getStatusBadgeVariant(record.outcome.status)">{{ enumLabel(record.outcome.status) }}</Badge>
                <p v-if="record.outcome.error_code" class="mt-1 text-xs text-destructive">{{ enumLabel(record.outcome.error_code) }}</p>
              </TableCell>
              <TableCell class="whitespace-nowrap font-mono text-xs">{{ usage(record) }}</TableCell>
              <TableCell class="whitespace-nowrap font-mono text-xs">{{ latency(record) }}</TableCell>
              <TableCell class="whitespace-nowrap font-mono text-xs">
                <span v-if="cost(record)">{{ cost(record) }}</span>
              </TableCell>
              <TableCell class="whitespace-nowrap text-xs text-muted-foreground">{{ formatDate(record.timing.received_at) }}</TableCell>
              <TableCell class="text-right">
                <Button variant="ghost" size="sm" @click.stop="$emit('open', record.identity.request_id)">{{ t("recordPage.table.view") }}</Button>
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
import type { RequestRecordListItem } from "@/services/types";
import { formatDate, formatMilliseconds, getStatusBadgeVariant } from "../composables/recordFormat";
import { formatPicoAmount } from "../composables/costPresentation";
import { presentRequestIdentity } from "../composables/requestIdentityPresentation";

defineProps<{
  records: RequestRecordListItem[];
  loading: boolean;
  loadingMore: boolean;
  error: string | null;
  currentPage: number;
  pageSize: number;
  total: number;
}>();
defineEmits<{ open: [requestId: string]; page: [page: number]; retry: [] }>();

const { t, te } = useI18n();
const integer = (value: number | null) =>
  value === null || !Number.isSafeInteger(value) ? null : new Intl.NumberFormat().format(value);
const enumLabel = (value: string) => {
  const key = `recordPage.diagnostics.enum.${value}`;
  return te(key) ? t(key) : value;
};
const requestIdentity = (record: RequestRecordListItem) => presentRequestIdentity(record.requested_model, record.logical_model);
const target = (record: RequestRecordListItem) =>
  record.target ? `${record.target.provider.name} · ${record.target.model.public_name}` : t("recordPage.value.notFormed");
const cacheRate = (record: RequestRecordListItem) => {
  const cached = record.usage.cache_read_input_tokens;
  const total = record.usage.total_input_tokens;
  return cached != null && total != null && cached > 0 && total > 0
    ? `${t("recordPage.table.cacheRate")} ${((cached / total) * 100).toFixed(1)}%`
    : null;
};
const usage = (record: RequestRecordListItem) => [
  record.usage.total_input_tokens != null ? `${t("recordPage.table.input")} ${integer(record.usage.total_input_tokens)}` : null,
  record.usage.output_tokens != null ? `${t("recordPage.table.output")} ${integer(record.usage.output_tokens)}` : null,
  cacheRate(record),
].filter(Boolean).join(" · ");
const tps = (record: RequestRecordListItem) => {
  const output = record.usage.output_tokens;
  const ttft = record.timing.first_token_after_ms;
  if (output == null || output <= 0 || ttft == null) return null;
  const generationMs = record.timing.total_duration_ms - ttft;
  if (generationMs <= 0) return null;
  const value = output / (generationMs / 1000);
  return Number.isFinite(value) && value > 0 ? `TPS ${value.toFixed(1)}` : null;
};
const latency = (record: RequestRecordListItem) => [
  record.timing.first_token_after_ms != null ? `${t("recordPage.table.ttft")} ${formatMilliseconds(record.timing.first_token_after_ms)}` : null,
  tps(record),
  `${t("recordPage.table.total")} ${formatMilliseconds(record.timing.total_duration_ms)}`,
].filter(Boolean).join(" · ");
const cost = (record: RequestRecordListItem) => {
  if (!record.cost) return null;
  if (record.cost.status === "NOT_BILLABLE") return t("recordPage.table.free");
  const amount = formatPicoAmount(record.cost.amount_picos, record.cost.currency);
  return amount && !record.cost.settled ? `${amount} · ${t("recordPage.table.estimated")}` : amount;
};

const CompactValue = defineComponent({
  props: { label: { type: String, required: true }, value: { type: String, required: true }, mono: { type: Boolean, default: false } },
  setup(fieldProps) {
    return () => h("div", { class: "min-w-0" }, [
      h("dt", { class: "text-muted-foreground" }, fieldProps.label),
      h("dd", { class: ["mt-1 break-words", fieldProps.mono && "font-mono"] }, fieldProps.value),
    ]);
  },
});
</script>
