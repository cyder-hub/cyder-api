<script setup lang="ts">
import { computed, shallowRef, watch } from "vue";
import { useI18n } from "vue-i18n";
import { ArrowDown, ArrowUp, ArrowUpDown } from "lucide-vue-next";
import { Button } from "@/components/ui/button";
import { Select, SelectTrigger, SelectValue, SelectContent, SelectGroup, SelectItem } from "@/components/ui/select";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { Pagination, PaginationContent, PaginationPrevious, PaginationNext } from "@/components/ui/pagination";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { Skeleton } from "@/components/ui/skeleton";
import TokenAmount from "@/components/TokenAmount.vue";
import HelpHint from "@/components/HelpHint.vue";
import AdminMoneyAmounts from "@/components/AdminMoneyAmounts.vue";
import AdminReadNotice from "@/components/AdminReadNotice.vue";
import type { AdminReadValue } from "@/composables/adminStatisticsRead";
import type { AdminStatisticsQuery } from "@/composables/adminStatisticsQuery";
import type { AdminChange } from "@/utils/adminStatisticsPresentation";
import { ADMIN_MONEY_METRICS, adminChangeText, adminQuantity, adminSummaryComparison } from "@/utils/adminStatisticsPresentation";
import type { AdminGrouping, AdminModels, AdminModelRow, AdminOrder, AdminView } from "@/services/types/adminStatistics";
import { formatIntegerString, formatRatioPercent, formatRequestCount } from "@/utils/exactAmounts";

const props=defineProps<{block:AdminReadValue<AdminModels>;query:AdminStatisticsQuery;view:AdminView;disabled?:boolean}>();
const emit=defineEmits<{change:[patch:Partial<Pick<AdminStatisticsQuery,"grouping"|"order"|"direction"|"page">>];retry:[]}>();
const {t,locale}=useI18n();
const groupingOptions:AdminGrouping[]=["PROVIDER","PHYSICAL","LOGICAL"];
const retainedData = shallowRef<AdminModels | null>(props.block.data ?? null);
watch(
  () => [props.block.status, props.block.data] as const,
  ([status, value]) => {
    if (value) retainedData.value = value;
    else if (status === "idle" || status === "failure") retainedData.value = null;
  },
  { immediate: true },
);
const displayData = computed(() => props.block.data ?? retainedData.value);
const loading=computed(()=>["idle","loading","interrupted"].includes(props.block.status));
const reloading = computed(() => loading.value && Boolean(displayData.value));
const count=(value:string)=>formatRequestCount(value,locale.value)!;
const name=(row:AdminModelRow)=>row.name ? (row.group.kind==="PHYSICAL"&&row.provider_name ? `${row.provider_name} / ${row.name}` : row.name) : row.group.id ? `#${row.group.id}` : t(`adminStatistics.groupKinds.${row.group.kind}`);
const rows=computed(()=>{
  const source=displayData.value?.items??[],names=new Map<string,number>();
  for(const row of source)names.set(name(row),(names.get(name(row))??0)+1);
  return source.map(row=>({...row,key:`${row.group.kind}:${row.group.id??""}`,label:name(row)+(row.group.id&&(names.get(name(row))??0)>1?` #${row.group.id}`:""),
    status:row.deleted?"deleted":row.enabled===false?"disabled":null,
    tokens:adminQuantity(row.current.usage.total),changes:row.previous?adminSummaryComparison(row.current,row.previous):null}));
});
const delta=(value?:AdminChange)=>!value||value.kind==="UNAVAILABLE"?null:value.kind==="NEW"?t("adminStatistics.new"):adminChangeText(value);
const rate=(row:AdminModelRow)=>row.current.success_rate?formatRatioPercent(row.current.success_rate.numerator,row.current.success_rate.denominator):t("adminStatistics.noRequests");
const hasNext=computed(()=>Boolean(displayData.value&&BigInt(props.query.page.offset)+BigInt(displayData.value.items.length)<BigInt(displayData.value.total)));
const pageNumber=computed(()=>Math.floor(props.query.page.offset/props.query.page.limit)+1);
// The primitive takes numbers; displayed totals and next-page checks stay exact.
const paginationTotal=computed(()=>{const total=BigInt(displayData.value?.total??"0");return Number(total>BigInt(Number.MAX_SAFE_INTEGER)?BigInt(Number.MAX_SAFE_INTEGER):total);});
function grouping(value:unknown){if(groupingOptions.includes(value as AdminGrouping))emit("change",{grouping:value as AdminGrouping,page:{...props.query.page,offset:0}});}
function sort(order:AdminOrder){emit("change",{order,direction:props.query.order===order&&props.query.direction==="DESC"?"ASC":"DESC",page:{...props.query.page,offset:0}});}
function size(value:unknown){const limit=Number(value);if(limit===20||limit===50||limit===100)emit("change",{page:{limit,offset:0}});}
function page(value:number){const offset=(value-1)*props.query.page.limit;if(Number.isSafeInteger(offset)&&offset>=0)emit("change",{page:{...props.query.page,offset}});}
const range=computed(()=>{const data=displayData.value;if(!data)return "";return t("adminStatistics.modelRange",{from:formatIntegerString(String(data.items.length?props.query.page.offset+1:0),locale.value)!,to:formatIntegerString(String(props.query.page.offset+data.items.length),locale.value)!,total:formatIntegerString(data.total,locale.value)!});});
</script>

