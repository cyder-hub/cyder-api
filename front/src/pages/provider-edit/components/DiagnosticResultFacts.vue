<script setup lang="ts">
import { formatSeconds } from "@/utils/exactAmounts";
import { computed } from "vue";
import { RouterLink } from "vue-router";
import { useI18n } from "vue-i18n";
import { RouteName } from "@/router/route-names";
import type { DiagnosticExecutionStatus, ModelDiagnosticCaseResult } from "@/services/types";
import { diagnosticResultFacts } from "../composables/diagnosticViewModel";

const props = defineProps<{
  status?: DiagnosticExecutionStatus;
  result?: ModelDiagnosticCaseResult | null;
}>();
const { t } = useI18n();
const facts = computed(() => diagnosticResultFacts(props.status, props.result));
const key = "providerEditPage.diagnostics";
const cost = computed(() => {
  const { knownCosts, costStatus, unknownCostRequestCount } = facts.value;
  const amounts = knownCosts.length ? knownCosts.join(" · ") : t(key + ".costStatus." + costStatus);
  return unknownCostRequestCount
    ? [amounts, t(key + ".unknownCost", { count: unknownCostRequestCount })].join(" · ")
    : amounts;
});
</script>

<template>
  <div class="space-y-3" data-diagnostic-facts>
    <dl class="grid grid-cols-1 gap-x-5 gap-y-2 text-xs text-gray-600 sm:grid-cols-2">
      <div><dt class="text-gray-500">{{ t(`${key}.executionStage`) }}</dt><dd>{{ t(`${key}.stage.${facts.stage}`) }}</dd></div>
      <div :data-diagnostic-receipt="facts.receipt"><dt class="text-gray-500">{{ t(`${key}.executionReceipt`) }}</dt><dd>{{ t(`${key}.receipt.${facts.receipt}`) }}</dd></div>
      <div :data-diagnostic-dispatch="facts.dispatch"><dt class="text-gray-500">{{ t(`${key}.upstreamDispatch`) }}</dt><dd>{{ t(`${key}.unknownFact`) }}</dd></div>
      <div><dt class="text-gray-500">{{ t(`${key}.requestStatuses`) }}</dt><dd>{{ facts.requestStatuses.map(value => t(`${key}.requestOutcome.${value}`)).join(' · ') }}</dd></div>
      <div :data-diagnostic-assertion="facts.assertion"><dt class="text-gray-500">{{ t(`${key}.assertionStatus`) }}</dt><dd>{{ t(`${key}.assertion.${facts.assertion}`) }}</dd></div>
      <div data-diagnostic-persistence><dt class="text-gray-500">{{ t(`${key}.persistenceStatuses`) }}</dt><dd>{{ facts.persistenceStatuses.map(value => t(`${key}.persistence.${value}`)).join(' · ') }}</dd></div>
      <div :data-diagnostic-billing="facts.billing"><dt class="text-gray-500">{{ t(`${key}.billingConfirmation`) }}</dt><dd>{{ t(`${key}.billing.${facts.billing}`) }}</dd></div>
      <div :data-diagnostic-cost-status="facts.costStatus">
        <dt class="text-gray-500">{{ t(key + '.cost') }}</dt>
        <dd class="break-words">{{ cost }}</dd>
        <dd v-for="reason in facts.costExemptions" :key="reason" class="text-gray-500">{{ t(key + '.costExemption.' + reason) }}</dd>
      </div>
      <div v-if="facts.receipt === 'RECEIVED'">
        <dt class="text-gray-500">{{ t(key + '.wallet') }}</dt>
        <dd>{{ t(key + '.costStatus.NOT_APPLICABLE') }}</dd>
      </div>
      <div v-if="facts.inputTokens !== null"><dt class="text-gray-500">{{ t(`${key}.inputTokens`) }}</dt><dd>{{ facts.inputTokens }}</dd></div>
      <div v-if="facts.outputTokens !== null"><dt class="text-gray-500">{{ t(`${key}.outputTokens`) }}</dt><dd>{{ facts.outputTokens }}</dd></div>
      <div v-if="facts.elapsedMs !== null"><dt class="text-gray-500">{{ t(`${key}.elapsed`) }}</dt><dd>{{ formatSeconds(Math.round(facts.elapsedMs)) }} s</dd></div>
    </dl>
    <p v-if="facts.receipt === 'UNKNOWN'" class="text-xs text-gray-600">{{ t(`${key}.unknownReceiptMeaning`) }}</p>
    <div v-if="facts.requestIds.length" class="flex flex-wrap gap-2">
      <RouterLink v-for="(requestId, index) in facts.requestIds" :key="requestId" class="text-xs underline" :to="{ name: RouteName.Record, query: { request_id: requestId, record_tab: 'overview' } }" data-diagnostic-request>{{ t(`${key}.viewRequest`, { index: index + 1 }) }}</RouterLink>
    </div>
  </div>
</template>
