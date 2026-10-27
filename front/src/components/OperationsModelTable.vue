<script setup lang="ts">
import { useI18n } from "vue-i18n";
import { Button } from "@/components/ui/button";
import { Select, SelectTrigger, SelectValue, SelectContent, SelectGroup, SelectItem } from "@/components/ui/select";
import HelpHint from "@/components/HelpHint.vue";
import TokenAmount from "@/components/TokenAmount.vue";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { Pagination, PaginationContent, PaginationPrevious, PaginationNext } from "@/components/ui/pagination";
import { RouteName } from "@/router/route-names";
import type { OperationsStatisticsPage, OperationsOrder } from "@/services/types/operationsStatistics";
import { formatRequestCount, formatPicoAmountString } from "@/utils/exactAmounts";
import { selectedMoney, modelRowIdentity } from "@/utils/statisticsPresentation";
import { recordDrilldownQuery } from "@/utils/operationsStatisticsPresentation";

const props=defineProps<{page:OperationsStatisticsPage;disabled?:boolean;home?:boolean}>();
const emit=defineEmits<{ order:[OperationsOrder]; page:[{limit:number;offset:number}] }>();
const {t,locale}=useI18n();
const unavailable=()=>props.home ? "/" : t('homeStats.noValidData');
const integer=(value:number|string)=>formatRequestCount(String(value),locale.value) ?? unavailable();
const recordQuery=(group?:OperationsStatisticsPage['models']['items'][number]['group'])=>Object.fromEntries(recordDrilldownQuery(props.page,group));
function setOrder(value:unknown) {if(value==='REQUESTS'||value==='OUTPUT_TOKENS'||value==='MONEY') emit('order',value);}
</script>

