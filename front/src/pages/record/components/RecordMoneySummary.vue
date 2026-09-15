<template>
  <section v-if="rows.length" class="border-y border-border py-3" data-money-summary>
    <h3 class="text-xs font-semibold uppercase tracking-wide text-muted-foreground">
      {{ t("recordPage.cost.money.title") }}
    </h3>
    <dl class="mt-3 grid grid-cols-1 gap-3 sm:grid-cols-3">
      <div v-for="row in rows" :key="row.key" class="min-w-0" :data-money-view="row.key">
        <dt class="text-xs text-muted-foreground">{{ row.label }}</dt>
        <dd class="mt-1 break-words font-mono text-sm font-semibold">{{ row.value }}</dd>
        <p class="mt-1 text-[11px] leading-4 text-muted-foreground">{{ row.detail }}</p>
      </div>
    </dl>
  </section>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import type { CostFactView } from "@/services/types";
import { formatPicoAmount, formatPicoAmountString } from "../composables/costPresentation";

const props = defineProps<{ view: CostFactView | null }>();
const { t } = useI18n();
const unavailable = computed(() => t("common.notAvailable"));

const rows = computed(() => {
  const view = props.view;
  if (!view) return [];

  const local = view.local?.fact;
  const sourceMoney = local?.calculated ?? local?.known_subtotal ?? null;
  const sourceValue = local?.status === "NOT_BILLABLE"
    ? t("recordPage.table.free")
    : sourceMoney
      ? formatPicoAmount(sourceMoney.amount_picos, sourceMoney.currency) ?? unavailable.value
      : unavailable.value;
  const sourceDetail = local?.calculated
    ? t("recordPage.cost.money.calculated")
    : local?.known_subtotal
      ? t("recordPage.cost.money.knownSubtotal")
      : local?.status
        ? t(`recordPage.cost.status.${local.status}`)
        : t("recordPage.cost.money.missing");

  const usd = view.usd;
  const usdValue = usd?.fact
    ? formatPicoAmountString(usd.fact.usd_amount_picos, "USD") ?? unavailable.value
    : unavailable.value;
  const usdDetail = usd?.fact
    ? t(`recordPage.cost.money.captureSource.${usd.fact.capture_source}`)
    : usd?.initial?.valuation.state === "UNAVAILABLE"
      ? t(`recordPage.cost.money.usdUnavailable.${usd.initial.valuation.reason}`)
      : usd?.status === "UNAVAILABLE"
        ? t("recordPage.cost.money.usdUnavailable.MISSING_SOURCE_COST")
        : t("recordPage.cost.money.usdMissing");

  const settlement = view.settlement;
  const accountValue = settlement?.converted_amount_picos == null
    ? unavailable.value
    : formatPicoAmount(settlement.converted_amount_picos, settlement.account_currency) ?? unavailable.value;
  const accountDetail = settlement
    ? t(`recordPage.cost.settlement.status.${settlement.status}`)
    : t("recordPage.cost.money.settlementMissing");

  return [
    { key: "original", label: t("recordPage.cost.money.original"), value: sourceValue, detail: sourceDetail },
    { key: "usd", label: t("recordPage.cost.money.usd"), value: usdValue, detail: usdDetail },
    { key: "account", label: t("recordPage.cost.money.account"), value: accountValue, detail: accountDetail },
  ];
});
</script>
