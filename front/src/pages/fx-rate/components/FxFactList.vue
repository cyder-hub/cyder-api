<script setup lang="ts">
import { useI18n } from "vue-i18n";
import { Loader2 } from "lucide-vue-next";

import SectionHeader from "@/components/SectionHeader.vue";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Button } from "@/components/ui/button";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import type { FxRateFact } from "@/services/types";
import { formatTimestamp } from "@/utils/datetime";
import {
  fxSourceLabelKey,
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
  <section class="overflow-hidden rounded-xl border border-gray-200/80 bg-white">
    <SectionHeader :title="t('fxRatePage.facts.title')" :help="t('fxRatePage.facts.description')" :help-label="t('fxRatePage.facts.title')" class="border-b border-gray-100 px-4 py-3.5 sm:px-5" />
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
        <article v-for="fact in facts" :id="`fx-fact-${fact.id}`" :key="fact.id" :data-fx-fact-id="fact.id" class="space-y-3 p-4 scroll-mt-4" :class="fact.id === targetFactId ? 'bg-gray-50' : ''">
          <div class="flex items-start justify-between gap-3">
            <div><p class="text-sm font-semibold text-gray-900">{{ fact.base_currency }} / {{ fact.quote_currency }}</p><p class="mt-1 text-xs text-gray-500">{{ t(fxSourceLabelKey(fact.source)) }}</p></div>

          </div>
          <dl class="grid grid-cols-1 gap-2 text-xs sm:grid-cols-2">
            <div><dt class="text-gray-400">{{ t("fxRatePage.facts.ratio") }}</dt><dd class="mt-0.5 break-all font-mono text-gray-800">{{ formatFxRatio(fact.rate_numerator, fact.rate_denominator) }}</dd></div>
            <div v-if="fact.provider_date"><dt class="text-gray-400">{{ t("fxRatePage.facts.providerDate") }}</dt><dd class="mt-0.5 text-gray-800">{{ fact.provider_date }}</dd></div>

            <div><dt class="text-gray-400">{{ t("fxRatePage.current.effectiveAt") }}</dt><dd class="mt-0.5 text-gray-800">{{ formatDate(fact.effective_at) }}</dd></div>
          </dl>
          <Popover v-if="fact.manual_reason"><PopoverTrigger as-child><Button variant="ghost" size="sm">{{ t("fxRatePage.facts.reason") }}</Button></PopoverTrigger><PopoverContent class="max-h-64 overflow-y-auto break-words text-sm">{{ fact.manual_reason }}</PopoverContent></Popover>
        </article>
      </div>
      <div class="hidden overflow-hidden md:block">
        <Table scroll container-class="h-auto max-h-[36rem]" class="min-w-[860px] text-xs">
          <TableHeader sticky><TableRow class="border-b border-gray-200/80 bg-gray-50/80 hover:bg-gray-50/80"><TableHead class="text-xs font-medium text-gray-500">{{ t("fxRatePage.facts.pair") }}</TableHead><TableHead class="text-xs font-medium text-gray-500">{{ t("fxRatePage.facts.source") }}</TableHead><TableHead class="text-xs font-medium text-gray-500">{{ t("fxRatePage.facts.ratio") }}</TableHead><TableHead class="text-xs font-medium text-gray-500">{{ t("fxRatePage.current.effectiveAt") }}</TableHead><TableHead class="text-xs font-medium text-gray-500">{{ t("fxRatePage.facts.reason") }}</TableHead></TableRow></TableHeader>
          <TableBody>
            <TableRow v-for="fact in facts" :id="`fx-fact-${fact.id}`" :key="fact.id" :data-fx-fact-id="fact.id" class="scroll-mt-4 align-top" :class="fact.id === targetFactId ? 'bg-gray-50' : ''">
              <TableCell><p class="font-medium text-gray-900">{{ fact.base_currency }} / {{ fact.quote_currency }}</p></TableCell>
              <TableCell class="text-gray-700"><p>{{ t(fxSourceLabelKey(fact.source)) }}</p></TableCell>
              <TableCell class="max-w-64 break-all font-mono text-gray-800">{{ formatFxRatio(fact.rate_numerator, fact.rate_denominator) }}</TableCell>

              <TableCell class="text-gray-700"><p>{{ formatDate(fact.effective_at) }}</p><p v-if="fact.provider_date" class="mt-1 text-gray-400">{{ t("fxRatePage.facts.providerDate") }} {{ fact.provider_date }}</p></TableCell>
              <TableCell class="max-w-56 text-gray-600"><Popover v-if="fact.manual_reason"><PopoverTrigger as-child><Button variant="ghost" size="sm">{{ t("common.view") }}</Button></PopoverTrigger><PopoverContent class="max-h-64 overflow-y-auto break-words text-sm">{{ fact.manual_reason }}</PopoverContent></Popover></TableCell>
            </TableRow>
          </TableBody>
        </Table>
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
