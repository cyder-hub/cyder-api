<template>
  <section class="space-y-4 px-4 py-4 sm:px-6">
    <div v-if="runtimeError" class="flex items-center justify-between gap-3 border-b border-amber-200 pb-3 text-xs text-amber-800">
      <span>{{ runtimeError }}</span>
      <Button variant="ghost" size="sm" @click="$emit('retry-runtime')">{{ t("common.retry") }}</Button>
    </div>
    <div v-else-if="runtimeLoading" class="flex items-center text-xs text-muted-foreground">
      <Loader2 class="mr-2 size-4 animate-spin" />{{ t("recordPage.cost.runtime.loading") }}
    </div>

    <div v-if="loading" class="flex min-h-64 items-center justify-center">
      <Loader2 class="mr-2 size-5 animate-spin text-muted-foreground" />
      <span class="text-sm text-muted-foreground">{{ t("recordPage.cost.loading") }}</span>
    </div>
    <div v-else-if="error" class="flex min-h-64 flex-col items-center justify-center text-center">
      <CircleAlert class="size-7 text-destructive" />
      <p class="mt-3 text-sm font-semibold">{{ t("recordPage.cost.errors.title") }}</p>
      <p class="mt-1 max-w-xl text-xs text-muted-foreground">{{ error }}</p>
      <Button variant="outline" size="sm" class="mt-4" @click="$emit('retry')">{{ t("common.retry") }}</Button>
    </div>

    <template v-else-if="view">
      <RecordMoneySummary :view="view" />
      <p v-if="!view.local && !view.reported" class="py-16 text-center text-sm text-muted-foreground">
        {{ t("recordPage.cost.empty.title") }}
      </p>

      <template v-if="view.local">
        <div class="flex flex-wrap items-center gap-2">
          <Badge variant="outline" :class="costStatusTone(view.local.fact.status)">
            {{ t(`recordPage.cost.status.${view.local.fact.status}`) }}
          </Badge>
          <span v-if="view.local.fact.calculated" class="text-lg font-semibold">
            {{ money(view.local.fact.calculated) }}
          </span>
          <span v-else-if="view.local.fact.known_subtotal" class="text-lg font-semibold">
            {{ money(view.local.fact.known_subtotal) }}
          </span>
          <span v-if="view.local.fact.non_billable_reason" class="text-xs text-muted-foreground">
            {{ view.local.fact.non_billable_reason }}
          </span>
          <span class="ml-auto text-xs text-muted-foreground">{{ timestamp(view.local.created_at) }}</span>
        </div>

        <div v-if="view.local.fact.lines.length" class="overflow-hidden border border-border">
          <Table>
            <TableHeader>
              <TableRow class="bg-muted/50 hover:bg-muted/50">
                <TableHead>{{ t("recordPage.cost.fields.meter") }}</TableHead>
                <TableHead>{{ t("recordPage.cost.fields.usageQuantity") }}</TableHead>
                <TableHead>{{ t("recordPage.cost.fields.unitPrice") }}</TableHead>
                <TableHead>{{ t("recordPage.cost.fields.adjustmentFactor") }}</TableHead>
                <TableHead class="text-right">{{ t("recordPage.cost.fields.lineAmount") }}</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              <TableRow v-for="line in view.local.fact.lines" :key="line.ordinal">
                <TableCell class="font-medium">{{ usageMeterLabel(line.meter, t) }}</TableCell>
                <TableCell class="font-mono text-xs">{{ integer(line.usage_quantity) }}</TableCell>
                <TableCell class="font-mono text-xs">{{ formatPicoAmount(line.quoted_amount_picos, line.currency) || unavailable }}</TableCell>
                <TableCell class="font-mono text-xs">{{ adjustment(line.adjustment_factor_ppm) }}</TableCell>
                <TableCell class="text-right font-mono text-xs font-medium">{{ formatPicoAmount(line.amount_picos, line.currency) || unavailable }}</TableCell>
              </TableRow>
            </TableBody>
          </Table>
        </div>

        <div v-if="view.settlement" class="grid grid-cols-2 gap-4 border-t border-border pt-3 text-xs sm:grid-cols-3">
          <CostField :label="t('recordPage.cost.fields.settlementAccountAmount')" :value="settlementAmount" />
          <CostField :label="t('recordPage.cost.fields.settledAt')" :value="timestamp(view.settlement.created_at)" />
          <CostField :label="t('recordPage.cost.settlement.title')" :value="t(`recordPage.cost.settlement.status.${view.settlement.status}`)" />
          <CostField v-if="view.settlement.failure_reason" :label="t('recordPage.cost.fields.settlementFailure')" :value="view.settlement.failure_reason" />
        </div>

        <div v-if="view.local.fact.issues.length" class="border-t border-amber-200 pt-3">
          <div v-for="issue in view.local.fact.issues" :key="issue.ordinal" class="py-1 text-xs text-amber-800">
            <span class="font-medium">{{ issue.code }}</span>
            <span v-if="issue.meter"> · {{ usageMeterLabel(issue.meter, t) }}</span>
            <span v-if="issue.safe_message"> · {{ issue.safe_message }}</span>
          </div>
        </div>
      </template>

      <div v-if="view.reported" class="border-t border-border pt-3">
        <div class="flex flex-wrap items-center gap-2 text-xs">
          <span class="font-medium">{{ t("recordPage.cost.reported.title") }}</span>
          <Badge variant="outline">{{ t(`recordPage.cost.reportedState.${view.reported.state}`) }}</Badge>
          <span v-if="view.reported.amount_picos != null" class="font-mono font-medium">{{ reportedAmount }}</span>
          <span v-if="view.reported.error_code" class="text-destructive">{{ view.reported.error_code }}</span>
          <span class="ml-auto text-muted-foreground">{{ timestamp(view.reported.observed_at) }}</span>
        </div>
      </div>
    </template>
  </section>
