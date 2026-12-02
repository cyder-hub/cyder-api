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
  return t(row.measure === "IMAGE" ? "rateCard.perImages" : "rateCard.perRequest", { quantity: "1" });
}
</script>

<template>
  <div data-saved-usage>
    <p v-if="!rows.length" class="rounded-md bg-gray-50/70 px-3 py-2.5 text-xs text-gray-500">{{ t("selfRecords.noEvidence") }}</p>
    <div v-else class="overflow-hidden rounded-lg border border-gray-200/80">
      <Table scroll class="text-xs">
        <TableHeader>
          <TableRow class="bg-gray-50/80 hover:bg-gray-50/80">
            <TableHead class="h-8 text-[11px] font-medium text-gray-500">{{ t("recordUsageLabels.usageItem") }}</TableHead>
            <TableHead class="h-8 text-[11px] font-medium text-gray-500">{{ t("recordMoneyLabels.quantity") }}</TableHead>
            <TableHead v-if="showPrices" class="h-8 text-[11px] font-medium text-gray-500">{{ t("priceSimulation.unit") }}</TableHead>
            <TableHead v-if="showPrices" class="h-8 text-right text-[11px] font-medium text-gray-500">{{ t("priceSimulation.amount") }}</TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          <TableRow v-for="row in visibleRows" :key="row.key" class="border-gray-100 align-top hover:bg-gray-50/50">
            <TableCell class="min-w-44 whitespace-normal py-2 text-gray-800">
              <p class="font-medium">{{ t(`recordUsageLabels.usageName.${row.labelKey}`) }} <Badge v-if="row.detail" variant="outline" class="ml-1 text-[10px]">{{ t("recordMoneyLabels.detailUsage") }}</Badge></p>
              <template v-if="row.image">
                <Badge variant="outline" class="mt-1 text-[10px]">{{ t(`recordMoneyLabels.imageClasses.${row.image.result_class}`) }}</Badge>
                <p v-if="row.image.spec?.dimensions" class="mt-1 font-mono text-gray-600">{{ row.image.spec.dimensions.width }} × {{ row.image.spec.dimensions.height }}</p>
                <p v-if="row.image.spec?.resolution" class="mt-1 text-gray-600">{{ t("rateCard.resolutionTier") }}: {{ row.image.spec.resolution.value }}</p>
                <p v-if="row.image.spec?.quality" class="mt-1 text-gray-600">{{ t("rateCard.quality") }}: {{ row.image.spec.quality.value }}</p>
                <p class="mt-1 text-gray-500">{{ t(row.image.downstream_materialized ? 'recordMoneyLabels.materialized' : 'recordMoneyLabels.notMaterialized') }}</p>
              </template>
              <Popover v-if="row.issues.length">
                <PopoverTrigger as-child>
                  <Button variant="ghost" size="sm" class="mt-1 h-auto px-0 py-0.5 text-[11px] text-amber-700 hover:bg-transparent hover:text-amber-800">{{ t('recordMoneyLabels.priceIssues') }}</Button>
                </PopoverTrigger>
                <PopoverContent class="rounded-lg border-gray-200 bg-white text-xs shadow-sm">
                  <ul class="flex flex-col gap-1"><li v-for="(issue, index) in row.issues" :key="index">{{ t(`recordMoneyLabels.issues.${issue.code}`) }}</li></ul>
                </PopoverContent>
              </Popover>
              <p v-if="row.unknownReason" class="mt-1 text-gray-500">{{ label(row.unknownReason) }}</p>
            </TableCell>
            <TableCell class="py-2 font-mono text-gray-900 tabular-nums">
              <TokenAmount v-if="row.measure === 'TOKEN'" :value="row.quantity" />
              <span v-else>{{ row.quantity === null ? t("recordMoneyLabels.unknownQuantity") : formatIntegerString(row.quantity, locale) }}</span>
            </TableCell>
            <TableCell v-if="showPrices" class="whitespace-nowrap py-2 font-mono text-gray-600 tabular-nums">
              <template v-if="row.price">
                {{ price(row.price.unit_amount_picos) }}<template v-if="row.measure !== 'TOKEN'"> · {{ unit(row) }}</template>
              </template>
              <span v-else class="text-gray-400">{{ t("recordMoneyLabels.noSavedPrice") }}</span>
            </TableCell>
            <TableCell v-if="showPrices" class="whitespace-nowrap py-2 text-right font-mono font-medium text-gray-900 tabular-nums">
              {{ row.price ? price(row.price.amount_picos) : t("recordMoneyLabels.noSavedPrice") }}
            </TableCell>
          </TableRow>
        </TableBody>
      </Table>
    </div>
    <Pagination v-if="rows.length > 50" v-slot="{ page: current }" v-model:page="page" class="mt-3" :total="rows.length" :items-per-page="50" :sibling-count="1"><PaginationContent v-slot="{ items }"><PaginationPrevious /><template v-for="(item, index) in items" :key="index"><PaginationItem v-if="item.type === 'page'" :value="item.value" :is-active="item.value === current">{{ item.value }}</PaginationItem><PaginationEllipsis v-else :index="index" /></template><PaginationNext /></PaginationContent></Pagination>
  </div>
</template>
