<script setup lang="ts">
import { useMediaQuery } from "@vueuse/core";
import { ExternalLink, History } from "lucide-vue-next";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Drawer,
  DrawerContent,
  DrawerDescription,
  DrawerFooter,
  DrawerHeader,
  DrawerTitle,
} from "@/components/ui/drawer";
import { useAppI18n } from "@/i18n";
import type { CostAnalysisRequestDetail } from "@/services/types";
import { formatTimestamp } from "@/utils/datetime";
import { formatNumberValue } from "@/utils/number";
import { formatCostPicos } from "../composables/costViewModel";
import {
  costComparisonReasonLabel,
  costComparisonStateLabel,
  costContextStateLabel,
  costGapLabel,
  costModelKindLabel,
  costRatingStatusLabel,
  costReportedProfileLabel,
  costReportedStateLabel,
  costRequestStatusLabel,
  costUsageBillabilityLabel,
  costUsageCompletenessLabel,
  costUsageEvidenceLabel,
  costUsageFinalityLabel,
  costUsageLabel,
} from "../composables/costLabels";
import {
  buildProviderSourceLocation,
  buildRecordCostLocation,
} from "../composables/costContextLinks";

const props = defineProps<{
  open: boolean;
  request: CostAnalysisRequestDetail | null;
}>();

const emit = defineEmits<{
  close: [];
}>();

const { t, locale } = useAppI18n();
const isDesktop = useMediaQuery("(min-width: 768px)");

function display(value: string | number | null | undefined): string {
  return value === null || value === undefined || value === ""
    ? t("common.notAvailable")
    : String(value);
}

function snapshotUnavailable(name: string | null): string {
  return `${display(name)} · ${t("costPage.detail.contextUnavailable")}`;
}
</script>

