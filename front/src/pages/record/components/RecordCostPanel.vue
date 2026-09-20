<template>
  <section class="space-y-5" data-record-cost-v2>
    <div class="flex flex-wrap gap-2">
      <Badge variant="outline">{{ label(record.cost.rating_status) }}</Badge>
      <Badge v-if="record.cost.unknown_component_count" variant="destructive">
        {{ t("recordV2.unknownComponents", { count: record.cost.unknown_component_count }) }}
      </Badge>
      <Badge v-if="record.settlement_status" variant="outline">{{ label(record.settlement_status) }}</Badge>
    </div>

    <div v-if="record.cost_components.length" class="space-y-3">
      <article v-for="component in record.cost_components" :key="component.component_ordinal" class="rounded-lg border border-border p-4">
        <div class="flex flex-wrap items-start justify-between gap-2">
          <div>
            <h3 class="text-sm font-semibold">{{ t("recordV2.component", { ordinal: component.component_ordinal }) }} · {{ label(component.component_role) }}</h3>
            <p class="mt-1 text-xs text-muted-foreground">{{ t("recordV2.providerModelIds", { provider: component.provider_id, model: component.model_id }) }}</p>
          </div>
          <Badge variant="outline">{{ label(component.rating_status) }}</Badge>
        </div>
        <dl class="mt-4 grid gap-3 text-xs sm:grid-cols-3">
          <MoneyField :label="t('recordV2.originalAmount')" :amount="component.source_amount_picos" :currency="component.source_currency_code" />
          <MoneyField :label="t('recordV2.usdProjection')" :amount="component.usd_amount_picos" currency="USD" />
          <MoneyField
            :label="t('recordV2.accountAmount')"
            :amount="settlementFor(component.component_ordinal)?.converted_amount_picos ?? null"
            :currency="settlementFor(component.component_ordinal)?.account_currency_code ?? null"
          />
        </dl>
        <p v-if="componentReason(component.component_ordinal)" class="mt-3 break-words rounded-md bg-muted px-3 py-2 text-xs text-muted-foreground">
          {{ componentReason(component.component_ordinal) }}
        </p>
      </article>
    </div>
    <p v-else class="text-sm text-muted-foreground">{{ t("recordV2.noCostComponents") }}</p>

    <article v-if="record.credit_settlement" class="rounded-lg border border-border p-4">
      <h3 class="text-sm font-semibold">{{ t("recordV2.settlement") }}</h3>
      <dl class="mt-3 grid gap-3 text-xs sm:grid-cols-3">
        <div><dt class="text-muted-foreground">{{ t("recordV2.status") }}</dt><dd class="mt-1">{{ label(record.credit_settlement.status) }}</dd></div>
        <div><dt class="text-muted-foreground">{{ t("recordV2.creditAccount") }}</dt><dd class="mt-1 font-mono">{{ record.credit_settlement.credit_account_id ?? t("common.notAvailable") }}</dd></div>
        <MoneyField :label="t('recordV2.accountAmount')" :amount="record.credit_settlement.converted_amount_picos" :currency="record.credit_settlement.account_currency_code" />
      </dl>
      <p v-if="record.credit_settlement.failure_reason" class="mt-3 text-xs text-destructive">{{ record.credit_settlement.failure_reason }}</p>
      <p v-if="record.credit_settlement.unknown_exposure_added" class="mt-3 text-xs text-amber-700">{{ t("recordV2.unknownExposure") }}</p>
    </article>
  </section>
</template>

<script setup lang="ts">
import { defineComponent, h, type PropType } from "vue";
import { useI18n } from "vue-i18n";
import { Badge } from "@/components/ui/badge";
import type { RequestRecordDetail } from "@/services/types";
import { formatPicoAmount } from "../composables/costPresentation";

const props = defineProps<{ record: RequestRecordDetail }>();
const { t, te } = useI18n();
const label = (value: string | null) => {
  if (!value) return t("common.notAvailable");
  const key = `recordPage.diagnostics.enum.${value}`;
  return te(key) ? t(key) : value;
};
const settlementFor = (ordinal: number) => props.record.credit_settlement?.components.find((item) => item.component_ordinal === ordinal) ?? null;
const componentReason = (ordinal: number) => {
  const settlement = settlementFor(ordinal);
  if (settlement?.issue_code) return label(settlement.issue_code);
  const component = props.record.cost_components.find((item) => item.component_ordinal === ordinal);
  if (component?.source_amount_picos == null) return t("recordV2.missingSourceAmount");
  if (component.usd_amount_picos == null) return t("recordV2.missingUsdProjection");
  if (props.record.credit_settlement && settlement?.converted_amount_picos == null) return t("recordV2.missingAccountAmount");
  return "";
};

const MoneyField = defineComponent({
  props: {
    label: { type: String, required: true },
    amount: { type: Number as PropType<number | null>, default: null },
    currency: { type: String as PropType<string | null>, default: null },
  },
  setup(field) {
    return () => h("div", [
      h("dt", { class: "text-muted-foreground" }, field.label),
      h("dd", { class: "mt-1 font-mono" }, field.amount == null || !field.currency ? t("common.notAvailable") : formatPicoAmount(field.amount, field.currency) ?? t("common.notAvailable")),
    ]);
  },
});
</script>
