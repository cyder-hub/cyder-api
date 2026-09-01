<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, watch } from "vue";
import { useMediaQuery } from "@vueuse/core";
import { ExternalLink, History, Loader2, RotateCcw } from "lucide-vue-next";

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
import { getRequestCostFacts } from "@/services/costFacts";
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
import { useCostSettlementContext } from "../composables/useCostSettlementContext";
import { presentRequestIdentity } from "@/pages/record/composables/requestIdentityPresentation";
import { buildLogicalAvailabilityLocation } from "@/pages/logical-model/composables/logicalOperationsLinks";

const props = defineProps<{
  open: boolean;
  request: CostAnalysisRequestDetail | null;
}>();

const emit = defineEmits<{
  close: [];
}>();

const { t, locale } = useAppI18n();
const isDesktop = useMediaQuery("(min-width: 768px)");
const settlementContext = useCostSettlementContext({ getRequestCostFacts });
const { failed: settlementFailed, loading: settlementLoading, settlement } = settlementContext;
let focusFrame: number | null = null;
const requestedIdentity = computed(() =>
  props.request
    ? presentRequestIdentity(
        props.request.requested_model,
        props.request.logical_model,
      )
    : null,
);

function display(value: string | number | null | undefined): string {
  return value === null || value === undefined || value === ""
    ? t("common.notAvailable")
    : String(value);
}

function snapshotUnavailable(name: string | null): string {
  return `${display(name)} · ${t("costPage.detail.contextUnavailable")}`;
}

function loadSettlement() {
  if (props.open && props.request) void settlementContext.load(props.request.request_id);
}