</template>

<script setup lang="ts">
import { computed, defineComponent, h } from "vue";
import { useI18n } from "vue-i18n";
import { CircleAlert, Loader2 } from "lucide-vue-next";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import type { CostFactView, MoneyPicos, RequestEvidenceRuntime } from "@/services/types";
import { usageMeterLabel } from "@/utils/usageMeter";
import { costStatusTone, formatCostInteger, formatCostUtc, formatPicoAmount } from "../composables/costPresentation";
import RecordMoneySummary from "./RecordMoneySummary.vue";

const props = defineProps<{
  loading: boolean;
  error: string | null;
  view: CostFactView | null;
  runtimeLoading: boolean;
  runtimeError: string | null;
  runtime: RequestEvidenceRuntime | null;
}>();
defineEmits<{ retry: []; "retry-runtime": [] }>();
const { t } = useI18n();
const unavailable = computed(() => t("common.notAvailable"));
const integer = (value: number | null | undefined) => formatCostInteger(value) ?? unavailable.value;
const timestamp = (value: number | null | undefined) => formatCostUtc(value) ?? unavailable.value;
const money = (value: MoneyPicos) => formatPicoAmount(value.amount_picos, value.currency) ?? unavailable.value;
const adjustment = (ppm: number) => `${(ppm / 10_000).toLocaleString(undefined, { maximumFractionDigits: 4 })}%`;
const reportedAmount = computed(() => {
  const reported = props.view?.reported;
  return reported?.amount_picos == null
    ? unavailable.value
    : formatPicoAmount(reported.amount_picos, reported.currency_code) ?? unavailable.value;
});
const settlementAmount = computed(() => {
  const settlement = props.view?.settlement;
  return settlement?.converted_amount_picos == null
    ? unavailable.value
    : formatPicoAmount(settlement.converted_amount_picos, settlement.account_currency) ?? unavailable.value;
});

const CostField = defineComponent({
  props: { label: { type: String, required: true }, value: { type: String, required: true } },
  setup(fieldProps) {
    return () => h("div", { class: "min-w-0" }, [
      h("dt", { class: "text-muted-foreground" }, fieldProps.label),
      h("dd", { class: "mt-1 break-words font-mono text-foreground" }, fieldProps.value),
    ]);
  },
});
</script>
