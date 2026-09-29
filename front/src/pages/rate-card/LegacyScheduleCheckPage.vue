<script setup lang="ts">
import { RouteName } from "@/router/route-names";
import { onBeforeUnmount, onMounted } from "vue";
import { useRouter } from "vue-router";
import { ArrowLeft, RefreshCw } from "lucide-vue-next";
import CrudPageLayout from "@/components/CrudPageLayout.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { getLegacyScheduleCheck } from "@/services/rateCards";
import { formatTimestamp } from "@/utils/datetime";
import { createLegacyScheduleCheckController } from "./composables/legacyScheduleCheckState";

const router = useRouter();
const { result, error, loading, page, totalPages, visibleDetails, run, stop } = createLegacyScheduleCheckController(getLegacyScheduleCheck);
const phases = ["CURRENT", "FUTURE", "HISTORICAL", "CANCELLED"] as const;
function countFor(phase: typeof phases[number]): number { return result.value?.counts[phase.toLowerCase() as keyof NonNullable<typeof result.value>["counts"]] ?? 0; }
onMounted(() => void run());
onBeforeUnmount(stop);
</script>

<template>
  <CrudPageLayout :title="$t('legacyScheduleCheck.title')" content-class="space-y-5">
    <template #actions><Button variant="outline" :disabled="loading" @click="run"><RefreshCw class="size-4" :class="loading && 'animate-spin'" />{{ $t("legacyScheduleCheck.run") }}</Button><Button variant="outline" @click="router.push({ name: RouteName.RateCard })"><ArrowLeft />{{ $t("common.back") }}</Button></template>
    <section class="rounded-xl border border-gray-200 bg-white p-4 sm:p-5"><h2 class="text-base font-semibold">{{ $t("legacyScheduleCheck.scopeTitle") }}</h2><p class="mt-2 text-sm text-gray-600">{{ $t("legacyScheduleCheck.scope") }}</p><p class="mt-2 text-xs text-gray-500">{{ $t("legacyScheduleCheck.notDeletionPermit") }}</p></section>
    <div v-if="loading" role="status" class="rounded-xl border border-gray-200 bg-white p-4 text-sm text-gray-700">{{ $t("legacyScheduleCheck.loading") }}</div>
    <div v-else-if="error" role="alert" class="rounded-xl border border-red-200 bg-red-50 p-4 text-sm text-red-700"><p>{{ $t("legacyScheduleCheck.failed") }} {{ error }}</p><Button class="mt-3" variant="outline" @click="run">{{ $t("common.retry") }}</Button></div>
    <template v-else-if="result">
      <section data-legacy-check-status class="rounded-xl border p-4 sm:p-5" :class="result.configuration_transition_ready ? 'border-emerald-200 bg-emerald-50' : 'border-amber-200 bg-amber-50'"><h2 class="font-semibold" :class="result.configuration_transition_ready ? 'text-emerald-900' : 'text-amber-900'">{{ result.configuration_transition_ready ? $t("legacyScheduleCheck.ready") : $t("legacyScheduleCheck.blocked") }}</h2><p class="mt-1 text-sm text-gray-700">{{ $t("legacyScheduleCheck.checkedAt") }} {{ formatTimestamp(result.checked_at) }} · {{ $t("legacyScheduleCheck.blockingCount", { count: result.blocking_count }) }}</p></section>
      <section class="grid gap-3 sm:grid-cols-2 lg:grid-cols-4"><div v-for="phase in phases" :key="phase" class="rounded-xl border border-gray-200 bg-white p-4"><p class="text-xs text-gray-500">{{ $t(`legacyScheduleCheck.phases.${phase}`) }}</p><p class="mt-1 text-xl font-semibold text-gray-900">{{ countFor(phase) }}</p></div></section>
      <p class="text-sm text-gray-600">{{ $t("legacyScheduleCheck.totals", { cards: result.rate_card_count, versions: result.version_count, legacy: result.legacy_version_count }) }}</p>
      <section class="rounded-xl border border-gray-200 bg-white p-4 sm:p-5"><div class="flex flex-wrap items-center justify-between gap-2"><h2 class="text-base font-semibold">{{ $t("legacyScheduleCheck.details") }}</h2><span class="text-xs text-gray-500">{{ $t("legacyScheduleCheck.sameSnapshot") }} {{ formatTimestamp(result.checked_at) }}</span></div><p v-if="!result.details.length" class="mt-4 text-sm text-gray-500">{{ $t("legacyScheduleCheck.noLegacy") }}</p>
        <div v-else class="mt-4 space-y-3 md:hidden"><article v-for="item in visibleDetails" :key="item.version_id" class="rounded-lg border border-gray-200 p-3"><div class="flex flex-wrap items-center gap-2"><RouterLink class="font-medium text-gray-900 underline underline-offset-2" :to="{ name: RouteName.RateCardEdit, params: { id: item.rate_card_id } }">{{ item.rate_card_name }}</RouterLink><Badge variant="secondary">{{ $t(`legacyScheduleCheck.phases.${item.classification}`) }}</Badge><Badge v-if="item.rate_card_archived_at !== null" variant="secondary">{{ $t("pricingSchedulePage.archived") }}</Badge></div><p class="mt-2 text-sm text-gray-600">#{{ item.version_no }} · {{ formatTimestamp(item.effective_from) }}</p><p v-if="item.cancelled_at !== null" class="mt-1 text-xs text-gray-500">{{ $t("legacyScheduleCheck.cancelledAt") }} {{ formatTimestamp(item.cancelled_at) }}</p><p class="mt-1 text-xs text-gray-500">{{ $t("legacyScheduleCheck.boundModels", { count: item.bound_model_count }) }} {{ item.bound_model_ids.map(id => `#${id}`).join(', ') }}</p></article></div>
        <div v-if="result.details.length" class="mt-4 hidden overflow-x-auto md:block"><Table><TableHeader><TableRow><TableHead>{{ $t("legacyScheduleCheck.card") }}</TableHead><TableHead>{{ $t("legacyScheduleCheck.version") }}</TableHead><TableHead>{{ $t("legacyScheduleCheck.phase") }}</TableHead><TableHead>{{ $t("legacyScheduleCheck.effectiveFrom") }}</TableHead><TableHead>{{ $t("legacyScheduleCheck.models") }}</TableHead></TableRow></TableHeader><TableBody><TableRow v-for="item in visibleDetails" :key="item.version_id"><TableCell><RouterLink class="font-medium text-gray-900 underline underline-offset-2" :to="{ name: RouteName.RateCardEdit, params: { id: item.rate_card_id } }">{{ item.rate_card_name }}</RouterLink><Badge v-if="item.rate_card_archived_at !== null" variant="secondary" class="ml-2">{{ $t("pricingSchedulePage.archived") }}</Badge><p class="text-xs text-gray-500">#{{ item.rate_card_id }}</p></TableCell><TableCell>#{{ item.version_no }} <span class="text-xs text-gray-500">({{ item.version_id }})</span><p v-if="item.cancelled_at !== null" class="text-xs text-gray-500">{{ $t("legacyScheduleCheck.cancelledAt") }} {{ formatTimestamp(item.cancelled_at) }}</p></TableCell><TableCell><Badge variant="secondary">{{ $t(`legacyScheduleCheck.phases.${item.classification}`) }}</Badge></TableCell><TableCell>{{ formatTimestamp(item.effective_from) }}</TableCell><TableCell>{{ $t("legacyScheduleCheck.boundModels", { count: item.bound_model_count }) }} <span class="text-xs text-gray-500">{{ item.bound_model_ids.map(id => `#${id}`).join(', ') }}</span></TableCell></TableRow></TableBody></Table></div>
        <div v-if="result.details.length > 20" class="mt-4 flex items-center justify-end gap-2 text-sm"><Button variant="outline" size="sm" :disabled="page <= 1" @click="page--">{{ $t("pricingSchedulePage.previous") }}</Button><span>{{ page }} / {{ totalPages }}</span><Button variant="outline" size="sm" :disabled="page >= totalPages" @click="page++">{{ $t("pricingSchedulePage.next") }}</Button></div>
      </section>
    </template>
  </CrudPageLayout>
</template>