watch(
  [() => props.open, () => props.request?.request_id],
  ([open, requestId]) => {
    if (open && requestId) void settlementContext.load(requestId);
    else settlementContext.reset();
  },
  { immediate: true },
);
watch(
  () => props.open,
  async (open) => {
    if (focusFrame !== null) cancelAnimationFrame(focusFrame);
    focusFrame = null;
    if (!open) return;
    await nextTick();
    focusFrame = requestAnimationFrame(() => {
      document.getElementById("cost-request-close")?.focus();
      focusFrame = null;
    });
  },
  { immediate: true },
);
onBeforeUnmount(() => {
  settlementContext.reset();
  if (focusFrame !== null) cancelAnimationFrame(focusFrame);
});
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

        <section v-if="requestedIdentity" class="rounded-lg border border-gray-200 p-4">
          <div class="flex flex-wrap items-center justify-between gap-2">
            <h3 class="text-sm font-semibold text-gray-900">{{ t("costPage.detail.requestIdentity") }}</h3>
            <Badge variant="outline" :class="requestedIdentity.state === 'LOGICAL_DELETED' ? 'border-amber-200 bg-amber-50 text-amber-700' : requestedIdentity.state === 'LOGICAL_UNRESOLVED' ? 'border-red-200 bg-red-50 text-red-700' : ''">
              {{ t(`recordPage.identity.states.${requestedIdentity.state}`) }}
            </Badge>
          </div>
          <dl class="mt-3 grid grid-cols-1 gap-3 text-sm sm:grid-cols-2">
            <div><dt class="text-xs text-gray-500">{{ t("costPage.detail.requestedFullName") }}</dt><dd class="mt-1 break-all font-mono text-gray-900">{{ display(requestedIdentity.fullName) }}</dd></div>
            <div><dt class="text-xs text-gray-500">{{ t("costPage.detail.requestedBaseName") }}</dt><dd class="mt-1 break-all font-mono text-gray-900">{{ display(requestedIdentity.baseName) }}</dd></div>
            <div><dt class="text-xs text-gray-500">{{ t("costPage.detail.requestedNamespaceVariant") }}</dt><dd class="mt-1 font-mono text-gray-900">{{ request.requested_model.namespace }} · {{ requestedIdentity.variant }}</dd></div>
            <div><dt class="text-xs text-gray-500">{{ t("costPage.detail.requestedSuffix") }}</dt><dd class="mt-1 font-mono text-gray-900">{{ display(requestedIdentity.suffix) }}</dd></div>
            <div v-if="requestedIdentity.logicalModel" class="sm:col-span-2">
              <dt class="text-xs text-gray-500">{{ t("costPage.detail.logicalSnapshot") }}</dt>
              <dd class="mt-1 font-mono text-gray-900">{{ requestedIdentity.logicalModel.name_snapshot }} · #{{ requestedIdentity.logicalModel.id }} · v{{ requestedIdentity.logicalModel.revision }}</dd>
              <p class="mt-1 text-[11px]" :class="requestedIdentity.logicalModel.exists ? 'text-gray-500' : 'text-amber-700'">
                {{ requestedIdentity.logicalModel.exists ? t("recordPage.identity.current") : t("recordPage.identity.deletedSnapshot") }}
              </p>
            </div>
            <div v-else-if="request.requested_model.namespace === 'LOGICAL'" class="sm:col-span-2 rounded-md border border-red-100 bg-red-50 p-3 text-xs text-red-700">
              {{ t("costPage.detail.unresolvedLogical") }}
            </div>
          </dl>
          <div
            v-if="request.requested_model.namespace === 'LOGICAL'"
            class="mt-3 rounded-md border border-gray-100 bg-gray-50 p-3"
            data-cost-logical-context
          >
            <p class="text-xs leading-5 text-gray-600">
              {{
                request.logical_model?.exists
                  ? t("costPage.detail.currentLogicalHint")
                  : request.logical_model
                    ? t("costPage.detail.deletedLogicalReadOnly")
                    : t("costPage.detail.unresolvedLogicalReadOnly")
              }}
            </p>
            <Button v-if="request.logical_model?.exists" as-child variant="outline" size="sm" class="mt-2 w-full sm:w-auto">
              <RouterLink :to="buildLogicalAvailabilityLocation(request.logical_model.id)">
                <ExternalLink class="h-3.5 w-3.5" />
                {{ t("costPage.detail.openLogical") }}
              </RouterLink>
            </Button>
          </div>
        </section>

        <section class="rounded-lg border border-gray-200 p-4">
          <h3 class="text-sm font-semibold text-gray-900">{{ t("costPage.detail.localCost") }}</h3>
          <dl class="mt-3 grid grid-cols-1 gap-3 text-sm sm:grid-cols-2">
            <div><dt class="text-xs text-gray-500">{{ t("costPage.requests.rating") }}</dt><dd class="mt-1 text-gray-900">{{ costRatingStatusLabel(request.local_cost.rating_status, t) }}</dd></div>
            <div><dt class="text-xs text-gray-500">{{ t("costPage.detail.sourceCalculated") }}</dt><dd class="mt-1 font-mono text-gray-900">{{ formatCostPicos(request.local_cost.calculated_amount_picos, request.local_cost.currency_code) ?? t("common.notAvailable") }}</dd></div>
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
          <div class="flex items-start justify-between gap-3">
            <div>
              <h3 class="text-sm font-semibold text-gray-900">{{ t("costPage.detail.settlementTitle") }}</h3>
              <p class="mt-1 text-xs leading-5 text-gray-500">{{ t("costPage.detail.settlementDescription") }}</p>
            </div>
            <Badge v-if="settlement" variant="outline">{{ t(`recordPage.cost.settlement.status.${settlement.status}`) }}</Badge>
          </div>
          <div v-if="settlementLoading" class="mt-3 flex items-center text-xs text-gray-500" aria-busy="true">
            <Loader2 class="mr-2 h-4 w-4 animate-spin" />{{ t("costPage.detail.settlementLoading") }}
          </div>
          <div v-else-if="settlementFailed" class="mt-3 rounded-md border border-red-200 bg-red-50 p-3 text-xs text-red-700">
            <p>{{ t("costPage.detail.settlementLoadFailed") }}</p>
            <Button size="sm" variant="outline" class="mt-2" @click="loadSettlement"><RotateCcw class="mr-1.5 h-4 w-4" />{{ t("common.retry") }}</Button>
          </div>
          <p v-else-if="!settlement" class="mt-3 text-xs text-gray-500">{{ t("recordPage.cost.settlement.empty") }}</p>
          <dl v-else class="mt-3 grid grid-cols-1 gap-3 text-sm sm:grid-cols-2">
            <div><dt class="text-xs text-gray-500">{{ t("recordPage.cost.fields.settlementSourceAmount") }}</dt><dd class="mt-1 font-mono text-gray-900">{{ formatCostPicos(settlement.source_amount_picos, settlement.source_currency) ?? t("common.notAvailable") }}</dd></div>
            <div><dt class="text-xs text-gray-500">{{ t("recordPage.cost.fields.settlementAccountAmount") }}</dt><dd class="mt-1 font-mono text-gray-900">{{ formatCostPicos(settlement.converted_amount_picos, settlement.account_currency) ?? t("common.notAvailable") }}</dd></div>
            <div><dt class="text-xs text-gray-500">{{ t("recordPage.cost.fields.unknownExposure") }}</dt><dd class="mt-1 font-mono text-gray-900">{{ formatNumberValue(settlement.unknown_exposure_delta) }}</dd></div>
            <div><dt class="text-xs text-gray-500">{{ t("recordPage.cost.fields.settledAt") }}</dt><dd class="mt-1 text-gray-900">{{ formatTimestamp(settlement.created_at, locale) }}</dd></div>
            <div>
              <dt class="text-xs text-gray-500">{{ t("recordPage.cost.fields.creditAccount") }}</dt>
              <dd class="mt-1 text-gray-900"><RouterLink :to="{ name: 'ApiKey', query: { api_key_id: String(settlement.api_key_id) } }" class="inline-flex items-center gap-1 underline underline-offset-4 hover:text-gray-600">{{ t("recordPage.cost.settlement.openCredit", { id: settlement.credit_account_id }) }} <ExternalLink class="h-3 w-3" /></RouterLink></dd>
            </div>
            <div>
              <dt class="text-xs text-gray-500">{{ t("recordPage.cost.fields.fxFact") }}</dt>
              <dd class="mt-1 text-gray-900"><RouterLink :to="{ name: 'FxRate', query: { fact_id: String(settlement.fx_rate_fact_id) }, hash: `#fx-fact-${settlement.fx_rate_fact_id}` }" class="inline-flex items-center gap-1 underline underline-offset-4 hover:text-gray-600">#{{ settlement.fx_rate_fact_id }} <ExternalLink class="h-3 w-3" /></RouterLink></dd>
            </div>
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
        <Button id="cost-request-close" variant="secondary" class="w-full sm:w-auto" @click="emit('close')">{{ t("common.close") }}</Button>
      </DrawerFooter>
    </DrawerContent>
  </Drawer>
</template>
