<script setup lang="ts">
import { Badge } from "@/components/ui/badge";
import { useAppI18n } from "@/i18n";
import type { SelfWalletPricingComponent } from "@/services/types/selfRecords";
import { PRICE_SELECTOR_OPTIONS } from "@/pages/rate-card/composables/pricingProfileEditor";

defineProps<{ components: SelfWalletPricingComponent[] }>();
const { t } = useAppI18n();

function lineLabel(line: SelfWalletPricingComponent["lines"][number]): string {
  if (line.selector_kind === "REQUEST_COUNT") return t("rateCardV2.selectors.request");
  const id = PRICE_SELECTOR_OPTIONS.find(({ selector }) => selector.kind === "USAGE"
    && selector.key.measure === line.measure && selector.key.direction === line.direction
    && selector.key.modality === line.modality && selector.key.cache === line.cache_kind
    && selector.key.purpose === line.purpose && selector.key.scope === "COMPONENT")?.id;
  return id ? t(`rateCardV2.selectors.${id}`) : t("selfWalletPricing.line");
}
</script>

<template>
  <section class="flex flex-col gap-3">
    <h3 class="text-sm font-semibold">{{ t("selfWalletPricing.title") }}</h3>
    <p class="text-xs text-gray-500">{{ t("selfWalletPricing.note") }}</p>
    <p v-if="!components.length" class="text-sm text-gray-500">{{ t("selfWalletPricing.empty") }}</p>
    <section v-for="component in components" :key="component.component_ordinal" class="flex flex-col gap-3 border-b border-gray-100 pb-4">
      <div class="flex flex-wrap items-center justify-between gap-2">
        <h4 class="text-sm font-medium">{{ t(`modelCapabilities.items.${component.scene}.label`) }}</h4>
        <Badge variant="outline">{{ t(`selfWalletPricing.state.${component.explanation_state}`) }}</Badge>
      </div>
      <p v-if="component.explanation_reason" class="text-xs text-gray-500">{{ t(`selfWalletPricing.reason.${component.explanation_reason}`) }}</p>
      <dl class="grid gap-2 text-xs sm:grid-cols-2">
        <div v-if="component.subtotal_before_adjustment !== null"><dt class="text-gray-500">{{ t("selfWalletPricing.before") }}</dt><dd class="font-mono">{{ component.currency ?? t("selfModels.unknown") }} {{ component.subtotal_before_adjustment }}</dd></div>
        <div v-if="component.subtotal_after_adjustment !== null"><dt class="text-gray-500">{{ t("selfWalletPricing.after") }}</dt><dd class="font-mono">{{ component.currency ?? t("selfModels.unknown") }} {{ component.subtotal_after_adjustment }}</dd></div>
        <div v-if="component.adjustment_factor_ppm !== null"><dt class="text-gray-500">{{ t("selfWalletPricing.factor") }}</dt><dd class="font-mono">{{ component.adjustment_factor_ppm }} / 1000000</dd></div>
        <template v-if="component.settlement">
          <div v-if="component.settlement.source_amount !== null"><dt class="text-gray-500">{{ t("selfWalletPricing.source") }}</dt><dd class="font-mono">{{ component.settlement.source_currency ?? t("selfModels.unknown") }} {{ component.settlement.source_amount }}</dd></div>
          <div v-if="component.settlement.converted_amount !== null"><dt class="text-gray-500">{{ t("selfWalletPricing.converted") }}</dt><dd class="font-mono">{{ component.settlement.wallet_currency ?? t("selfModels.unknown") }} {{ component.settlement.converted_amount }}</dd></div>
          <div v-if="component.settlement.fx_numerator !== null && component.settlement.fx_denominator !== null"><dt class="text-gray-500">{{ t("selfWalletPricing.fx") }}</dt><dd class="font-mono">{{ component.settlement.fx_numerator }} / {{ component.settlement.fx_denominator }}</dd></div>
        </template>
      </dl>
      <div v-for="(line, index) in component.lines" :key="index" class="flex flex-col gap-1 text-xs">
        <div class="flex flex-wrap justify-between gap-2"><span>{{ lineLabel(line) }}</span><span class="font-mono">{{ component.currency ?? t("selfModels.unknown") }} {{ line.amount }}</span></div>
        <p class="text-gray-500">{{ t("selfRecords.unitPrice", { quantity: line.pricing_quantity, currency: component.currency ?? t("selfModels.unknown"), price: line.unit_amount }) }}</p>
      </div>
    </section>
  </section>
</template>
