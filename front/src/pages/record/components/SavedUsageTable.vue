<script setup lang="ts">
import TokenAmount from "@/components/TokenAmount.vue";
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Badge } from "@/components/ui/badge";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { Pagination, PaginationContent, PaginationEllipsis, PaginationItem, PaginationNext, PaginationPrevious } from "@/components/ui/pagination";
import type { SavedOwnerBilling, SavedRequestCharge } from "@/services/types/recordBilling";
import { formatIntegerString, formatPicoAmountString } from "@/utils/exactAmounts";
import { savedUsageRows, type SavedUsageRow } from "../composables/recordUsageCost";
const props = withDefaults(defineProps<{ owner: SavedOwnerBilling; requestCharge?: SavedRequestCharge | null; currency?: string | null; showPrices?: boolean }>(), { showPrices: true, requestCharge: null, currency: null });
const { t, locale, te } = useI18n();
const rows = computed(() => savedUsageRows(props.owner, props.requestCharge));
const page = ref(1);
const visibleRows = computed(() => rows.value.slice((page.value - 1) * 50, page.value * 50));
watch(() => props.owner, () => { page.value = 1; });
const price = (value: string) => props.currency ? formatPicoAmountString(value, props.currency) : t("common.notAvailable");
const label = (value: string) => te(`recordPage.diagnostics.enum.${value}`) ? t(`recordPage.diagnostics.enum.${value}`) : t("recordMoneyLabels.unknownReason");
function unit(row: SavedUsageRow) {
  return t(row.measure === "TOKEN" ? "rateCard.perTokens" : row.measure === "IMAGE" ? "rateCard.perImages" : "rateCard.perRequest", { quantity: row.measure === "TOKEN" ? "1,000,000" : "1" });
}
</script>

<template>
  <div data-saved-usage>
    <p v-if="!rows.length" class="py-3 text-sm text-muted-foreground">{{ t("selfRecords.noEvidence") }}</p>
    <Table v-else scroll class="text-xs">
      <TableHeader><TableRow><TableHead>{{ t("recordUsageLabels.usageItem") }}</TableHead><TableHead>{{ t("recordMoneyLabels.quantity") }}</TableHead><TableHead v-if="showPrices">{{ t("priceSimulation.unit") }}</TableHead><TableHead v-if="showPrices">{{ t("priceSimulation.amount") }}</TableHead></TableRow></TableHeader>
      <TableBody><TableRow v-for="row in visibleRows" :key="row.key" class="align-top">
        <TableCell class="min-w-44 whitespace-normal">
          <p>{{ t(`recordUsageLabels.usageName.${row.labelKey}`) }} <Badge v-if="row.detail" variant="outline">{{ t("recordMoneyLabels.detailUsage") }}</Badge></p>
          <template v-if="row.image">
            <Badge variant="outline">{{ t(`recordMoneyLabels.imageClasses.${row.image.result_class}`) }}</Badge>
            <p v-if="row.image.spec?.dimensions" class="mt-1 font-mono">{{ row.image.spec.dimensions.width }} × {{ row.image.spec.dimensions.height }}</p>
            <p v-if="row.image.spec?.resolution" class="mt-1">{{ t("rateCard.resolutionTier") }}: {{ row.image.spec.resolution.value }}</p>
            <p v-if="row.image.spec?.quality" class="mt-1">{{ t("rateCard.quality") }}: {{ row.image.spec.quality.value }}</p>
            <p class="mt-1 text-muted-foreground">{{ t(row.image.downstream_materialized ? 'recordMoneyLabels.materialized' : 'recordMoneyLabels.notMaterialized') }}</p>
          </template>
          <Popover v-if="row.issues.length"><PopoverTrigger as-child><Button variant="ghost" size="sm" class="mt-1 h-auto px-0 py-1 text-xs">{{ t('recordMoneyLabels.priceIssues') }}</Button></PopoverTrigger><PopoverContent class="text-xs"><ul class="flex flex-col gap-1"><li v-for="(issue, index) in row.issues" :key="index">{{ t(`recordMoneyLabels.issues.${issue.code}`) }}</li></ul></PopoverContent></Popover>
          <p v-if="row.unknownReason" class="mt-1 text-muted-foreground">{{ label(row.unknownReason) }}</p>
        </TableCell>
        <TableCell class="font-mono"><TokenAmount v-if="row.measure === 'TOKEN'" :value="row.quantity" /><span v-else>{{ row.quantity === null ? t("recordMoneyLabels.unknownQuantity") : formatIntegerString(row.quantity, locale) }}</span></TableCell>
        <TableCell v-if="showPrices" class="whitespace-nowrap font-mono"><template v-if="row.price">{{ price(row.price.unit_amount_picos) }} · {{ unit(row) }}</template><span v-else>{{ t("recordMoneyLabels.noSavedPrice") }}</span></TableCell>
        <TableCell v-if="showPrices" class="whitespace-nowrap font-mono">{{ row.price ? price(row.price.amount_picos) : t("recordMoneyLabels.noSavedPrice") }}</TableCell>
      </TableRow></TableBody>
    </Table>
    <Pagination v-if="rows.length > 50" v-slot="{ page: current }" v-model:page="page" class="mt-3" :total="rows.length" :items-per-page="50" :sibling-count="1"><PaginationContent v-slot="{ items }"><PaginationPrevious /><template v-for="(item, index) in items" :key="index"><PaginationItem v-if="item.type === 'page'" :value="item.value" :is-active="item.value === current">{{ item.value }}</PaginationItem><PaginationEllipsis v-else :index="index" /></template><PaginationNext /></PaginationContent></Pagination>
  </div>
</template>