<template>
  <Drawer :open="open" :direction="isDesktop ? 'right' : 'bottom'" @update:open="(value) => !value && emit('close')">
    <DrawerContent class="flex max-h-[92dvh] flex-col overflow-hidden data-[vaul-drawer-direction=right]:h-full data-[vaul-drawer-direction=right]:max-h-full data-[vaul-drawer-direction=right]:w-[92vw] data-[vaul-drawer-direction=right]:max-w-3xl">
      <DrawerHeader class="border-b border-gray-100 px-4 py-4 text-left sm:px-6">
        <DrawerTitle>{{ t("costPage.detail.title") }}</DrawerTitle>
        <DrawerDescription v-if="request" class="break-all font-mono text-xs">{{ request.request_id }}</DrawerDescription>
      </DrawerHeader>
      <div v-if="request" class="min-h-0 flex-1 space-y-4 overflow-y-auto px-4 py-4 sm:px-6">
        <section class="rounded-lg border border-gray-200 p-4">
          <h3 class="text-sm font-semibold text-gray-900">{{ t("costPage.detail.identity") }}</h3>
          <dl class="mt-3 grid grid-cols-1 gap-3 text-sm sm:grid-cols-2">
            <div><dt class="text-xs text-gray-500">{{ t("costPage.requests.status") }}</dt><dd class="mt-1"><Badge variant="outline">{{ costRequestStatusLabel(request.request_status, t) }}</Badge></dd></div>
            <div><dt class="text-xs text-gray-500">{{ t("costPage.detail.costEvent") }}</dt><dd class="mt-1 text-gray-900">{{ formatTimestamp(request.cost_event_at, locale) }}</dd></div>
            <div>
              <dt class="text-xs text-gray-500">{{ t("costPage.filter.apiKey") }}</dt>
              <dd class="mt-1 break-words text-gray-900">{{ request.api_key_name }} · {{ request.api_key_prefix }}…{{ request.api_key_last4 }} · #{{ request.api_key_id }}</dd>
              <p class="mt-1 text-[11px] text-gray-400">{{ t("costPage.detail.snapshotEvidence") }}</p>
            </div>
            <div>
              <dt class="text-xs text-gray-500">{{ t("costPage.filter.provider") }}</dt>
              <dd class="mt-1 text-gray-900">
                <RouterLink v-if="request.provider_exists && request.provider_id" :to="{ name: 'ProviderEdit', params: { id: request.provider_id } }" class="inline-flex items-center gap-1 underline underline-offset-4 hover:text-gray-600">
                  {{ display(request.provider_name) }} · #{{ request.provider_id }} <ExternalLink class="h-3 w-3" />
                </RouterLink>
                <span v-else>{{ snapshotUnavailable(request.provider_name) }}</span>
              </dd>
            </div>
            <div>
              <dt class="text-xs text-gray-500">{{ t("costPage.filter.model") }}</dt>
              <dd class="mt-1 text-gray-900">
                <RouterLink v-if="request.model_exists && request.model_id" :to="{ name: 'ModelEdit', params: { id: request.model_id } }" class="inline-flex items-center gap-1 underline underline-offset-4 hover:text-gray-600">
                  {{ display(request.model_name) }} · #{{ request.model_id }} <ExternalLink class="h-3 w-3" />
                </RouterLink>
                <span v-else>{{ snapshotUnavailable(request.model_name) }}</span>
              </dd>
            </div>
            <div>
              <dt class="text-xs text-gray-500">{{ t("costPage.filter.source") }}</dt>
              <dd class="mt-1 text-gray-900">
                <RouterLink v-if="request.provider_exists && request.provider_id && request.source_exists && request.source_id" :to="buildProviderSourceLocation(request.provider_id, request.source_id)" class="inline-flex items-center gap-1 underline underline-offset-4 hover:text-gray-600">
                  {{ display(request.source_name) }} · #{{ request.source_id }} <ExternalLink class="h-3 w-3" />
                </RouterLink>
                <span v-else>{{ snapshotUnavailable(request.source_name) }}</span>
              </dd>
            </div>
            <div><dt class="text-xs text-gray-500">{{ t("costPage.detail.protocol") }}</dt><dd class="mt-1 font-mono text-xs text-gray-900">{{ request.downstream_protocol }} → {{ display(request.upstream_protocol) }}</dd></div>
            <div><dt class="text-xs text-gray-500">{{ t("costPage.filter.modelKind") }}</dt><dd class="mt-1 text-gray-900">{{ costModelKindLabel(request.model_kind, t) }}</dd></div>
          </dl>
        </section>

        <section class="rounded-lg border border-gray-200 p-4">
          <h3 class="text-sm font-semibold text-gray-900">{{ t("costPage.detail.localCost") }}</h3>
          <dl class="mt-3 grid grid-cols-1 gap-3 text-sm sm:grid-cols-2">
            <div><dt class="text-xs text-gray-500">{{ t("costPage.requests.rating") }}</dt><dd class="mt-1 text-gray-900">{{ costRatingStatusLabel(request.local_cost.rating_status, t) }}</dd></div>
            <div><dt class="text-xs text-gray-500">{{ t("costPage.detail.revision") }}</dt><dd class="mt-1 font-mono text-gray-900">{{ request.local_cost.source_cost_fact_revision }}</dd></div>
            <div><dt class="text-xs text-gray-500">{{ t("costPage.detail.calculated") }}</dt><dd class="mt-1 font-mono text-gray-900">{{ formatCostPicos(request.local_cost.calculated_amount_picos, request.local_cost.currency_code) ?? t("common.notAvailable") }}</dd></div>
            <div><dt class="text-xs text-gray-500">{{ t("costPage.detail.knownSubtotal") }}</dt><dd class="mt-1 font-mono text-gray-900">{{ formatCostPicos(request.local_cost.known_subtotal_amount_picos, request.local_cost.currency_code) ?? t("common.notAvailable") }}</dd></div>
            <div><dt class="text-xs text-gray-500">{{ t("costPage.detail.contextState") }}</dt><dd class="mt-1 text-gray-900">{{ costContextStateLabel(request.local_cost.context_state, t) }}</dd></div>
            <div>
              <dt class="text-xs text-gray-500">{{ t("costPage.detail.rateCard") }}</dt>
              <dd class="mt-1 font-mono text-gray-900">
                <RouterLink v-if="request.local_cost.rate_card_exists && request.local_cost.rate_card_id" :to="{ name: 'RateCardEdit', params: { id: request.local_cost.rate_card_id } }" class="inline-flex items-center gap-1 underline underline-offset-4 hover:text-gray-600">
                  #{{ request.local_cost.rate_card_id }} / #{{ display(request.local_cost.rate_card_version_id) }} · v{{ display(request.local_cost.rate_card_version_number) }} <ExternalLink class="h-3 w-3" />
                </RouterLink>
                <span v-else>{{ t("costPage.detail.contextUnavailable") }}</span>
              </dd>
            </div>
            <div><dt class="text-xs text-gray-500">{{ t("costPage.detail.promotion") }}</dt><dd class="mt-1 font-mono text-gray-900">{{ request.local_cost.promotion_id === null ? t("common.notAvailable") : `#${request.local_cost.promotion_id}` }}</dd></div>
          </dl>
        </section>

        <section class="rounded-lg border border-gray-200 p-4">
          <h3 class="text-sm font-semibold text-gray-900">{{ t("costPage.reported.title") }}</h3>
          <dl class="mt-3 grid grid-cols-1 gap-3 text-sm sm:grid-cols-2">
            <div><dt class="text-xs text-gray-500">{{ t("costPage.detail.reportedProfile") }}</dt><dd class="mt-1 text-gray-900">{{ costReportedProfileLabel(request.reported_cost.profile, t) }}</dd></div>
            <div><dt class="text-xs text-gray-500">{{ t("costPage.detail.reportedState") }}</dt><dd class="mt-1 text-gray-900">{{ costReportedStateLabel(request.reported_cost.state, t) }}</dd></div>
            <div><dt class="text-xs text-gray-500">{{ t("costPage.detail.reportedAmount") }}</dt><dd class="mt-1 font-mono text-gray-900">{{ formatCostPicos(request.reported_cost.reported_amount_picos, request.reported_cost.currency_code) ?? t("common.notAvailable") }}</dd></div>
            <div><dt class="text-xs text-gray-500">{{ t("costPage.reported.difference") }}</dt><dd class="mt-1 font-mono text-gray-900">{{ formatCostPicos(request.reported_comparison.difference_amount_picos, request.local_cost.currency_code) ?? t("common.notAvailable") }}</dd></div>
            <div class="sm:col-span-2"><dt class="text-xs text-gray-500">{{ t("costPage.detail.comparison") }}</dt><dd class="mt-1 text-gray-900">{{ costComparisonStateLabel(request.reported_comparison.state, t) }} · {{ costComparisonReasonLabel(request.reported_comparison.reason, t) }}</dd></div>
          </dl>
        </section>

        <section class="rounded-lg border border-gray-200 p-4">
          <h3 class="text-sm font-semibold text-gray-900">{{ t("costPage.usage.title") }}</h3>
          <dl class="mt-3 grid grid-cols-1 gap-2 text-xs sm:grid-cols-3">
            <div class="rounded-md bg-gray-50 px-3 py-2"><dt class="text-gray-500">{{ t("costPage.usage.billability") }}</dt><dd class="mt-1 text-gray-900">{{ costUsageBillabilityLabel(request.usage_billability, t) }}</dd></div>
            <div class="rounded-md bg-gray-50 px-3 py-2"><dt class="text-gray-500">{{ t("costPage.filter.usageCompleteness") }}</dt><dd class="mt-1 text-gray-900">{{ costUsageCompletenessLabel(request.usage_completeness, t) }}</dd></div>
            <div class="rounded-md bg-gray-50 px-3 py-2"><dt class="text-gray-500">{{ t("costPage.filter.usageFinality") }}</dt><dd class="mt-1 text-gray-900">{{ costUsageFinalityLabel(request.usage_finality, t) }}</dd></div>
          </dl>
          <div class="mt-3 grid grid-cols-1 gap-2 sm:grid-cols-2">
            <div v-for="item in request.usage_meters" :key="item.meter" class="rounded-md bg-gray-50 px-3 py-2 text-xs">
              <p class="text-gray-700">{{ costUsageLabel(item.meter, t) }}</p><p class="mt-1 text-gray-900">{{ item.quantity === null ? t("common.notAvailable") : formatNumberValue(item.quantity) }} · {{ costUsageEvidenceLabel(item.source, t) }}</p>
            </div>
            <div v-for="item in request.usage_details" :key="item.detail" class="rounded-md border border-dashed border-gray-200 px-3 py-2 text-xs">
              <p class="text-gray-700">{{ costUsageLabel(item.detail, t) }}</p><p class="mt-1 text-gray-900">{{ item.quantity === null ? t("common.notAvailable") : formatNumberValue(item.quantity) }} · {{ costUsageEvidenceLabel(item.source, t) }}</p>
            </div>
          </div>
        </section>

        <section class="rounded-lg border border-gray-200 p-4">
          <h3 class="text-sm font-semibold text-gray-900">{{ t("costPage.gaps.title") }}</h3>
          <p v-if="!request.gaps.length" class="mt-2 text-sm text-gray-500">{{ t("costPage.gaps.empty") }}</p>
          <div v-else class="mt-3 space-y-2">
            <div v-for="gap in request.gaps" :key="gap.ordinal" class="rounded-md bg-amber-50 px-3 py-2 text-xs text-amber-900">
              <p class="font-medium">{{ costGapLabel(gap.code, t) }}<span v-if="gap.meter"> · {{ costUsageLabel(gap.meter, t) }}</span></p>
              <p v-if="gap.safe_message" class="mt-1 break-words">{{ gap.safe_message }}</p>
            </div>
          </div>
        </section>
      </div>
      <DrawerFooter class="border-t border-gray-100 px-4 py-3 sm:flex-row sm:justify-end sm:px-6">
        <Button v-if="request" as-child variant="outline" class="w-full sm:w-auto">
          <RouterLink :to="buildRecordCostLocation(request.request_id)">
            <History class="h-4 w-4" />
            {{ t("costPage.detail.openRecord") }}
          </RouterLink>
        </Button>
        <Button variant="secondary" class="w-full sm:w-auto" @click="emit('close')">{{ t("common.close") }}</Button>
      </DrawerFooter>
    </DrawerContent>
  </Drawer>
</template>
