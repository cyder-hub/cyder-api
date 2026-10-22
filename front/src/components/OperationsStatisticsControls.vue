<script setup lang="ts">
import { Checkbox } from "@/components/ui/checkbox";
import { useI18n } from "vue-i18n";
import { Field, FieldGroup, FieldLabel, FieldDescription } from "@/components/ui/field";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import type { OperationsView, OperationsGrouping } from "@/services/types/operationsStatistics";
import type { StatisticsMoneyMetric } from "@/services/types/statistics";

defineProps<{ view: OperationsView; grouping: OperationsGrouping; metric: StatisticsMoneyMetric; home?: boolean; usageDetails?: boolean; disabled?: boolean }>();
const emit = defineEmits<{ view:[OperationsView]; grouping:[OperationsGrouping]; metric:[StatisticsMoneyMetric]; usageDetails:[boolean] }>();
const { t } = useI18n();
</script>

<template>
  <FieldGroup class="grid gap-4 sm:grid-cols-2 xl:grid-cols-3" data-statistics-controls>
    <Field>
      <FieldLabel>{{ t('operationsStatistics.view') }}</FieldLabel>
      <ToggleGroup type="single" variant="outline" class="max-w-full flex-wrap" :spacing="2" :disabled="disabled" :model-value="view" :aria-label="t('operationsStatistics.view')" @update:model-value="value => { if (value === 'REQUEST' || value === 'COMPONENT') emit('view', value) }">
        <ToggleGroupItem value="REQUEST">{{ t('operationsStatistics.views.REQUEST') }}</ToggleGroupItem>
        <ToggleGroupItem value="COMPONENT">{{ t('operationsStatistics.views.COMPONENT') }}</ToggleGroupItem>
      </ToggleGroup>
      <FieldDescription>{{ t(view === 'COMPONENT' ? 'operationsStatistics.componentScope' : 'operationsStatistics.requestScope') }}</FieldDescription>
    </Field>
    <Field>
      <FieldLabel>{{ t('operationsStatistics.grouping') }}</FieldLabel>
      <ToggleGroup type="single" variant="outline" class="max-w-full flex-wrap" :spacing="2" :disabled="disabled" :model-value="grouping" :aria-label="t('operationsStatistics.grouping')" @update:model-value="value => { if (value === 'PHYSICAL' || value === 'LOGICAL') emit('grouping', value) }">
        <ToggleGroupItem value="PHYSICAL">{{ t('operationsStatistics.groupings.PHYSICAL') }}</ToggleGroupItem>
        <ToggleGroupItem value="LOGICAL">{{ t('operationsStatistics.groupings.LOGICAL') }}</ToggleGroupItem>
      </ToggleGroup>
    </Field>
    <Field>
      <FieldLabel>{{ t('homeStats.moneyMetric') }}</FieldLabel>
      <ToggleGroup type="single" variant="outline" class="max-w-full flex-wrap" :spacing="2" :disabled="disabled" :model-value="metric" :aria-label="t('homeStats.moneyMetric')" @update:model-value="value => { if (value === 'VALUATION' || value === 'COST' || value === 'WALLET_DEBIT') emit('metric', value) }">
        <ToggleGroupItem value="VALUATION">{{ t('usageStatistics.metrics.VALUATION') }}</ToggleGroupItem>
        <ToggleGroupItem value="COST">{{ t('usageStatistics.metrics.COST') }}</ToggleGroupItem>
        <ToggleGroupItem v-if="!home" value="WALLET_DEBIT">{{ t('usageStatistics.metrics.WALLET_DEBIT') }}</ToggleGroupItem>
      </ToggleGroup>
      <FieldDescription>{{ t(metric === 'WALLET_DEBIT' ? 'operationsStatistics.walletScope' : `operationsStatistics.moneyDefinitions.${metric}`) }}</FieldDescription>
    </Field>
    <Field v-if="!home" class="sm:col-span-2 xl:col-span-3"><label class="flex items-center gap-2 text-xs"><Checkbox :model-value="usageDetails ?? false" :disabled="disabled" @update:model-value="emit('usageDetails', $event === true)" />{{ t('statisticsV22.usageDetails') }}</label><FieldDescription>{{ t('statisticsV22.usageDetailsHelp') }}</FieldDescription></Field>
  </FieldGroup>
</template>
