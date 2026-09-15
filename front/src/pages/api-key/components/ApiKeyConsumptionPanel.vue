<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import type { AccountCurrency } from "@/services/types";
import {
  API_KEY_CONSUMPTION_PERIODS,
  formatApiKeyConsumptionPicos,
  useApiKeyConsumption,
} from "../composables/apiKeyConsumption";

const props = defineProps<{
  apiKeyId: number;
  currency: AccountCurrency;
}>();

const { t, locale } = useI18n();
const state = useApiKeyConsumption(computed(() => props.apiKeyId));
const todayInput = new Date().toISOString().slice(0, 10);

const maxAmountPicos = computed(() => {
  let maximum = 0n;
  for (const point of state.result.value?.trend ?? []) {
    if (/^\d+$/.test(point.amount_picos)) {
      maximum = maximum > BigInt(point.amount_picos) ? maximum : BigInt(point.amount_picos);
    }
  }
  return maximum;
});

function amount(value: string | null | undefined, currency = props.currency) {
  return formatApiKeyConsumptionPicos(value, currency) ?? t("common.notAvailable");
}

function barWidth(value: string): string {
  if (!/^\d+$/.test(value) || maxAmountPicos.value === 0n) return "0%";
  const ratio = (BigInt(value) * 100n) / maxAmountPicos.value;
  return `${Math.max(4, Number(ratio))}%`;
}

function dateLabel(value: string) {
  return value || t("common.notAvailable");
}

const rangeLabel = computed(() => {
  const range = state.range.value;
  if (!range) return t("apiKeyPage.consumption.invalidRange");
  const formatter = new Intl.DateTimeFormat(locale.value, {
    month: "short",
    day: "numeric",
  });
  return `${formatter.format(range.start)} – ${formatter.format(range.end)}`;
});

const coverage = computed(() => {
  const states = state.result.value?.settlement_states;
  if (!states) return null;
  const entries: Array<[string, number]> = [
    ["PARTIALLY_SETTLED", states.partially_settled_request_count],
    ["UNSETTLED", states.unsettled_request_count],
    ["UNAVAILABLE", states.unavailable_request_count],
  ];
  return entries.filter(([, count]) => count > 0);
});
</script>

<template>
  <section data-api-key-consumption class="rounded-xl border border-gray-200 bg-white">
    <div class="border-b border-gray-100 px-4 py-4">
      <div class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
        <div>
          <h3 class="text-sm font-semibold text-gray-900">{{ t("apiKeyPage.consumption.title") }}</h3>
          <p class="mt-1 text-xs text-gray-500">{{ rangeLabel }}</p>
        </div>
        <div class="w-full sm:w-44">
          <Label for="api-key-consumption-period" class="sr-only">{{ t("apiKeyPage.consumption.range") }}</Label>
          <Select v-model="state.period.value">
            <SelectTrigger id="api-key-consumption-period" class="w-full">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem v-for="value in API_KEY_CONSUMPTION_PERIODS" :key="value" :value="value">
                {{ t(`apiKeyPage.consumption.periods.${value}`) }}
              </SelectItem>
            </SelectContent>
          </Select>
        </div>
      </div>
      <div v-if="state.period.value === 'custom'" class="mt-3 grid grid-cols-1 gap-3 sm:grid-cols-2">
        <div class="space-y-1.5">
          <Label for="api-key-consumption-start">{{ t("apiKeyPage.consumption.start") }}</Label>
          <Input id="api-key-consumption-start" v-model="state.customStart.value" type="date" :max="todayInput" />
        </div>
        <div class="space-y-1.5">
          <Label for="api-key-consumption-end">{{ t("apiKeyPage.consumption.end") }}</Label>
          <Input id="api-key-consumption-end" v-model="state.customEnd.value" type="date" :max="todayInput" />
        </div>
      </div>
    </div>

    <div v-if="state.loading.value" class="space-y-3 p-4" aria-busy="true">
      <div class="grid grid-cols-2 gap-3 sm:grid-cols-3">
        <div v-for="index in 3" :key="index" class="h-16 animate-pulse rounded-lg bg-gray-100" />
      </div>
      <div class="h-32 animate-pulse rounded-lg bg-gray-100" />
    </div>
    <div v-else-if="state.error.value" class="p-4">
      <div class="rounded-lg border border-red-200 bg-red-50 p-3 text-sm text-red-700" role="alert">
        <p>{{ state.error.value }}</p>
        <Button class="mt-3" size="sm" variant="outline" @click="state.load">{{ t("common.retry") }}</Button>
      </div>
    </div>
    <div v-else-if="!state.range.value" class="p-4 text-sm text-amber-700">
      {{ t("apiKeyPage.consumption.invalidRange") }}
    </div>
    <div v-else-if="!state.result.value" class="p-4 text-sm text-gray-500">
      {{ t("apiKeyPage.consumption.empty") }}
    </div>
    <div v-else class="space-y-4 p-4">
      <div class="grid grid-cols-2 gap-3 sm:grid-cols-3">
        <div>
          <p class="text-xs text-gray-500">{{ t("apiKeyPage.consumption.amount") }}</p>
          <p class="mt-1 break-all font-mono text-base font-semibold text-gray-900">
            {{ amount(state.result.value.amount_picos, state.result.value.currency_code) }}
          </p>
        </div>
        <div>
          <p class="text-xs text-gray-500">{{ t("apiKeyPage.consumption.debits") }}</p>
          <p class="mt-1 font-mono text-base font-semibold text-gray-900">{{ state.result.value.debit_request_count }}</p>
        </div>
        <div class="col-span-2 sm:col-span-1">
          <p class="text-xs text-gray-500">{{ t("apiKeyPage.consumption.currency") }}</p>
          <Badge variant="outline" class="mt-1 font-mono">{{ state.result.value.currency_code }}</Badge>
        </div>
      </div>

      <div v-if="coverage?.length" class="flex flex-wrap gap-2 border-y border-gray-100 py-3">
        <Badge v-for="([kind, count]) in coverage" :key="kind" variant="outline" class="text-[10px]">
          {{ t(`apiKeyPage.consumption.coverage.${kind}`) }} · {{ count }}
        </Badge>
      </div>

      <div v-if="state.result.value.trend.length" class="space-y-2" data-api-key-consumption-trend>
        <div v-for="point in state.result.value.trend" :key="point.bucket.bucket_start_ms" class="grid grid-cols-[7rem_minmax(0,1fr)_auto] items-center gap-2 text-xs">
          <span class="truncate text-gray-500" :title="point.bucket.local_start">{{ dateLabel(point.bucket.local_start) }}</span>
          <div class="h-2 rounded-full bg-gray-100">
            <div class="h-2 rounded-full bg-gray-800" :style="{ width: barWidth(point.amount_picos) }" />
          </div>
          <span class="font-mono text-gray-700">{{ amount(point.amount_picos, state.result.value.currency_code) }}</span>
        </div>
      </div>
      <p v-else class="text-sm text-gray-500">{{ t("apiKeyPage.consumption.noTrend") }}</p>
    </div>
  </section>
</template>
