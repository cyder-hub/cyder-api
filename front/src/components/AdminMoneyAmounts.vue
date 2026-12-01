<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import HelpHint from "@/components/HelpHint.vue";
import type { AdminAmount } from "@/services/types/adminStatistics";
import { adminMoneyValues } from "@/utils/adminStatisticsPresentation";
import { formatPicoAmountString } from "@/utils/exactAmounts";
const props=defineProps<{amounts:AdminAmount[];perModel?:boolean}>();
const {t}=useI18n();
const items=computed(()=>adminMoneyValues(props.amounts,props.perModel));
</script>
<template>
  <span class="flex min-w-0 flex-col gap-0.5 tabular-nums" data-admin-money-values>
    <span
      v-for="(item, index) in items"
      :key="item.currency"
      class="inline-flex min-w-0 items-center gap-1"
      :data-admin-money-currency="item.currency"
    >
      <span class="min-w-0 break-all">{{ item.text }}</span>
      <HelpHint
        v-if="item.currency !== 'USD' || amounts[index]?.amount_picos !== amounts[index]?.usd_amount_picos"
        :label="t('adminStatistics.savedUsd')"
        :content="`${t('adminStatistics.savedUsd')}: ${formatPicoAmountString(amounts[index]?.usd_amount_picos, 'USD')}`"
        class="size-4 shrink-0"
      />
    </span>
    <span v-if="!items.length" class="text-gray-400 font-medium" data-admin-standard-zero>
      {{ perModel ? 'USD 0' : 'USD 0.000' }}
    </span>
  </span>
</template>
