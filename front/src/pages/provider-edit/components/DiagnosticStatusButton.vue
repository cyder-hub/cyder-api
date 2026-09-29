<template>
  <Popover v-model:open="open">
    <PopoverAnchor as-child>
      <span class="inline-flex" @mouseenter="open = true" @mouseleave="open = false">
        <Button
          variant="ghost"
          size="icon-sm"
          :disabled="disabled || state === 'queued' || state === 'checking'"
          :aria-label="label"
          :data-diagnostic-status="state"
          @focus="open = true"
          @click="emit('run')"
        >
          <Loader2 v-if="state === 'checking'" class="h-4 w-4 animate-spin text-blue-600" />
          <Clock3 v-else-if="state === 'queued'" class="h-4 w-4 text-amber-600" />
          <CircleCheck v-else-if="state === 'success'" class="h-4 w-4 text-emerald-600" />
          <CircleX v-else-if="state === 'error'" class="h-4 w-4 text-red-600" />
          <CircleMinus v-else-if="state === 'skipped'" class="h-4 w-4 text-gray-400" />
          <Activity v-else class="h-4 w-4 text-gray-500" />
        </Button>
      </span>
    </PopoverAnchor>
    <PopoverTrigger v-if="state !== 'unchecked'" as-child>
      <Button variant="ghost" size="icon-sm" class="hidden [@media(hover:none)]:inline-flex" :aria-label="$t('providerEditPage.diagnostics.resultDetails')">
        <Info class="h-4 w-4" />
      </Button>
    </PopoverTrigger>
    <PopoverContent align="end" class="max-h-[70dvh] w-72 space-y-2 overflow-y-auto text-xs" @open-auto-focus.prevent @mouseenter="open = true" @mouseleave="open = false">
      <p class="font-medium text-gray-900">{{ label }}</p>
      <p class="text-gray-600">{{ statusLabel }}</p>
      <dl v-if="details" class="space-y-1 text-gray-600">
        <div v-if="details.caseId" class="flex justify-between gap-3"><dt>{{ $t('recordV2.diagnosticCase') }}</dt><dd class="text-right">{{ $t(`providerEditPage.diagnostics.case.${details.caseId}`) }}</dd></div>
        <div v-if="details.api" class="flex justify-between gap-3"><dt>{{ $t('providerEditPage.diagnostics.api') }}</dt><dd class="truncate font-mono">{{ details.api }}</dd></div>
        <div v-if="details.credential" class="flex justify-between gap-3"><dt>{{ $t('providerEditPage.diagnostics.credential') }}</dt><dd class="truncate">{{ details.credential }}</dd></div>
        <div v-if="details.elapsedMs !== undefined" class="flex justify-between gap-3"><dt>{{ $t('providerEditPage.diagnostics.elapsed') }}</dt><dd>{{ details.elapsedMs }} ms</dd></div>
        <div v-if="details.result?.input_tokens != null" class="flex justify-between gap-3"><dt>{{ $t('providerEditPage.diagnostics.inputTokens') }}</dt><dd>{{ details.result.input_tokens }}</dd></div>
        <div v-if="details.result?.output_tokens != null" class="flex justify-between gap-3"><dt>{{ $t('providerEditPage.diagnostics.outputTokens') }}</dt><dd>{{ details.result.output_tokens }}</dd></div>
        <div v-if="details.result" class="flex justify-between gap-3"><dt>{{ $t('providerEditPage.diagnostics.cost') }}</dt><dd class="text-right font-mono">{{ costSummary }}</dd></div>
        <div v-if="details.result" class="flex justify-between gap-3"><dt>{{ $t('providerEditPage.diagnostics.assertionStatus') }}</dt><dd>{{ $t(`providerEditPage.diagnostics.assertion.${details.result.assertion_status}`) }}</dd></div>
        <div v-if="details.result" class="flex justify-between gap-3"><dt>{{ $t('providerEditPage.diagnostics.billingConfirmation') }}</dt><dd>{{ $t(details.result.billing_confirmed ? 'providerEditPage.diagnostics.confirmed' : 'providerEditPage.diagnostics.unconfirmed') }}</dd></div>
      </dl>
      <p v-if="details?.message" class="break-words text-red-600">{{ details.message }}</p>
      <div v-if="details?.result?.request_ids.length" class="flex flex-wrap gap-1">
        <RouterLink v-for="requestId in details.result.request_ids" :key="requestId" class="break-all text-blue-700 underline" :to="{ name: RouteName.Record, query: { request_id: requestId, record_tab: 'overview' } }">{{ requestId }}</RouterLink>
      </div>
    </PopoverContent>
  </Popover>
</template>

<script setup lang="ts">
import { RouteName } from "@/router/route-names";
import { computed, ref } from "vue";
import { RouterLink } from "vue-router";
import { useI18n } from "vue-i18n";
import { Activity, CircleCheck, CircleMinus, CircleX, Clock3, Info, Loader2 } from "lucide-vue-next";
import { Button } from "@/components/ui/button";
import { Popover, PopoverAnchor, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { formatDiagnosticPicos } from "../composables/diagnosticViewModel";
import type { QuickDiagnosticDisplay } from "../types";

const props = defineProps<{
  state: QuickDiagnosticDisplay["status"];
  label: string;
  disabled?: boolean;
  details?: QuickDiagnosticDisplay;
}>();
const emit = defineEmits<{ run: [] }>();
const { t: $t } = useI18n();
const open = ref(false);
const statusLabel = computed(() => $t(`providerEditPage.diagnostics.status.${props.state}`));
const costSummary = computed(() => {
  const result = props.details?.result;
  if (!result) return $t("common.notAvailable");
  const known = result.known_costs.map((cost) => formatDiagnosticPicos(cost.amount_picos, cost.currency)).join(" · ") || $t("common.notAvailable");
  return result.unknown_cost_request_count
    ? `${known} · ${$t("providerEditPage.diagnostics.unknownCost", { count: result.unknown_cost_request_count })}`
    : known;
});
</script>
