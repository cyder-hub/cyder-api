<script setup lang="ts">
import { computed } from "vue";
import { useAppI18n } from "@/i18n";
import SelfErrorNotice from "@/components/account/SelfErrorNotice.vue";
import TokenAmount from "@/components/TokenAmount.vue";
import { Skeleton } from "@/components/ui/skeleton";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { Pagination, PaginationContent, PaginationEllipsis, PaginationFirst, PaginationItem, PaginationLast, PaginationNext, PaginationPrevious } from "@/components/ui/pagination";
import { personalTokenValue, personalWalletText } from "../personalStatisticsPresentation";
import { formatRequestCount } from "@/utils/exactAmounts";
import type { PersonalReadValue } from "../personalRead";
import type { SelfStatisticsGrouping, SelfStatisticsModelOrder, SelfStatisticsModels } from "@/services/types/selfStatistics";

const props = defineProps<{ block: PersonalReadValue<SelfStatisticsModels>; grouping: SelfStatisticsGrouping; order: SelfStatisticsModelOrder; page: number; currency?: string }>();
const emit = defineEmits<{ change: [grouping: SelfStatisticsGrouping, order: SelfStatisticsModelOrder, page: number]; retry: [] }>();
const { t, locale } = useAppI18n();
const currency = computed(() => props.block.data?.models.items[0]?.wallet.currency ?? props.currency);
const rows = computed(() => props.block.data?.models.items.map(row => ({
  key: "id" in row ? `${row.kind}:${row.id}` : row.kind,
  name: row.kind === "PHYSICAL_DIRECT" ? t("selfStatistics.direct") : row.name ?? t("selfStatistics.unknownModel"),
  requests: row.requests,
  token: personalTokenValue(row.total_tokens, row.requests.total, props.block.data!.query_complete),
  amount: personalWalletText(row.wallet, props.block.data!.query_complete, t("selfStatistics.unknown"), false, false),
})) ?? []);
const count = (value: string) => props.block.data?.query_complete ? formatRequestCount(value, locale.value) ?? "/" : t("selfStatistics.unknown");
</script>

<template>
  <section class="min-w-0 space-y-3" data-self-statistics-groups>
    <div class="flex flex-wrap items-center justify-between gap-3"><h2 class="text-base font-semibold">{{ t('selfStatistics.modelDetails') }}<span v-if="currency" class="ml-2 text-xs font-normal text-gray-500">{{ currency }}</span></h2>
      <div class="flex w-full min-w-0 gap-2 sm:w-auto"><Select :model-value="grouping" @update:model-value="emit('change', $event as SelfStatisticsGrouping, order, 1)"><SelectTrigger class="min-w-0 flex-1 sm:w-36 sm:flex-none" :aria-label="t('selfStatistics.grouping')" data-self-statistics-grouping><SelectValue /></SelectTrigger><SelectContent><SelectItem v-for="kind in (['PHYSICAL', 'LOGICAL'] as const)" :key="kind" :value="kind">{{ t(`selfStatistics.group.${kind}`) }}</SelectItem></SelectContent></Select>
        <Select :model-value="order" @update:model-value="emit('change', grouping, $event as SelfStatisticsModelOrder, 1)"><SelectTrigger class="min-w-0 flex-1 sm:w-44 sm:flex-none" :aria-label="t('selfStatistics.sort')" data-self-statistics-order><SelectValue /></SelectTrigger><SelectContent><SelectItem v-for="kind in (['REQUESTS', 'TOTAL_TOKENS', 'WALLET_DEBIT'] as const)" :key="kind" :value="kind">{{ t(`selfStatistics.orders.${kind}`) }}</SelectItem></SelectContent></Select>
      </div>
    </div>
    <SelfErrorNotice v-if="block.status === 'failure'" context="query" :reason="block.reason" :title="t('selfStatistics.modelsFailed')" retry-read @retry="emit('retry')" />
    <Skeleton v-else-if="!block.data" class="h-44 w-full" />
    <p v-else-if="rows.length === 0" class="py-8 text-center text-sm text-gray-500">{{ t('selfStatistics.empty') }}</p>
    <template v-else>
      <div class="divide-y divide-gray-100 md:hidden"><div v-for="row in rows" :key="row.key" class="py-3" data-self-model-row><h3 class="break-words text-sm font-medium">{{ row.name }}</h3><dl class="mt-3 grid grid-cols-2 gap-x-4 gap-y-3 text-xs">
        <div v-for="key in (['total', 'success', 'error', 'cancelled'] as const)" :key="key"><dt class="text-gray-500">{{ t(`selfStatistics.requests.${key}`) }}</dt><dd class="mt-1 tabular-nums">{{ count(row.requests[key]) }}</dd></div>
        <div><dt class="text-gray-500">{{ t('selfStatistics.metrics.TOKENS') }}</dt><dd class="mt-1 tabular-nums"><template v-if="row.token.value !== null"><TokenAmount :value="row.token.value" /></template><span v-else>{{ t('selfStatistics.unknown') }}</span></dd></div>
        <div><dt class="text-gray-500">{{ t('selfStatistics.wallet') }}<span v-if="currency"> ({{ currency }})</span></dt><dd class="mt-1 break-words tabular-nums">{{ row.amount }}</dd></div>
      </dl></div></div>
      <div class="hidden overflow-hidden rounded-md border border-gray-200 md:block"><Table scroll><TableHeader><TableRow class="bg-gray-50/80"><TableHead>{{ t('selfStatistics.model') }}</TableHead><TableHead v-for="key in (['total', 'success', 'error', 'cancelled'] as const)" :key="key" class="text-right">{{ t(`selfStatistics.requests.${key}`) }}</TableHead><TableHead class="text-right">{{ t('selfStatistics.metrics.TOKENS') }}</TableHead><TableHead class="text-right">{{ t('selfStatistics.wallet') }}<span v-if="currency"> ({{ currency }})</span></TableHead></TableRow></TableHeader><TableBody><TableRow v-for="row in rows" :key="row.key" data-self-model-row><TableCell class="max-w-64 whitespace-normal break-words font-medium">{{ row.name }}</TableCell><TableCell v-for="key in (['total', 'success', 'error', 'cancelled'] as const)" :key="key" class="text-right tabular-nums">{{ count(row.requests[key]) }}</TableCell><TableCell class="text-right tabular-nums"><template v-if="row.token.value !== null"><TokenAmount :value="row.token.value" /></template><span v-else>{{ t('selfStatistics.unknown') }}</span></TableCell><TableCell class="text-right tabular-nums">{{ row.amount }}</TableCell></TableRow></TableBody></Table></div>
    </template>
    <Pagination v-if="block.data && block.data.models.total > block.data.models.limit" v-slot="{ page: current }" data-self-statistics-pagination :total="block.data.models.total" :items-per-page="50" :page="page" :disabled="block.status === 'loading'" :sibling-count="1" show-edges @update:page="emit('change', grouping, order, $event)"><PaginationContent v-slot="{ items }"><PaginationFirst /><PaginationPrevious /><template v-for="(item, index) in items" :key="index"><PaginationItem v-if="item.type === 'page'" :value="item.value" :is-active="item.value === current">{{ item.value }}</PaginationItem><PaginationEllipsis v-else :index="index" /></template><PaginationNext /><PaginationLast /></PaginationContent></Pagination>
  </section>
</template>
