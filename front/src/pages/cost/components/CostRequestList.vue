<script setup lang="ts">
import { Eye, Loader2 } from "lucide-vue-next";

import SectionHeader from "@/components/SectionHeader.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import { useAppI18n } from "@/i18n";
import type {
  CostAnalysisRequestDetail,
  CostAnalysisRequestsResponse,
} from "@/services/types";
import { formatTimestamp } from "@/utils/datetime";
import { formatNumberValue } from "@/utils/number";
import { formatCostPicos } from "../composables/costViewModel";
import {
  costRatingStatusLabel,
  costRequestStatusLabel,
} from "../composables/costLabels";
import { presentRequestIdentity } from "@/pages/record/composables/requestIdentityPresentation";
import type { RequestIdentityState } from "@/pages/record/composables/requestIdentityPresentation";

const props = defineProps<{
  response: CostAnalysisRequestsResponse | null;
  loading: boolean;
  error: string | null;
  currentCursor?: string;
}>();

const emit = defineEmits<{
  retry: [];
  open: [request: CostAnalysisRequestDetail];
  first: [];
  next: [cursor: string];
}>();

const { t, locale } = useAppI18n();

function requestIdentity(item: CostAnalysisRequestDetail) {
  return presentRequestIdentity(item.requested_model, item.logical_model);
}

function identityClass(state: RequestIdentityState): string {
  if (state === "LOGICAL_CURRENT") return "border-emerald-200 bg-emerald-50 text-emerald-700";
  if (state === "LOGICAL_DELETED") return "border-amber-200 bg-amber-50 text-amber-700";
  if (state === "LOGICAL_UNRESOLVED") return "border-red-200 bg-red-50 text-red-700";
  return "border-gray-200 bg-gray-50 text-gray-600";
}

function contextLabel(item: CostAnalysisRequestDetail): string {
  return [item.provider_name, item.model_public_name, item.channel_type, item.api_id]
    .filter((value): value is string => Boolean(value))
    .join(" / ") || t("common.notAvailable");
}

function localCost(item: CostAnalysisRequestDetail): string {
  const amount =
    item.local_cost.calculated_amount_picos ??
    item.local_cost.known_subtotal_amount_picos;
  return formatCostPicos(amount, item.local_cost.currency_code) ?? t("common.notAvailable");
}

function ratingClass(status: CostAnalysisRequestDetail["local_cost"]["rating_status"]): string {
  if (status === "RATED") return "border-emerald-200 bg-emerald-50 text-emerald-700";
  if (status === "PARTIALLY_RATED") return "border-amber-200 bg-amber-50 text-amber-700";
  if (status === "RATING_FAILED") return "border-red-200 bg-red-50 text-red-700";
  return "border-gray-200 bg-gray-50 text-gray-700";
}
</script>