<template>
  <section class="min-w-0 space-y-3.5" data-statistics-models>
    <div class="flex flex-wrap items-center justify-between gap-3">
      <div class="flex items-center gap-1.5">
        <h2 class="text-sm font-semibold tracking-tight text-gray-900">{{ t('adminStatistics.models') }}</h2>
        <HelpHint :label="t('adminStatistics.models')" :content="t('adminStatistics.modelHelp')" class="size-4" />
      </div>
      <div class="flex flex-wrap items-center gap-2">
        <ToggleGroup
          type="single"
          variant="outline"
          size="sm"
          :model-value="query.grouping"
          :disabled="disabled"
          :aria-label="t('adminStatistics.grouping')"
          @update:model-value="grouping"
        >
          <ToggleGroupItem
            v-for="kind in groupingOptions"
            :key="kind"
            :value="kind"
            class="h-8 text-xs"
            :aria-label="t(`adminStatistics.groupKinds.${kind}`)"
          >{{ t(`adminStatistics.groupKinds.${kind}`) }}</ToggleGroupItem>
        </ToggleGroup>
        <Select :model-value="String(query.page.limit)" :disabled="disabled" @update:model-value="size">
          <SelectTrigger class="h-8 min-h-0 sm:h-8 sm:min-h-0 w-20 rounded-lg border-gray-200 bg-white text-xs shadow-none" :aria-label="t('adminStatistics.pageSize')">
            <SelectValue />
          </SelectTrigger>
          <SelectContent class="rounded-lg border-gray-200/90 bg-white p-1 shadow-sm">
            <SelectGroup>
              <SelectItem v-for="limit in [20, 50, 100]" :key="limit" :value="String(limit)" class="rounded-md text-xs">{{ limit }}</SelectItem>
            </SelectGroup>
          </SelectContent>
        </Select>
      </div>
    </div>

    <AdminReadNotice v-if="block.status === 'failure'" :issue="block.issue" @retry="emit('retry')" />

    <!-- Initial Table-Shaped Loading Skeleton (Zero-Jump) -->
    <template v-else-if="loading && !displayData">
      <div class="divide-y divide-gray-100 rounded-xl border border-gray-200 bg-white md:hidden">
        <div v-for="index in 3" :key="index" class="space-y-3 px-4 py-3.5">
          <Skeleton class="h-4 w-40" />
          <div class="grid grid-cols-2 gap-3">
            <Skeleton class="h-4 w-20" />
            <Skeleton class="h-4 w-20" />
            <Skeleton class="h-4 w-24" />
            <Skeleton class="h-4 w-24" />
          </div>
        </div>
      </div>

      <div class="hidden overflow-hidden rounded-xl border border-gray-200 bg-white md:block">
        <Table>
          <TableHeader>
            <TableRow class="bg-gray-50/80 hover:bg-gray-50/80">
              <TableHead class="text-xs font-medium text-gray-500">{{ t('adminStatistics.name') }}</TableHead>
              <TableHead class="text-xs font-medium text-gray-500">{{ t('adminStatistics.requests.total') }}</TableHead>
              <TableHead v-if="view === 'REQUEST'" class="text-xs font-medium text-gray-500">{{ t('adminStatistics.successRate') }}</TableHead>
              <TableHead class="text-xs font-medium text-gray-500">{{ t('adminStatistics.tokens.total') }}</TableHead>
              <TableHead v-for="metric in ADMIN_MONEY_METRICS" :key="metric" class="text-xs font-medium text-gray-500">{{ t(`adminStatistics.money.${metric}`) }}</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            <TableRow v-for="index in 4" :key="index" class="hover:bg-transparent">
              <TableCell><Skeleton class="h-4 w-44" /></TableCell>
              <TableCell><Skeleton class="h-4 w-16" /></TableCell>
              <TableCell v-if="view === 'REQUEST'"><Skeleton class="h-4 w-14" /></TableCell>
              <TableCell><Skeleton class="h-4 w-16" /></TableCell>
              <TableCell v-for="metric in ADMIN_MONEY_METRICS" :key="metric"><Skeleton class="h-4 w-20" /></TableCell>
            </TableRow>
          </TableBody>
        </Table>
      </div>
    </template>

    <template v-else-if="displayData">
      <!-- Mobile Sort Chips -->
      <div class="flex flex-wrap items-center gap-1 md:hidden">
        <span class="mr-1 text-xs text-gray-500">{{ t('adminStatistics.sort') }}</span>
        <Button
          v-for="order in (['REQUESTS', 'TOTAL_TOKENS', 'PRICING', 'COST', 'WALLET'] as const)"
          :key="order"
          variant="outline"
          size="sm"
          class="h-7 min-h-0 sm:h-7 sm:min-h-0 gap-1 rounded-md px-2 text-xs shadow-none"
          :class="query.order === order ? 'border-gray-900 bg-gray-900 text-white hover:bg-gray-800 hover:text-white' : 'border-gray-200 bg-white text-gray-600'"
          :disabled="disabled"
          @click="sort(order)"
        >
          <span>{{ t(`adminStatistics.orders.${order}`) }}</span>
          <ArrowUp v-if="query.order === order && query.direction === 'ASC'" class="size-3" aria-hidden="true" />
          <ArrowDown v-else-if="query.order === order" class="size-3" aria-hidden="true" />
        </Button>
      </div>

      <!-- Empty State -->
      <div
        v-if="!rows.length"
        class="rounded-xl border border-gray-200/80 bg-gray-50/50 py-10 text-center text-xs text-gray-500 transition-opacity duration-150"
        :class="reloading && 'opacity-60'"
      >
        {{ t('adminStatistics.noRows') }}
      </div>

      <template v-else>
        <!-- Mobile Card List -->
        <div
          class="divide-y divide-gray-100 overflow-hidden rounded-xl border border-gray-200 bg-white transition-opacity duration-150 md:hidden"
          :class="reloading && 'pointer-events-none opacity-60'"
          data-model-mobile-list
        >
          <article v-for="row in rows" :key="row.key" class="min-w-0 px-4 py-3.5">
            <h3 class="flex min-w-0 flex-wrap items-center gap-2 text-sm font-medium text-gray-900">
              <span class="min-w-0 break-words">{{ row.label }}</span>
              <span
                v-if="row.status"
                class="inline-flex items-center rounded-full px-2 py-0.5 text-[10px] font-medium"
                :class="row.status === 'deleted' ? 'bg-red-50 text-red-700' : 'bg-gray-100 text-gray-600'"
              >{{ t(`adminStatistics.status.${row.status}`) }}</span>
            </h3>
            <dl class="mt-3 grid min-w-0 grid-cols-2 gap-x-4 gap-y-2.5 text-xs">
              <div>
                <dt class="text-[11px] text-gray-500">{{ t('adminStatistics.requests.total') }}</dt>
                <dd class="mt-0.5 font-semibold text-gray-900 tabular-nums">{{ count(row.current.requests.total) }}</dd>
                <dd v-if="delta(row.changes?.requests)" class="mt-0.5 text-[11px] text-gray-500 tabular-nums">{{ delta(row.changes?.requests) }}</dd>
              </div>
              <div v-if="view === 'REQUEST'">
                <dt class="text-[11px] text-gray-500">{{ t('adminStatistics.successRate') }}</dt>
                <dd class="mt-0.5 font-medium text-gray-900 tabular-nums">{{ rate(row) }}</dd>
              </div>
              <div class="min-w-0">
                <dt class="text-[11px] text-gray-500">{{ t('adminStatistics.tokens.total') }}</dt>
                <dd class="mt-0.5 font-semibold text-gray-900 tabular-nums">
                  <TokenAmount v-if="row.tokens.value !== null" :value="row.tokens.value" />
                  <span v-else>{{ t('adminStatistics.unknown') }}</span>
                </dd>
                <dd v-if="delta(row.changes?.tokens)" class="mt-0.5 text-[11px] text-gray-500 tabular-nums">{{ delta(row.changes?.tokens) }}</dd>
              </div>
              <div v-for="metric in ADMIN_MONEY_METRICS" :key="metric" class="min-w-0">
                <dt class="text-[11px] text-gray-500">{{ t(`adminStatistics.money.${metric}`) }}</dt>
                <dd class="mt-0.5 font-medium text-gray-900"><AdminMoneyAmounts :amounts="row.current.money[metric]" per-model /></dd>
                <dd v-if="delta(row.changes?.money[metric].change)" class="mt-0.5 text-[11px] text-gray-500 tabular-nums">{{ delta(row.changes?.money[metric].change) }}</dd>
              </div>
            </dl>
          </article>
        </div>

        <!-- Desktop Framed Table -->
        <div
          class="hidden min-w-0 overflow-hidden rounded-xl border border-gray-200 bg-white transition-opacity duration-150 md:block"
          :class="reloading && 'pointer-events-none opacity-60'"
        >
          <div class="app-scroll-x">
            <Table class="text-sm">
              <TableHeader>
                <TableRow class="bg-gray-50/80 hover:bg-gray-50/80">
                  <TableHead class="text-xs font-medium text-gray-500">{{ t('adminStatistics.name') }}</TableHead>
                  <TableHead :aria-sort="query.order === 'REQUESTS' ? (query.direction === 'ASC' ? 'ascending' : 'descending') : 'none'">
                    <Button
                      variant="ghost"
                      size="sm"
                      class="-ml-2 h-7 min-h-0 sm:h-7 sm:min-h-0 gap-1 px-2 text-xs font-medium"
                      :class="query.order === 'REQUESTS' ? 'text-gray-900' : 'text-gray-500 hover:text-gray-900'"
                      :disabled="disabled"
                      @click="sort('REQUESTS')"
                    >
                      <span>{{ t('adminStatistics.requests.total') }}</span>
                      <ArrowUp v-if="query.order === 'REQUESTS' && query.direction === 'ASC'" class="size-3.5" />
                      <ArrowDown v-else-if="query.order === 'REQUESTS'" class="size-3.5" />
                      <ArrowUpDown v-else class="size-3 text-gray-300" />
                    </Button>
                  </TableHead>
                  <TableHead v-if="view === 'REQUEST'" class="text-xs font-medium text-gray-500">{{ t('adminStatistics.successRate') }}</TableHead>
                  <TableHead :aria-sort="query.order === 'TOTAL_TOKENS' ? (query.direction === 'ASC' ? 'ascending' : 'descending') : 'none'">
                    <Button
                      variant="ghost"
                      size="sm"
                      class="-ml-2 h-7 min-h-0 sm:h-7 sm:min-h-0 gap-1 px-2 text-xs font-medium"
                      :class="query.order === 'TOTAL_TOKENS' ? 'text-gray-900' : 'text-gray-500 hover:text-gray-900'"
                      :disabled="disabled"
                      @click="sort('TOTAL_TOKENS')"
                    >
                      <span>{{ t('adminStatistics.tokens.total') }}</span>
                      <ArrowUp v-if="query.order === 'TOTAL_TOKENS' && query.direction === 'ASC'" class="size-3.5" />
                      <ArrowDown v-else-if="query.order === 'TOTAL_TOKENS'" class="size-3.5" />
                      <ArrowUpDown v-else class="size-3 text-gray-300" />
                    </Button>
                  </TableHead>
                  <TableHead
                    v-for="metric in ADMIN_MONEY_METRICS"
                    :key="metric"
                    :aria-sort="query.order === metric.toUpperCase() ? (query.direction === 'ASC' ? 'ascending' : 'descending') : 'none'"
                  >
                    <Button
                      variant="ghost"
                      size="sm"
                      class="-ml-2 h-7 min-h-0 sm:h-7 sm:min-h-0 gap-1 px-2 text-xs font-medium"
                      :class="query.order === metric.toUpperCase() ? 'text-gray-900' : 'text-gray-500 hover:text-gray-900'"
                      :disabled="disabled"
                      @click="sort(metric.toUpperCase() as AdminOrder)"
                    >
                      <span>{{ t(`adminStatistics.money.${metric}`) }}</span>
                      <ArrowUp v-if="query.order === metric.toUpperCase() && query.direction === 'ASC'" class="size-3.5" />
                      <ArrowDown v-else-if="query.order === metric.toUpperCase()" class="size-3.5" />
                      <ArrowUpDown v-else class="size-3 text-gray-300" />
                    </Button>
                  </TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                <TableRow
                  v-for="row in rows"
                  :key="row.key"
                  class="transition-colors hover:bg-gray-50/60"
                  :data-admin-model="row.key"
                >
                  <TableCell class="max-w-64 align-middle whitespace-normal break-words text-[13px] font-medium text-gray-900">
                    <span>{{ row.label }}</span>
                    <span
                      v-if="row.status"
                      class="ml-2 inline-flex items-center rounded-full px-2 py-0.5 text-[10px] font-medium"
                      :class="row.status === 'deleted' ? 'bg-red-50 text-red-700' : 'bg-gray-100 text-gray-600'"
                    >{{ t(`adminStatistics.status.${row.status}`) }}</span>
                  </TableCell>
                  <TableCell class="align-middle text-[13px] font-medium text-gray-900 tabular-nums">
                    <div>{{ count(row.current.requests.total) }}</div>
                    <span v-if="delta(row.changes?.requests)" class="mt-0.5 block text-[11px] font-normal text-gray-500">{{ delta(row.changes?.requests) }}</span>
                  </TableCell>
                  <TableCell v-if="view === 'REQUEST'" class="align-middle text-[13px] text-gray-700 tabular-nums">
                    {{ rate(row) }}
                  </TableCell>
                  <TableCell class="align-middle text-[13px] font-medium text-gray-900 tabular-nums">
                    <div>
                      <TokenAmount v-if="row.tokens.value !== null" :value="row.tokens.value" />
                      <span v-else>{{ t('adminStatistics.unknown') }}</span>
                    </div>
                    <span v-if="delta(row.changes?.tokens)" class="mt-0.5 block text-[11px] font-normal text-gray-500">{{ delta(row.changes?.tokens) }}</span>
                  </TableCell>
                  <TableCell v-for="metric in ADMIN_MONEY_METRICS" :key="metric" class="min-w-28 align-middle text-[13px] font-medium text-gray-900">
                    <AdminMoneyAmounts :amounts="row.current.money[metric]" per-model />
                    <span v-if="delta(row.changes?.money[metric].change)" class="mt-0.5 block text-[11px] font-normal text-gray-500 tabular-nums">{{ delta(row.changes?.money[metric].change) }}</span>
                  </TableCell>
                </TableRow>
              </TableBody>
            </Table>
          </div>
        </div>
      </template>

      <div class="flex flex-wrap items-center justify-between gap-3 pt-1 text-xs">
        <span class="text-gray-500 tabular-nums">{{ range }}</span>
        <Pagination
          class="mx-0 w-auto"
          :total="paginationTotal"
          :items-per-page="query.page.limit"
          :page="pageNumber"
          @update:page="page"
        >
          <PaginationContent>
            <PaginationPrevious :disabled="disabled || query.page.offset === 0">{{ t('adminStatistics.previousPage') }}</PaginationPrevious>
            <PaginationNext :disabled="disabled || !hasNext">{{ t('adminStatistics.nextPage') }}</PaginationNext>
          </PaginationContent>
        </Pagination>
      </div>
    </template>
  </section>
</template>