<template>
  <section class="min-w-0 border-b border-border pb-5" data-statistics-models>
    <div class="flex flex-wrap items-center justify-between gap-3">
      <h2 class="flex items-center gap-1 text-sm font-semibold">{{ t('usageStatistics.modelsOrdered',{order:t(`usageStatistics.orders.${page.models.order}`)}) }}<HelpHint :label="t('homeStats.models')" :content="t('operationsStatistics.sharedModelPage') + (page.view === 'COMPONENT' ? ` · ${t('operationsStatistics.requestOverlap')}` : '')" /></h2>
      <label class="flex items-center gap-2 text-xs"><span>{{ t('operationsStatistics.order') }}</span><Select :model-value="page.models.order" :disabled="disabled" @update:model-value="setOrder($event)"><SelectTrigger :aria-label="t('operationsStatistics.order')"><SelectValue /></SelectTrigger><SelectContent><SelectGroup><SelectItem v-for="order in (['REQUESTS','OUTPUT_TOKENS','MONEY'] as const)" :key="order" :value="order">{{ t(`usageStatistics.orders.${order}`) }}</SelectItem></SelectGroup></SelectContent></Select></label>
    </div>

    <div class="mt-3 grid gap-3 md:hidden" data-model-mobile-list>
      <article v-for="row in page.models.items" :key="modelRowIdentity(row)" class="min-w-0 border-t border-border pt-3">
        <h3 class="break-words text-sm font-medium">{{ row.name ?? (row.group.id ? `#${row.group.id}` : t(`usageStatistics.groupKinds.${row.group.kind}`)) }}</h3>
        <dl class="mt-2 grid grid-cols-2 gap-2 text-xs">
          <div><dt class="text-muted-foreground">{{ t(page.view==='COMPONENT'?'operationsStatistics.involvedRequests':'homeStats.requests') }}</dt><dd class="mt-1 tabular-nums">{{ integer(row.current.requests.total) }}</dd></div>
          <div><dt class="text-muted-foreground">{{ t('homeStats.output') }}</dt><dd class="mt-1 tabular-nums"><TokenAmount :value="(page.view === 'REQUEST' || page.include_usage_details) && BigInt(row.current.usage.output_tokens.known_samples) > 0n ? row.current.usage.output_tokens.known_sum : null" :partial="BigInt(row.current.usage.output_tokens.unknown_samples) > 0n" /></dd></div>
          <div class="col-span-2"><dt class="text-muted-foreground">{{ t('homeStats.knownUsd') }}</dt><dd class="mt-1 break-all tabular-nums">{{ formatPicoAmountString(selectedMoney(row.current,page.metric).known_usd_picos,'USD') ?? 'USD 0' }}<span v-if="!selectedMoney(row.current,page.metric).complete"> · {{ t('homeStats.partial') }}</span></dd></div>
        </dl>
        <Button as-child class="mt-3" variant="outline" size="sm"><RouterLink :to="{name:RouteName.Record,query:recordQuery(row.group)}">{{ t('operationsStatistics.recordsAndCost') }}</RouterLink></Button>
      </article>
      <p v-if="!page.models.items.length" class="py-4 text-center text-xs text-muted-foreground">{{ unavailable() }}</p>
    </div>
    <div class="mt-3 hidden min-w-0 md:block">
      <Table>
        <TableHeader><TableRow><TableHead>{{ t('homeStats.models') }}</TableHead><TableHead class="text-right">{{ t(page.view==='COMPONENT'?'operationsStatistics.involvedRequests':'homeStats.requests') }}</TableHead><TableHead class="text-right">{{ t('homeStats.output') }}</TableHead><TableHead class="text-right">{{ t('homeStats.knownUsd') }}</TableHead><TableHead>{{ t('operationsStatistics.drilldown') }}</TableHead></TableRow></TableHeader>
        <TableBody>
          <TableRow v-for="row in page.models.items" :key="modelRowIdentity(row)">
            <TableCell class="max-w-60 whitespace-normal break-words">{{ row.name ?? (row.group.id ? `#${row.group.id}` : t(`usageStatistics.groupKinds.${row.group.kind}`)) }}<span class="sr-only">{{ t(`usageStatistics.groupKinds.${row.group.kind}`) }}</span></TableCell>
            <TableCell class="text-right tabular-nums">{{ integer(row.current.requests.total) }}</TableCell>
            <TableCell class="text-right tabular-nums"><TokenAmount :value="(page.view === 'REQUEST' || page.include_usage_details) && BigInt(row.current.usage.output_tokens.known_samples) > 0n ? row.current.usage.output_tokens.known_sum : null" :partial="BigInt(row.current.usage.output_tokens.unknown_samples) > 0n" /></TableCell>
            <TableCell class="text-right tabular-nums">{{ formatPicoAmountString(selectedMoney(row.current,page.metric).known_usd_picos,'USD') ?? 'USD 0' }}<span v-if="!selectedMoney(row.current,page.metric).complete" class="block text-xs text-muted-foreground">{{ t('homeStats.partial') }}</span></TableCell>
            <TableCell><Button as-child variant="outline" size="sm"><RouterLink :to="{name:RouteName.Record,query:recordQuery(row.group)}">{{ t('operationsStatistics.recordsAndCost') }}</RouterLink></Button></TableCell>
          </TableRow>
          <TableRow v-if="!page.models.items.length"><TableCell :colspan="5" class="py-6 text-center text-muted-foreground">{{ unavailable() }}</TableCell></TableRow>
        </TableBody>
      </Table>
    </div>
    <div class="mt-3 flex flex-wrap items-center justify-between gap-3 text-xs">
      <span class="text-muted-foreground">{{ t('operationsStatistics.modelPage',{from:page.models.items.length?page.models.offset+1:0,to:page.models.offset+page.models.items.length,total:page.models.total}) }}</span>
      <div class="flex flex-wrap items-center gap-2">
        <Button as-child variant="ghost" size="sm"><RouterLink :to="{name:RouteName.Record,query:recordQuery()}">{{ t('operationsStatistics.allMatchingRecords') }}</RouterLink></Button>
        <Pagination :total="page.models.total" :items-per-page="page.models.limit" :page="Math.floor(page.models.offset/page.models.limit)+1" @update:page="value=>emit('page',{limit:page.models.limit,offset:(value-1)*page.models.limit})">
          <PaginationContent><PaginationPrevious :disabled="disabled || page.models.offset===0">{{ t('operationsStatistics.previousPage') }}</PaginationPrevious><PaginationNext :disabled="disabled || page.models.offset+page.models.items.length>=page.models.total">{{ t('operationsStatistics.nextPage') }}</PaginationNext></PaginationContent>
        </Pagination>
      </div>
    </div>
  </section>
</template>