<template>
  <section class="space-y-3" aria-labelledby="cost-requests-title">
    <SectionHeader id="cost-requests-title" :title="t('costPage.requests.title')" />
    <div v-if="loading" class="flex items-center justify-center rounded-xl border border-dashed border-gray-200 bg-white py-12 text-sm text-gray-500">
      <Loader2 class="mr-2 h-4 w-4 animate-spin" />
      {{ t("costPage.requests.loading") }}
    </div>
    <div v-else-if="error" class="rounded-xl border border-red-200 bg-red-50 p-4">
      <p class="text-sm text-red-700" role="alert">{{ error }}</p>
      <Button variant="outline" class="mt-3" @click="emit('retry')">{{ t("common.retry") }}</Button>
    </div>
    <div v-else-if="response && !response.items.length" class="rounded-xl border border-dashed border-gray-200 bg-white px-4 py-10 text-center text-sm text-gray-500">
      {{ t("costPage.requests.empty") }}
    </div>
    <template v-else-if="response">
      <div class="space-y-3 md:hidden">
        <article v-for="item in response.items" :key="item.request_record_id" class="rounded-xl border border-gray-200 bg-white p-4">
          <div class="flex items-start justify-between gap-3">
            <div class="min-w-0">
              <p class="truncate font-mono text-xs font-medium text-gray-900">{{ item.request_id }}</p>
              <p class="mt-1 text-xs text-gray-500">{{ formatTimestamp(item.cost_event_at, locale) }}</p>
            </div>
            <Badge variant="outline">{{ costRequestStatusLabel(item.request_status, t) }}</Badge>
          </div>
          <div class="mt-3 flex flex-wrap items-center gap-1.5">
            <span class="break-all font-mono text-xs text-gray-800">{{ requestIdentity(item).fullName || t("common.notAvailable") }}</span>
            <Badge variant="outline" :class="identityClass(requestIdentity(item).state)">{{ t(`recordPage.identity.states.${requestIdentity(item).state}`) }}</Badge>
          </div>
          <p class="mt-3 break-words text-sm text-gray-700">{{ contextLabel(item) }}</p>
          <div class="mt-3 flex flex-wrap items-center gap-2">
            <Badge :class="ratingClass(item.local_cost.rating_status)">{{ costRatingStatusLabel(item.local_cost.rating_status, t) }}</Badge>
            <span class="font-mono text-xs text-gray-700">{{ localCost(item) }}</span>
            <Badge v-if="item.gaps.length" class="border-amber-200 bg-amber-50 text-amber-700">
              {{ t("costPage.requests.gapCount", { count: item.gaps.length }) }}
            </Badge>
          </div>
          <Button variant="outline" class="mt-4 w-full" @click="emit('open', item)">
            <Eye class="h-4 w-4" />
            {{ t("costPage.requests.inspect") }}
          </Button>
        </article>
      </div>

      <div class="hidden overflow-hidden rounded-xl border border-gray-200 bg-white md:block">
        <Table scroll container-class="h-auto max-h-[32rem]">
          <TableHeader sticky>
            <TableRow class="bg-gray-50/80 hover:bg-gray-50/80">
              <TableHead>{{ t("costPage.requests.request") }}</TableHead>
              <TableHead>{{ t("costPage.requests.context") }}</TableHead>
              <TableHead>{{ t("costPage.requests.status") }}</TableHead>
              <TableHead>{{ t("costPage.requests.rating") }}</TableHead>
              <TableHead>{{ t("costPage.requests.knownCost") }}</TableHead>
              <TableHead>{{ t("costPage.requests.gaps") }}</TableHead>
              <TableHead class="text-right">{{ t("common.actions") }}</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            <TableRow v-for="item in response.items" :key="item.request_record_id">
              <TableCell class="max-w-56 align-top">
                <div class="flex min-w-0 flex-wrap items-center gap-1.5">
                  <p class="truncate font-mono text-xs text-gray-900">{{ requestIdentity(item).fullName || t("common.notAvailable") }}</p>
                  <Badge variant="outline" :class="identityClass(requestIdentity(item).state)">{{ t(`recordPage.identity.states.${requestIdentity(item).state}`) }}</Badge>
                </div>
                <p class="mt-1 truncate font-mono text-[11px] text-gray-500" :title="item.request_id">{{ item.request_id }}</p>
                <p class="mt-1 text-xs text-gray-500">{{ formatTimestamp(item.cost_event_at, locale) }}</p>
                <p class="mt-1 text-[11px] text-gray-400">{{ item.downstream_protocol }} → {{ item.upstream_protocol ?? "—" }}</p>
              </TableCell>
              <TableCell class="max-w-64 align-top"><p class="break-words text-sm text-gray-800">{{ contextLabel(item) }}</p><p class="mt-1 text-xs text-gray-500">{{ item.api_key_name }} · {{ item.api_key_prefix }}…{{ item.api_key_last4 }}</p></TableCell>
              <TableCell class="align-top"><Badge variant="outline">{{ costRequestStatusLabel(item.request_status, t) }}</Badge></TableCell>
              <TableCell class="align-top"><Badge :class="ratingClass(item.local_cost.rating_status)">{{ costRatingStatusLabel(item.local_cost.rating_status, t) }}</Badge></TableCell>
              <TableCell class="align-top font-mono text-xs text-gray-900">{{ localCost(item) }}</TableCell>
              <TableCell class="align-top">{{ formatNumberValue(item.gaps.length) }}</TableCell>
              <TableCell class="text-right align-top">
                <Button size="icon-sm" variant="ghost" :aria-label="t('costPage.requests.inspect')" @click="emit('open', item)"><Eye class="h-4 w-4" /></Button>
              </TableCell>
            </TableRow>
          </TableBody>
        </Table>
      </div>

      <div class="flex flex-col-reverse gap-2 sm:flex-row sm:justify-end">
        <Button variant="outline" class="w-full sm:w-auto" :disabled="!currentCursor" @click="emit('first')">{{ t("costPage.requests.firstPage") }}</Button>
        <Button variant="outline" class="w-full sm:w-auto" :disabled="!response.next_cursor" @click="response.next_cursor && emit('next', response.next_cursor)">{{ t("costPage.requests.nextPage") }}</Button>
      </div>
    </template>
  </section>
</template>
