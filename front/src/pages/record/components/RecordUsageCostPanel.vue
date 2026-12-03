<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import { FileCheck2 } from "lucide-vue-next";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import type { RequestRecordDetail } from "@/services/types";
import { formatFxRatio, fxSourceLabelKey } from "@/pages/fx-rate/composables/fxRateState";
import { formatFactorPermille } from "@/pages/rate-card/composables/rateCardNumbers";
import { isKeylessDiagnostic, requestFinancialPresentation, ownerFinancialPresentation } from "../composables/costPresentation";
import SavedUsageTable from "./SavedUsageTable.vue";
const props = defineProps<{ record: RequestRecordDetail }>();
const { t } = useI18n();
const money = computed(() => requestFinancialPresentation(props.record));
const diagnostic = computed(() => isKeylessDiagnostic(props.record));
const owners = computed(() => {
  const r = props.record;
  const reasons = new Map(r.diagnostic_cost_exemptions.map(item => [item.tool_ordinal, item.reason]));
  const primary = {
    key: "primary", title: r.physical_model_name, billing: r.billing,
    currency: r.primary_pricing_currency_code, status: r.primary_pricing_status,
    requestCharge: r.billing.request_charge, exemption: reasons.get(null),
    money: ownerFinancialPresentation({
      amount_picos: r.primary_amount_picos, wallet_amount_picos: r.primary_wallet_amount_picos,
      usd_amount_picos: r.primary_usd_amount_picos, pricing_currency_code: r.primary_pricing_currency_code,
      wallet_currency_code: r.wallet_currency_code, accounting_flags: r.accounting_flags,
    }, diagnostic.value ? r.primary_cost_status : undefined),
  };
  return [primary, ...r.tools.map(tool => ({
    key: "tool-" + tool.tool_ordinal, title: tool.model_name ?? tool.tool_kind,
    billing: tool.billing, currency: tool.pricing_currency_code, status: tool.pricing_status,
    requestCharge: tool.billing.request_charge, exemption: reasons.get(tool.tool_ordinal),
    money: ownerFinancialPresentation({ ...tool, wallet_currency_code: r.wallet_currency_code },
      diagnostic.value ? tool.cost_status : undefined),
  }))];
});
</script>

