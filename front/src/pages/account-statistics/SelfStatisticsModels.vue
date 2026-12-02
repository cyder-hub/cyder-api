<script setup lang="ts">
import { computed } from "vue";
import { useAppI18n } from "@/i18n";
import SelfErrorNotice from "@/components/account/SelfErrorNotice.vue";
import TokenAmount from "@/components/TokenAmount.vue";
import { Skeleton } from "@/components/ui/skeleton";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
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
import { personalTokenValue, personalWalletText, personalWalletValue } from "../personalStatisticsPresentation";
import { formatRequestCount } from "@/utils/exactAmounts";
import type { PersonalReadValue } from "../personalRead";
import type { SelfStatisticsGrouping, SelfStatisticsModelOrder, SelfStatisticsModels } from "@/services/types/selfStatistics";

const props = defineProps<{
  block: PersonalReadValue<SelfStatisticsModels>;
  grouping: SelfStatisticsGrouping;
  order: SelfStatisticsModelOrder;
  page: number;
  currency?: string;
}>();
const emit = defineEmits<{ change: [grouping: SelfStatisticsGrouping, order: SelfStatisticsModelOrder, page: number]; retry: [] }>();
const { t, locale } = useAppI18n();
const currency = computed(() => props.block.data?.models.items[0]?.wallet.currency ?? props.currency);

function parseNonNegativeBigInt(value: string | null | undefined): bigint | null {
  if (!value || !/^\d+$/.test(value)) return null;
  try {
    return BigInt(value);
  } catch {
    return null;
  }
}

const rows = computed(() => {
  const complete = props.block.data?.query_complete ?? false;
  return (
    props.block.data?.models.items.map((row) => {
      const token = personalTokenValue(row.total_tokens, row.requests.total, complete);
      const walletRaw = personalWalletValue(row.wallet, complete);
      return {
        key: "id" in row ? `${row.kind}:${row.id}` : row.kind,
        name: row.kind === "PHYSICAL_DIRECT" ? t("selfStatistics.direct") : row.name ?? t("selfStatistics.unknownModel"),
        requests: row.requests,
        token,
        amount: personalWalletText(row.wallet, complete, t("selfStatistics.unknown"), false, false),
        sortWeight:
          props.order === "REQUESTS"
            ? complete
              ? parseNonNegativeBigInt(row.requests.total)
              : null
            : props.order === "TOTAL_TOKENS"
              ? parseNonNegativeBigInt(token.value)
              : parseNonNegativeBigInt(walletRaw),
      };
    }) ?? []
  );
});

const maxSortWeight = computed(() => {
  let max = 0n;
  for (const row of rows.value) {
    if (row.sortWeight !== null && row.sortWeight > max) max = row.sortWeight;
  }
  return max;
});

function sharePercent(weight: bigint | null): number {
  if (weight === null || weight <= 0n || maxSortWeight.value <= 0n) return 0;
  return Number((weight * 100n) / maxSortWeight.value);
}

const count = (value: string) => (props.block.data?.query_complete ? formatRequestCount(value, locale.value) ?? "/" : t("selfStatistics.unknown"));

function requestCellClass(key: "total" | "success" | "error" | "cancelled", raw: string): string {
  const isZero = raw === "0";
  if (key === "total") return props.order === "REQUESTS" ? "font-semibold text-gray-900" : "font-medium text-gray-900";
  if (isZero) return "text-gray-400";
  if (key === "error") return "text-red-600";
  if (key === "cancelled") return "text-amber-700";
  return "text-gray-600";
}

function handleGrouping(value: unknown) {
  if (value === "PHYSICAL" || value === "LOGICAL") {
    emit("change", value, props.order, 1);
  }
}
</script>

