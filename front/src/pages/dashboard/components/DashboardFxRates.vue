<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import { getFxRateFacts, getFxRateStatus } from "@/services/fxRates";
import type { FxRateFact } from "@/services/types";
import { formatTimestamp } from "@/utils/datetime";

const { t } = useI18n();
const facts = ref<FxRateFact[]>([]);
const observationId = ref<number | null>(null);
const observedAt = ref<number | null>(null);
const currencies = ["CNY", "EUR", "JPY", "GBP"];
const rates = computed(() => currencies.map((currency) => {
  const direct = facts.value.find((fact) => fact.base_currency === "USD" && fact.quote_currency === currency);
  const inverse = facts.value.find((fact) => fact.base_currency === currency && fact.quote_currency === "USD");
  const fact = direct ?? inverse;
  if (!fact) return { currency, value: null };
  const numerator = Number(fact.rate_numerator);
  const denominator = Number(fact.rate_denominator);
  const value = direct ? numerator / denominator : denominator / numerator;
  return { currency, value: Number.isFinite(value) ? value : null };
}));
onMounted(async () => {
  try {
    const [status, page] = await Promise.all([getFxRateStatus(), getFxRateFacts(null, 50)]);
    observationId.value = status.latest_observation_id;
    facts.value = page.items.filter((fact) => fact.observation_id === observationId.value);
    observedAt.value = facts.value[0]?.observed_at ?? status.source_state.last_success_at;
  } catch {
    facts.value = [];
  }
});
</script>

<template>
  <section v-if="rates.some((rate) => rate.value != null)" class="border-y border-border py-4">
    <div class="flex flex-col gap-4 sm:flex-row sm:items-end sm:justify-between">
      <div>
        <h2 class="text-sm font-semibold">{{ t("dashboard.latestFx.title") }}</h2>
        <p v-if="observedAt" class="mt-1 text-xs text-muted-foreground">{{ formatTimestamp(observedAt) }}</p>
      </div>
      <dl class="grid grid-cols-2 gap-x-8 gap-y-3 sm:grid-cols-4">
        <div v-for="rate in rates.filter((item) => item.value != null)" :key="rate.currency">
          <dt class="text-xs text-muted-foreground">USD / {{ rate.currency }}</dt>
          <dd class="mt-1 font-mono text-sm font-semibold">{{ rate.value?.toFixed(4) }}</dd>
        </div>
      </dl>
    </div>
  </section>
</template>
