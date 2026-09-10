<script setup lang="ts">
import { useI18n } from "vue-i18n";
import { Loader2 } from "lucide-vue-next";

import SectionHeader from "@/components/SectionHeader.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import type { FxRateFact } from "@/services/types";
import { formatTimestamp } from "@/utils/datetime";
import {
  derivationLabelKey,
  formatFxRatio,
} from "../composables/fxRateState";

const props = defineProps<{
  facts: FxRateFact[];
  loading: boolean;
  error: string;
  hasMore: boolean;
  targetFactId?: number | null;
}>();
const emit = defineEmits<{ reload: []; loadMore: [] }>();
const { t, locale } = useI18n();
const formatDate = (value: number) => formatTimestamp(value, locale.value) || "—";

function handleContinuation() {
  if (props.error) emit("reload");
  else emit("loadMore");
}
</script>

<template>
  <section class="overflow-hidden rounded-xl border border-gray-200 bg-white">
    <SectionHeader :title="t('fxRatePage.facts.title')" :help="t('fxRatePage.facts.description')" :help-label="t('fxRatePage.facts.title')" class="border-b border-gray-100 px-4 py-4 sm:px-6" />
    <div v-if="loading && !facts.length" class="space-y-2 p-4 sm:p-6" aria-busy="true">
      <div v-for="index in 4" :key="index" class="h-16 animate-pulse rounded-lg bg-gray-100" />
    </div>
    <div v-else-if="error && !facts.length" class="p-4 sm:p-6">
      <div class="rounded-lg border border-red-200 bg-red-50 p-4 text-sm text-red-700">
        <p>{{ t("fxRatePage.facts.loadFailed", { error }) }}</p>
        <Button size="sm" variant="outline" class="mt-3" @click="$emit('reload')">{{ t("common.retry") }}</Button>
      </div>
    </div>
    <div v-else-if="!facts.length" class="px-4 py-12 text-center text-sm text-gray-500 sm:px-6">{{ t("fxRatePage.facts.empty") }}</div>
    <template v-else>
      <div class="divide-y divide-gray-100 md:hidden">
        <article v-for="fact in facts" :key="fact.id" :data-fx-fact-id="fact.id" class="space-y-3 p-4 scroll-mt-4" :class="fact.id === targetFactId ? 'bg-gray-50' : ''">
          <div class="flex items-start justify-between gap-3">
            <div><p class="text-sm font-semibold text-gray-900">{{ fact.base_currency }} / {{ fact.quote_currency }}</p><p class="mt-1 text-xs text-gray-500">#{{ fact.id }} · {{ fact.source.toUpperCase() }}</p></div>
            <Badge class="bg-gray-50 text-gray-700">{{ t(derivationLabelKey(fact.derivation)) }}</Badge>
          </div>
          <dl class="grid grid-cols-1 gap-2 text-xs sm:grid-cols-2">
            <div><dt class="text-gray-400">{{ t("fxRatePage.facts.ratio") }}</dt><dd class="mt-0.5 break-all font-mono text-gray-800">{{ formatFxRatio(fact.rate_numerator, fact.rate_denominator) }}</dd></div>
            <div><dt class="text-gray-400">{{ t("fxRatePage.facts.providerDate") }}</dt><dd class="mt-0.5 text-gray-800">{{ fact.provider_date ?? t("common.notAvailable") }}</dd></div>
            <div><dt class="text-gray-400">{{ t("fxRatePage.facts.publishedAt") }}</dt><dd class="mt-0.5 text-gray-800">{{ fact.published_at == null ? t("common.notAvailable") : formatDate(fact.published_at) }}</dd></div>
            <div><dt class="text-gray-400">{{ t("fxRatePage.facts.fetchedAt") }}</dt><dd class="mt-0.5 text-gray-800">{{ formatDate(fact.observed_at) }}</dd></div>
          </dl>
          <p v-if="fact.manual_reason" class="truncate text-xs text-gray-500" :title="fact.manual_reason">{{ fact.manual_reason }}</p>
        </article>
      </div>
      <div class="hidden overflow-x-auto md:block">
        <table class="w-full min-w-[860px] text-left text-xs">
          <thead class="border-b border-gray-100 bg-gray-50 text-gray-500"><tr><th class="px-4 py-3 font-medium">{{ t("fxRatePage.facts.pair") }}</th><th class="px-4 py-3 font-medium">{{ t("fxRatePage.facts.source") }}</th><th class="px-4 py-3 font-medium">{{ t("fxRatePage.facts.ratio") }}</th><th class="px-4 py-3 font-medium">{{ t("fxRatePage.facts.derivation") }}</th><th class="px-4 py-3 font-medium">{{ t("fxRatePage.facts.observed") }}</th><th class="px-4 py-3 font-medium">{{ t("fxRatePage.facts.reason") }}</th></tr></thead>
          <tbody class="divide-y divide-gray-100">
            <tr v-for="fact in facts" :key="fact.id" :data-fx-fact-id="fact.id" class="scroll-mt-4 align-top" :class="fact.id === targetFactId ? 'bg-gray-50' : ''">
              <td class="px-4 py-3"><p class="font-medium text-gray-900">{{ fact.base_currency }} / {{ fact.quote_currency }}</p><p class="mt-1 text-gray-400">#{{ fact.id }}</p></td>
              <td class="px-4 py-3 text-gray-700"><p>{{ fact.source.toUpperCase() }}</p><p class="mt-1">{{ fact.observation_kind }}</p></td>
              <td class="max-w-64 break-all px-4 py-3 font-mono text-gray-800">{{ formatFxRatio(fact.rate_numerator, fact.rate_denominator) }}</td>
              <td class="px-4 py-3 text-gray-700">{{ t(derivationLabelKey(fact.derivation)) }}</td>
              <td class="px-4 py-3 text-gray-700"><p>{{ fact.provider_date ?? t("common.notAvailable") }}</p><p class="mt-1 text-gray-400">{{ t("fxRatePage.facts.publishedShort") }} {{ fact.published_at == null ? t("common.notAvailable") : formatDate(fact.published_at) }}</p><p class="mt-1 text-gray-400">{{ t("fxRatePage.facts.fetchedShort") }} {{ formatDate(fact.observed_at) }}</p></td>
              <td class="max-w-56 px-4 py-3 text-gray-600"><p class="truncate" :title="fact.manual_reason ?? undefined">{{ fact.manual_reason ?? t("common.notAvailable") }}</p><p v-if="fact.parent_fact_ids.length" class="mt-1 text-gray-400">{{ t("fxRatePage.facts.parents", { ids: fact.parent_fact_ids.join(', ') }) }}</p></td>
            </tr>
          </tbody>
        </table>
      </div>
      <div v-if="hasMore || (error && facts.length)" class="border-t border-gray-100 p-4">
        <Button variant="outline" class="w-full" :disabled="loading" @click="handleContinuation">
          <Loader2 v-if="loading" class="mr-1.5 h-4 w-4 animate-spin" />
          {{ error ? t("common.retry") : t("fxRatePage.facts.loadMore") }}
        </Button>
      </div>
    </template>
  </section>
</template>
