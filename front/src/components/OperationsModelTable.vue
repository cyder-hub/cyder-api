<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import { ArrowDown, ArrowUp } from "lucide-vue-next";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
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
const count=(value:string)=>formatRequestCount(value,locale.value)!;
const name=(row:AdminModelRow)=>row.name ? (row.group.kind==="PHYSICAL"&&row.provider_name ? `${row.provider_name} / ${row.name}` : row.name) : row.group.id ? `#${row.group.id}` : t(`adminStatistics.groupKinds.${row.group.kind}`);
const rows=computed(()=>{
  const source=props.block.data?.items??[],names=new Map<string,number>();
  for(const row of source)names.set(name(row),(names.get(name(row))??0)+1);
  return source.map(row=>({...row,key:`${row.group.kind}:${row.group.id??""}`,label:name(row)+(row.group.id&&(names.get(name(row))??0)>1?` #${row.group.id}`:""),
    status:row.deleted?"deleted":row.enabled===false?"disabled":null,
    tokens:adminQuantity(row.current.usage.total),changes:row.previous?adminSummaryComparison(row.current,row.previous):null}));
});
const delta=(value?:AdminChange)=>!value||value.kind==="UNAVAILABLE"?null:value.kind==="NEW"?t("adminStatistics.new"):adminChangeText(value);
const rate=(row:AdminModelRow)=>row.current.success_rate?formatRatioPercent(row.current.success_rate.numerator,row.current.success_rate.denominator):t("adminStatistics.noRequests");
const loading=computed(()=>["idle","loading","interrupted"].includes(props.block.status));
const hasNext=computed(()=>Boolean(props.block.data&&BigInt(props.query.page.offset)+BigInt(props.block.data.items.length)<BigInt(props.block.data.total)));
const pageNumber=computed(()=>Math.floor(props.query.page.offset/props.query.page.limit)+1);
// The primitive takes numbers; displayed totals and next-page checks stay exact.
const paginationTotal=computed(()=>{const total=BigInt(props.block.data?.total??"0");return Number(total>BigInt(Number.MAX_SAFE_INTEGER)?BigInt(Number.MAX_SAFE_INTEGER):total);});
function grouping(value:unknown){if(groupingOptions.includes(value as AdminGrouping))emit("change",{grouping:value as AdminGrouping,page:{...props.query.page,offset:0}});}
function sort(order:AdminOrder){emit("change",{order,direction:props.query.order===order&&props.query.direction==="DESC"?"ASC":"DESC",page:{...props.query.page,offset:0}});}
function size(value:unknown){const limit=Number(value);if(limit===20||limit===50||limit===100)emit("change",{page:{limit,offset:0}});}
function page(value:number){const offset=(value-1)*props.query.page.limit;if(Number.isSafeInteger(offset)&&offset>=0)emit("change",{page:{...props.query.page,offset}});}
const range=computed(()=>{const data=props.block.data;if(!data)return "";return t("adminStatistics.modelRange",{from:formatIntegerString(String(data.items.length?props.query.page.offset+1:0),locale.value)!,to:formatIntegerString(String(props.query.page.offset+data.items.length),locale.value)!,total:formatIntegerString(data.total,locale.value)!});});
</script>
<template>
  <section class="min-w-0" data-statistics-models>
    <div class="flex flex-wrap items-center justify-between gap-3">
      <div class="flex items-center gap-1.5"><h2 class="text-base font-semibold">{{t('adminStatistics.models')}}</h2><HelpHint :label="t('adminStatistics.models')" :content="t('adminStatistics.modelHelp')" /></div>
      <div class="flex flex-wrap items-center gap-3">
        <ToggleGroup type="single" variant="outline" :model-value="query.grouping" :disabled="disabled" :aria-label="t('adminStatistics.grouping')" @update:model-value="grouping"><ToggleGroupItem v-for="kind in groupingOptions" :key="kind" :value="kind" :aria-label="t(`adminStatistics.groupKinds.${kind}`)">{{t(`adminStatistics.groupKinds.${kind}`)}}</ToggleGroupItem></ToggleGroup>
        <Select :model-value="String(query.page.limit)" :disabled="disabled" @update:model-value="size"><SelectTrigger class="w-24" :aria-label="t('adminStatistics.pageSize')"><SelectValue /></SelectTrigger><SelectContent><SelectGroup><SelectItem v-for="limit in [20,50,100]" :key="limit" :value="String(limit)">{{limit}}</SelectItem></SelectGroup></SelectContent></Select>
      </div>
    </div>
    <AdminReadNotice v-if="block.status==='failure'" :issue="block.issue" @retry="emit('retry')" />
    <div v-if="loading" class="mt-4 grid gap-3"><Skeleton v-for="index in 3" :key="index" class="h-10 w-full" /></div>
    <template v-else-if="block.data">
      <div class="mt-3 flex flex-wrap items-center gap-1 md:hidden">
        <span class="mr-1 text-xs text-muted-foreground">{{t('adminStatistics.sort')}}</span>
        <Button v-for="order in (['REQUESTS','TOTAL_TOKENS','PRICING','COST','WALLET'] as const)" :key="order" variant="ghost" size="sm" :disabled="disabled" @click="sort(order)">{{t(`adminStatistics.orders.${order}`)}}<ArrowUp v-if="query.order===order&&query.direction==='ASC'" aria-hidden="true" /><ArrowDown v-else-if="query.order===order" aria-hidden="true" /></Button>
      </div>
      <div class="mt-3 grid min-w-0 gap-4 md:hidden" data-model-mobile-list>
        <article v-for="row in rows" :key="row.key" class="min-w-0 border-t border-border pt-3">
          <h3 class="flex min-w-0 flex-wrap items-center gap-2 text-sm font-medium"><span class="min-w-0 break-words">{{row.label}}</span><Badge v-if="row.status" variant="secondary">{{t(`adminStatistics.status.${row.status}`)}}</Badge></h3>
          <dl class="mt-3 grid min-w-0 grid-cols-2 gap-x-4 gap-y-3 text-xs">
            <div><dt class="text-muted-foreground">{{t('adminStatistics.requests.total')}}</dt><dd class="mt-1 tabular-nums">{{count(row.current.requests.total)}}</dd><dd v-if="delta(row.changes?.requests)" class="text-muted-foreground">{{delta(row.changes?.requests)}}</dd></div>
            <div v-if="view==='REQUEST'"><dt class="text-muted-foreground">{{t('adminStatistics.successRate')}}</dt><dd class="mt-1 tabular-nums">{{rate(row)}}</dd></div>
            <div class="min-w-0"><dt class="text-muted-foreground">{{t('adminStatistics.tokens.total')}}</dt><dd class="mt-1 tabular-nums"><TokenAmount v-if="row.tokens.value!==null" :value="row.tokens.value" /><span v-else>{{t('adminStatistics.unknown')}}</span></dd><dd v-if="delta(row.changes?.tokens)" class="text-muted-foreground">{{delta(row.changes?.tokens)}}</dd></div>
            <div v-for="metric in ADMIN_MONEY_METRICS" :key="metric" class="min-w-0"><dt class="text-muted-foreground">{{t(`adminStatistics.money.${metric}`)}}</dt><dd class="mt-1"><AdminMoneyAmounts :amounts="row.current.money[metric]" per-model /></dd><dd v-if="delta(row.changes?.money[metric].change)" class="mt-1 text-muted-foreground">{{delta(row.changes?.money[metric].change)}}</dd></div>
          </dl>
        </article>
      </div>
      <div class="mt-4 hidden min-w-0 md:block app-scroll-x">
        <Table><TableHeader><TableRow>
          <TableHead>{{t('adminStatistics.name')}}</TableHead>
          <TableHead :aria-sort="query.order==='REQUESTS'?(query.direction==='ASC'?'ascending':'descending'):'none'"><Button variant="ghost" size="sm" :disabled="disabled" @click="sort('REQUESTS')">{{t('adminStatistics.requests.total')}}<ArrowUp v-if="query.order==='REQUESTS'&&query.direction==='ASC'" /><ArrowDown v-else-if="query.order==='REQUESTS'" /></Button></TableHead>
          <TableHead v-if="view==='REQUEST'">{{t('adminStatistics.successRate')}}</TableHead>
          <TableHead :aria-sort="query.order==='TOTAL_TOKENS'?(query.direction==='ASC'?'ascending':'descending'):'none'"><Button variant="ghost" size="sm" :disabled="disabled" @click="sort('TOTAL_TOKENS')">{{t('adminStatistics.tokens.total')}}<ArrowUp v-if="query.order==='TOTAL_TOKENS'&&query.direction==='ASC'" /><ArrowDown v-else-if="query.order==='TOTAL_TOKENS'" /></Button></TableHead>
          <TableHead v-for="metric in ADMIN_MONEY_METRICS" :key="metric" :aria-sort="query.order===metric.toUpperCase()?(query.direction==='ASC'?'ascending':'descending'):'none'"><Button variant="ghost" size="sm" :disabled="disabled" @click="sort(metric.toUpperCase() as AdminOrder)">{{t(`adminStatistics.money.${metric}`)}}<ArrowUp v-if="query.order===metric.toUpperCase()&&query.direction==='ASC'" /><ArrowDown v-else-if="query.order===metric.toUpperCase()" /></Button></TableHead>
        </TableRow></TableHeader>
          <TableBody><TableRow v-for="row in rows" :key="row.key" :data-admin-model="row.key">
            <TableCell class="max-w-64 whitespace-normal break-words"><span>{{row.label}}</span><Badge v-if="row.status" class="ml-2" variant="secondary">{{t(`adminStatistics.status.${row.status}`)}}</Badge></TableCell>
            <TableCell class="tabular-nums">{{count(row.current.requests.total)}}<span v-if="delta(row.changes?.requests)" class="mt-1 block text-xs text-muted-foreground">{{delta(row.changes?.requests)}}</span></TableCell>
            <TableCell v-if="view==='REQUEST'" class="tabular-nums">{{rate(row)}}</TableCell>
            <TableCell class="tabular-nums"><TokenAmount v-if="row.tokens.value!==null" :value="row.tokens.value" /><span v-else>{{t('adminStatistics.unknown')}}</span><span v-if="delta(row.changes?.tokens)" class="mt-1 block text-xs text-muted-foreground">{{delta(row.changes?.tokens)}}</span></TableCell>
            <TableCell v-for="metric in ADMIN_MONEY_METRICS" :key="metric" class="min-w-28"><AdminMoneyAmounts :amounts="row.current.money[metric]" per-model /><span v-if="delta(row.changes?.money[metric].change)" class="mt-1 block text-xs text-muted-foreground">{{delta(row.changes?.money[metric].change)}}</span></TableCell>
          </TableRow></TableBody>
        </Table>
      </div>
      <p v-if="!rows.length" class="py-6 text-sm text-muted-foreground">{{t('adminStatistics.noRows')}}</p>
      <div class="mt-4 flex flex-wrap items-center justify-between gap-3 text-xs"><span class="text-muted-foreground">{{range}}</span>
        <Pagination :total="paginationTotal" :items-per-page="query.page.limit" :page="pageNumber" @update:page="page"><PaginationContent><PaginationPrevious :disabled="disabled||query.page.offset===0">{{t('adminStatistics.previousPage')}}</PaginationPrevious><PaginationNext :disabled="disabled||!hasNext">{{t('adminStatistics.nextPage')}}</PaginationNext></PaginationContent></Pagination>
      </div>
    </template>
  </section>
</template>