<template>
  <section class="flex flex-col gap-3" data-record-usage-cost>
    <!-- Compact Segmented Horizontal Summary Strip (Valuation · Cost · Wallet Debit) -->
    <dl class="grid grid-cols-1 divide-y divide-gray-100 rounded-lg border border-gray-200/80 bg-gray-50/50 sm:grid-cols-3 sm:divide-x sm:divide-y-0">
      <div
        v-for="(value, key) in money"
        :key="key"
        :data-record-money="key"
        class="flex flex-col justify-between gap-1 px-3 py-2"
      >
        <div class="flex items-center justify-between gap-2">
          <dt class="text-[11px] font-medium text-gray-500">{{ t(`recordMoneyLabels.money.${key}`) }}</dt>
          <span class="rounded-full border border-gray-200/80 bg-white px-1.5 py-0.25 text-[10px] font-medium text-gray-500">
            {{ t(`recordMoneyLabels.status.${value.status}`) }}
          </span>
        </div>
        <div class="flex flex-wrap items-baseline gap-x-2">
          <dd class="break-all font-mono text-sm font-semibold text-gray-900 tabular-nums">
            {{ value.amount ?? t(diagnostic && (key === 'wallet' || value.status === 'NOT_BILLABLE')
              ? 'recordMoneyLabels.notApplicableAmount' : 'recordMoneyLabels.unknownAmount') }}
          </dd>
          <dd v-if="value.usd" class="font-mono text-[11px] text-gray-400 tabular-nums">
            {{ value.usd }}
          </dd>
        </div>
      </div>
    </dl>

    <!-- Billing Owner Cards -->
    <section
      v-for="owner in owners"
      :key="owner.key"
      class="min-w-0 flex flex-col gap-2.5 rounded-lg border border-gray-200/80 bg-white p-3"
      :data-billing-owner="owner.key"
    >
      <div class="flex flex-wrap items-center justify-between gap-2">
        <div class="flex min-w-0 flex-wrap items-center gap-2">
          <h3 class="text-xs font-semibold text-gray-900">
            {{ t(owner.key === 'primary' ? 'recordMoneyLabels.owners.primary' : 'recordMoneyLabels.owners.tool') }}
          </h3>
          <span v-if="owner.title" class="truncate font-mono text-xs text-gray-500">{{ owner.title }}</span>
          <span v-if="owner.billing.adjustment_factor_permille!==undefined" class="rounded bg-gray-100 px-1.5 py-0.5 font-mono text-[10px] text-gray-600">
            {{ t('selfWalletPricing.factor') }} {{ formatFactorPermille(owner.billing.adjustment_factor_permille) }}×
          </span>
        </div>
        <div class="flex flex-wrap items-center gap-1.5">
          <Badge variant="outline" class="h-5 rounded-full border-gray-200 bg-gray-50 px-2 text-[10px] font-medium text-gray-700">
            {{ t(`recordMoneyLabels.status.${owner.status}`) }}
          </Badge>
          <Popover v-if="owner.billing.rate_card_version_id || owner.billing.pricing_adjustment_id || owner.billing.schedule">
            <PopoverTrigger as-child>
              <Button variant="ghost" size="sm" class="h-6 min-h-0 sm:h-6 sm:min-h-0 gap-1 px-2 text-[11px] text-gray-600 hover:bg-gray-100 hover:text-gray-900">
                <FileCheck2 class="size-3.5 text-gray-400" aria-hidden="true" />
                {{ t('recordMoneyLabels.savedPriceEvidence') }}
              </Button>
            </PopoverTrigger>
            <PopoverContent align="end" class="flex flex-col gap-1.5 rounded-lg border-gray-200 bg-white text-xs shadow-sm">
              <p v-if="owner.billing.rate_card_version_id" class="font-mono text-gray-700">{{ t('recordMoneyLabels.rateVersion', { id: owner.billing.rate_card_version_id }) }}</p>
              <p v-if="owner.billing.pricing_adjustment_id" class="font-mono text-gray-700">{{ t('recordMoneyLabels.adjustment', { id: owner.billing.pricing_adjustment_id }) }}</p>
              <p v-if="owner.billing.schedule" class="font-mono text-gray-700">{{ t('recordMoneyLabels.scheduleVersion', { id: owner.billing.schedule.schedule_version_id }) }} · {{ t(owner.billing.schedule.matched ? 'common.yes' : 'common.no') }}</p>
            </PopoverContent>
          </Popover>
        </div>
      </div>

      <p v-if="owner.exemption" class="text-xs text-gray-600" data-diagnostic-cost-exemption>
        {{ t('providerEditPage.diagnostics.costExemption.' + owner.exemption) }}
      </p>

      <!-- Show per-owner money strip only when there are multiple owners (avoids duplicating the single-owner summary strip above) -->
      <dl
        v-if="owners.length > 1 && Object.values(owner.money).some(value => value !== null)"
        class="flex flex-wrap items-center gap-x-5 gap-y-1 rounded-md bg-gray-50/70 px-2.5 py-1.5 text-xs"
        data-owner-money
      >
        <template v-for="(value, key) in owner.money" :key="key">
          <div v-if="value" class="flex items-baseline gap-1.5">
            <dt class="text-[11px] text-gray-500">{{ t('recordMoneyLabels.money.' + key) }}</dt>
            <dd class="font-mono font-medium text-gray-900 tabular-nums">{{ value.amount }}</dd>
            <dd v-if="value.usd" class="font-mono text-[10px] text-gray-400 tabular-nums">{{ value.usd }}</dd>
          </div>
        </template>
      </dl>

      <SavedUsageTable :owner="owner.billing" :request-charge="owner.requestCharge" :currency="owner.currency" />

      <ul v-if="owner.billing.issues?.length" class="flex flex-col gap-1 rounded-md border border-amber-200/70 bg-amber-50/50 px-3 py-1.5 text-xs text-amber-800">
        <li v-for="(issue, index) in owner.billing.issues" :key="index">{{ t(`recordMoneyLabels.issues.${issue.code}`) }}</li>
      </ul>
    </section>

    <dl v-if="record.fx_facts.length" class="flex flex-col gap-1 text-xs">
      <div v-for="fx in record.fx_facts" :key="fx.fx_rate_fact_id" class="flex flex-wrap items-baseline gap-x-2">
        <dt class="text-gray-500">{{ t('recordMoneyLabels.savedFx', { pair: 'USD/CNY' }) }}</dt>
        <dd class="font-mono tabular-nums">{{ formatFxRatio(fx.rate_numerator, fx.rate_denominator) }}</dd>
        <dd class="text-gray-500">{{ t(fxSourceLabelKey(fx.source)) }}</dd>
      </div>
    </dl>

    <template v-for="fx in record.billing.fx" :key="fx.fx_rate_fact_id">
      <p v-for="(issue, index) in fx.issues" :key="index" class="rounded-md border border-red-200/80 bg-red-50/60 px-3 py-2 text-xs font-medium text-red-700">
        {{ t('recordMoneyLabels.fxOverflow', { use: t(`recordMoneyLabels.fxUses.${issue.use}`) }) }}
      </p>
    </template>

    <p class="text-[11px] text-gray-400">{{ t('recordMoneyLabels.savedOnly') }}</p>
  </section>
</template>