<template>
  <section class="min-w-0 space-y-3.5" data-self-statistics-groups>
    <div class="flex flex-wrap items-center justify-between gap-3">
      <div class="flex items-center gap-2">
        <h2 class="text-sm font-semibold tracking-tight text-gray-900">{{ t('selfStatistics.modelDetails') }}</h2>
        <span v-if="currency" class="font-mono text-xs text-gray-400">{{ currency }}</span>
      </div>

      <div class="flex w-full min-w-0 flex-wrap items-center gap-2 sm:w-auto">
        <ToggleGroup
          type="single"
          variant="outline"
          size="sm"
          :model-value="grouping"
          :aria-label="t('selfStatistics.grouping')"
          data-self-statistics-grouping
          @update:model-value="handleGrouping"
        >
          <ToggleGroupItem
            v-for="kind in (['PHYSICAL', 'LOGICAL'] as const)"
            :key="kind"
            :value="kind"
            class="text-xs"
          >
            {{ t(`selfStatistics.group.${kind}`) }}
          </ToggleGroupItem>
        </ToggleGroup>

        <Select
          :model-value="order"
          @update:model-value="emit('change', grouping, $event as SelfStatisticsModelOrder, 1)"
        >
          <SelectTrigger
            size="sm"
            class="min-w-0 flex-1 bg-white text-xs transition-colors hover:bg-gray-50 sm:w-44 sm:flex-none"
            :aria-label="t('selfStatistics.sort')"
            data-self-statistics-order
          >
            <SelectValue />
          </SelectTrigger>
          <SelectContent class="rounded-lg border-gray-200/90 bg-white p-1 shadow-sm">
            <SelectItem
              v-for="kind in (['REQUESTS', 'TOTAL_TOKENS', 'WALLET_DEBIT'] as const)"
              :key="kind"
              :value="kind"
              class="rounded-md text-xs sm:text-sm"
            >
              {{ t(`selfStatistics.orders.${kind}`) }}
            </SelectItem>
          </SelectContent>
        </Select>
      </div>
    </div>

    <SelfErrorNotice
      v-if="block.status === 'failure'"
      context="query"
      :reason="block.reason"
      :title="t('selfStatistics.modelsFailed')"
      retry-read
      @retry="emit('retry')"
    />

    <!-- Table-Shaped Loading Skeleton (Zero-Jump) -->
    <template v-else-if="!block.data">
      <div class="divide-y divide-gray-100 rounded-lg border border-gray-200 bg-white md:hidden">
        <div v-for="index in 3" :key="index" class="space-y-3 px-4 py-3.5">
          <div class="flex items-center justify-between gap-3">
            <Skeleton class="h-4 w-36" />
            <Skeleton class="h-4 w-16" />
          </div>
          <div class="grid grid-cols-2 gap-4">
            <Skeleton class="h-4 w-20" />
            <Skeleton class="h-4 w-20" />
          </div>
        </div>
      </div>

      <div class="hidden overflow-hidden rounded-lg border border-gray-200 bg-white md:block">
        <Table scroll>
          <TableHeader>
            <TableRow class="bg-gray-50/80 hover:bg-gray-50/80">
              <TableHead class="text-xs font-medium text-gray-500">{{ t('selfStatistics.model') }}</TableHead>
              <TableHead
                v-for="key in (['total', 'success', 'error', 'cancelled'] as const)"
                :key="key"
                class="text-right text-xs font-medium"
                :class="key === 'total' && order === 'REQUESTS' ? 'text-gray-900' : 'text-gray-500'"
              >
                {{ t(`selfStatistics.requests.${key}`) }}
              </TableHead>
              <TableHead
                class="text-right text-xs font-medium"
                :class="order === 'TOTAL_TOKENS' ? 'text-gray-900' : 'text-gray-500'"
              >
                {{ t('selfStatistics.metrics.TOKENS') }}
              </TableHead>
              <TableHead
                class="text-right text-xs font-medium"
                :class="order === 'WALLET_DEBIT' ? 'text-gray-900' : 'text-gray-500'"
              >
                {{ t('selfStatistics.wallet') }}<span v-if="currency"> ({{ currency }})</span>
              </TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            <TableRow v-for="index in 4" :key="index" class="hover:bg-transparent">
              <TableCell><Skeleton class="h-4 w-44" /></TableCell>
              <TableCell v-for="col in 4" :key="col" class="text-right">
                <Skeleton class="ml-auto h-4 w-12" />
              </TableCell>
              <TableCell class="text-right"><Skeleton class="ml-auto h-4 w-14" /></TableCell>
              <TableCell class="text-right"><Skeleton class="ml-auto h-4 w-16" /></TableCell>
            </TableRow>
          </TableBody>
        </Table>
      </div>
    </template>

    <p
      v-else-if="rows.length === 0"
      class="rounded-lg border border-gray-100 bg-gray-50/50 py-10 text-center text-sm text-gray-500"
    >
      {{ t('selfStatistics.empty') }}
    </p>

    <template v-else>
      <!-- Mobile List -->
      <div class="divide-y divide-gray-100 rounded-lg border border-gray-200 bg-white md:hidden">
        <div v-for="row in rows" :key="row.key" class="px-4 py-3.5" data-self-model-row>
          <div class="flex items-start justify-between gap-3">
            <h3 class="min-w-0 break-words text-sm font-medium text-gray-900">{{ row.name }}</h3>
            <span class="shrink-0 text-sm font-semibold text-gray-900 tabular-nums">
              {{ row.amount }}<span v-if="currency" class="ml-1 font-mono text-[11px] font-normal text-gray-400">{{ currency }}</span>
            </span>
          </div>
          <dl class="mt-2.5 grid grid-cols-2 gap-x-4 gap-y-2 text-xs">
            <div>
              <dt class="text-[11px] text-gray-500">{{ t('selfStatistics.requests.total') }}</dt>
              <dd class="mt-0.5 tabular-nums" :class="requestCellClass('total', row.requests.total)">{{ count(row.requests.total) }}</dd>
            </div>
            <div>
              <dt class="text-[11px] text-gray-500">{{ t('selfStatistics.metrics.TOKENS') }}</dt>
              <dd class="mt-0.5 font-medium text-gray-900 tabular-nums">
                <template v-if="row.token.value !== null"><TokenAmount :value="row.token.value" /></template>
                <span v-else>{{ t('selfStatistics.unknown') }}</span>
              </dd>
            </div>
            <div class="col-span-2 flex flex-wrap items-center gap-x-4 gap-y-1 border-t border-gray-100 pt-2">
              <div v-for="key in (['success', 'error', 'cancelled'] as const)" :key="key" class="flex items-center gap-1.5">
                <dt class="text-[11px] text-gray-500">{{ t(`selfStatistics.requests.${key}`) }}</dt>
                <dd class="tabular-nums" :class="requestCellClass(key, row.requests[key])">{{ count(row.requests[key]) }}</dd>
              </div>
            </div>
          </dl>
        </div>
      </div>

      <!-- Desktop Table -->
      <div class="hidden overflow-hidden rounded-lg border border-gray-200 bg-white md:block">
        <Table scroll>
          <TableHeader>
            <TableRow class="bg-gray-50/80 hover:bg-gray-50/80">
              <TableHead class="text-xs font-medium text-gray-500">{{ t('selfStatistics.model') }}</TableHead>
              <TableHead
                v-for="key in (['total', 'success', 'error', 'cancelled'] as const)"
                :key="key"
                class="text-right text-xs font-medium"
                :class="key === 'total' && order === 'REQUESTS' ? 'text-gray-900' : 'text-gray-500'"
              >
                {{ t(`selfStatistics.requests.${key}`) }}
              </TableHead>
              <TableHead
                class="text-right text-xs font-medium"
                :class="order === 'TOTAL_TOKENS' ? 'text-gray-900' : 'text-gray-500'"
              >
                {{ t('selfStatistics.metrics.TOKENS') }}
              </TableHead>
              <TableHead
                class="text-right text-xs font-medium"
                :class="order === 'WALLET_DEBIT' ? 'text-gray-900' : 'text-gray-500'"
              >
                {{ t('selfStatistics.wallet') }}<span v-if="currency"> ({{ currency }})</span>
              </TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            <TableRow v-for="row in rows" :key="row.key" class="transition-colors hover:bg-gray-50/60" data-self-model-row>
              <TableCell class="max-w-72 whitespace-normal break-words font-medium text-gray-900">
                {{ row.name }}
              </TableCell>
              <TableCell
                v-for="key in (['total', 'success', 'error', 'cancelled'] as const)"
                :key="key"
                class="text-right tabular-nums"
                :class="requestCellClass(key, row.requests[key])"
              >
                <div>{{ count(row.requests[key]) }}</div>
                <div
                  v-if="key === 'total' && order === 'REQUESTS' && sharePercent(row.sortWeight) > 0"
                  class="mt-1 ml-auto h-0.5 w-16 overflow-hidden rounded-full bg-gray-100"
                  aria-hidden="true"
                >
                  <div class="h-full rounded-full bg-gray-900/35" :style="{ width: `${sharePercent(row.sortWeight)}%` }" />
                </div>
              </TableCell>
              <TableCell
                class="text-right tabular-nums"
                :class="order === 'TOTAL_TOKENS' ? 'font-semibold text-gray-900' : 'text-gray-800'"
              >
                <div>
                  <template v-if="row.token.value !== null"><TokenAmount :value="row.token.value" /></template>
                  <span v-else class="text-gray-400">{{ t('selfStatistics.unknown') }}</span>
                </div>
                <div
                  v-if="order === 'TOTAL_TOKENS' && sharePercent(row.sortWeight) > 0"
                  class="mt-1 ml-auto h-0.5 w-16 overflow-hidden rounded-full bg-gray-100"
                  aria-hidden="true"
                >
                  <div class="h-full rounded-full bg-gray-900/35" :style="{ width: `${sharePercent(row.sortWeight)}%` }" />
                </div>
              </TableCell>
              <TableCell
                class="text-right tabular-nums"
                :class="order === 'WALLET_DEBIT' ? 'font-semibold text-gray-900' : 'text-gray-800'"
              >
                <div>{{ row.amount }}</div>
                <div
                  v-if="order === 'WALLET_DEBIT' && sharePercent(row.sortWeight) > 0"
                  class="mt-1 ml-auto h-0.5 w-16 overflow-hidden rounded-full bg-gray-100"
                  aria-hidden="true"
                >
                  <div class="h-full rounded-full bg-gray-900/35" :style="{ width: `${sharePercent(row.sortWeight)}%` }" />
                </div>
              </TableCell>
            </TableRow>
          </TableBody>
        </Table>
      </div>
    </template>

    <Pagination
      v-if="block.data && block.data.models.total > block.data.models.limit"
      v-slot="{ page: current }"
      data-self-statistics-pagination
      :total="block.data.models.total"
      :items-per-page="50"
      :page="page"
      :disabled="block.status === 'loading'"
      :sibling-count="1"
      show-edges
      @update:page="emit('change', grouping, order, $event)"
    >
      <PaginationContent v-slot="{ items }">
        <PaginationFirst />
        <PaginationPrevious />
        <template v-for="(item, index) in items" :key="index">
          <PaginationItem v-if="item.type === 'page'" :value="item.value" :is-active="item.value === current">
            {{ item.value }}
          </PaginationItem>
          <PaginationEllipsis v-else :index="index" />
        </template>
        <PaginationNext />
        <PaginationLast />
      </PaginationContent>
    </Pagination>
  </section>
</template>
