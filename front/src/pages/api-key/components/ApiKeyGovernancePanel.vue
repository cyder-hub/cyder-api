<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import { Activity, ExternalLink, Gauge, Shield } from "lucide-vue-next";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { buildLogicalAvailabilityLocation } from "@/pages/logical-model/composables/logicalOperationsLinks";
import { formatTimestamp } from "@/utils/datetime";
import type {
  ApiKeyDetail,
  ApiKeyRuntimeSnapshot,
  LogicalModelDetail,
} from "@/services/types";
import {
  actionLabel,
  buildApiKeyGovernanceItems,
  buildRuntimeRejectionView,
  lifecycleLabel,
  runtimeRejectionBadgeClass,
  scopeLabel,
} from "../composables/useApiKeyDetail";
import {
  aclRuleTarget,
  defaultActionExplanation,
  logicalAclRuleSummary,
} from "../composables/apiKeyAclViewModel";

const props = defineProps<{
  detail: ApiKeyDetail;
  runtime: ApiKeyRuntimeSnapshot;
  providerNameById: Map<number, string>;
  modelNameById: Map<number, string>;
  logicalModels: LogicalModelDetail[];
}>();

const { t } = useI18n();

const governanceItems = computed(() => buildApiKeyGovernanceItems(props.detail, t));
const runtimeRejection = computed(() =>
  buildRuntimeRejectionView(props.detail, props.runtime, t),
);
const logicalModelById = computed(
  () =>
    new Map(
      props.logicalModels.map((item) => [item.logical_model.id, item] as const),
    ),
);
</script>

<template>
  <div class="space-y-6">
    <section class="space-y-3">
      <div class="flex items-center gap-2">
        <Shield class="h-4 w-4 text-gray-400" />
        <h3 class="text-base font-semibold text-gray-900">
          {{ t("apiKeyPage.sections.identityTitle") }}
        </h3>
      </div>
      <dl class="grid grid-cols-1 gap-px overflow-hidden rounded-lg border border-gray-200 bg-gray-100 sm:grid-cols-2">
        <div class="bg-white px-3 py-3">
          <dt class="text-xs uppercase tracking-wide text-gray-500">
            {{ t("apiKeyPage.table.status") }}
          </dt>
          <dd class="mt-1 text-sm font-medium text-gray-900">
            {{ lifecycleLabel(detail, t) }}
          </dd>
        </div>
        <div class="bg-white px-3 py-3">
          <dt class="text-xs uppercase tracking-wide text-gray-500">
            {{ t("apiKeyPage.table.defaultAction") }}
          </dt>
          <dd class="mt-1 text-sm font-medium text-gray-900">
            {{ actionLabel(detail.default_action, t) }}
          </dd>
          <p class="mt-1 text-xs leading-5 text-gray-500">
            {{ defaultActionExplanation(detail.default_action, t) }}
          </p>
        </div>
        <div class="bg-white px-3 py-3">
          <dt class="text-xs uppercase tracking-wide text-gray-500">
            {{ t("apiKeyPage.table.createdAt") }}
          </dt>
          <dd class="mt-1 text-sm text-gray-900">
            {{ formatTimestamp(detail.created_at) || t("common.notAvailable") }}
          </dd>
        </div>
        <div class="bg-white px-3 py-3">
          <dt class="text-xs uppercase tracking-wide text-gray-500">
            {{ t("apiKeyPage.table.updatedAt") }}
          </dt>
          <dd class="mt-1 text-sm text-gray-900">
            {{ formatTimestamp(detail.updated_at) || t("common.notAvailable") }}
          </dd>
        </div>
        <div class="bg-white px-3 py-3 sm:col-span-2">
          <dt class="text-xs uppercase tracking-wide text-gray-500">
            {{ t("apiKeyPage.table.description") }}
          </dt>
          <dd class="mt-1 text-sm text-gray-900">
            {{ detail.description || t("common.notAvailable") }}
          </dd>
        </div>
      </dl>
    </section>

    <section class="space-y-3 border-t border-gray-100 pt-6">
      <div class="flex items-center gap-2">
        <Gauge class="h-4 w-4 text-gray-400" />
        <h3 class="text-base font-semibold text-gray-900">
          {{ t("apiKeyPage.sections.governanceTitle") }}
        </h3>
      </div>

      <dl class="grid grid-cols-1 gap-px overflow-hidden rounded-lg border border-gray-200 bg-gray-100 sm:grid-cols-2">
        <div
          v-for="item in governanceItems"
          :key="item.key"
          class="bg-white px-3 py-3"
        >
          <dt class="text-xs uppercase tracking-wide text-gray-500">
            {{ item.label }}
          </dt>
          <dd class="mt-1 text-sm text-gray-900">
            {{ item.value }}
          </dd>
        </div>
      </dl>
    </section>

    <section class="space-y-3 border-t border-gray-100 pt-6">
      <div class="flex items-center gap-2">
        <Shield class="h-4 w-4 text-gray-400" />
        <h3 class="text-base font-semibold text-gray-900">
          {{ t("apiKeyPage.sections.aclTitle") }}
        </h3>
      </div>

      <p class="rounded-lg border border-gray-200 bg-gray-50 px-3 py-2 text-xs leading-5 text-gray-600">
        {{ defaultActionExplanation(detail.default_action, t) }}
      </p>

      <div
        v-if="!detail.acl_rules.length"
        class="rounded-lg border border-dashed border-gray-200 px-4 py-6 text-sm text-gray-500"
      >
        {{ t("apiKeyPage.noRules") }}
      </div>

      <div v-else class="space-y-3">
        <div
          v-for="rule in detail.acl_rules"
          :key="rule.rule_order"
          class="rounded-lg bg-gray-50/70 px-4 py-3"
        >
          <div class="flex flex-wrap items-center gap-2">
            <Badge variant="outline" class="text-[11px]">
              {{ actionLabel(rule.effect, t) }}
            </Badge>
            <Badge variant="secondary" class="text-[11px]">
              {{ scopeLabel(rule.target_kind, t) }}
            </Badge>
            <Badge
              :class="
                rule.is_enabled
                  ? 'border border-gray-200 bg-white text-gray-600'
                  : 'border border-gray-200 bg-gray-100 text-gray-400'
              "
              class="text-[11px]"
            >
              {{
                rule.is_enabled
                  ? t("apiKeyPage.rule.enabled")
                  : t("apiKeyPage.rule.disabled")
              }}
            </Badge>
          </div>
          <p class="mt-2 text-sm text-gray-900">
            {{
              aclRuleTarget(
                rule,
                providerNameById,
                modelNameById,
                logicalModelById,
                t,
              )
            }}
          </p>
          <p
            v-if="logicalAclRuleSummary(rule, logicalModelById, t)"
            class="mt-1 text-xs leading-5 text-gray-500"
          >
            {{ logicalAclRuleSummary(rule, logicalModelById, t) }}
          </p>
          <Button
            v-if="rule.target_kind === 'LOGICAL_MODEL' && rule.logical_model_id && logicalModelById.has(rule.logical_model_id)"
            as-child
            variant="outline"
            size="sm"
            class="mt-2 w-full sm:w-auto"
          >
            <RouterLink :to="buildLogicalAvailabilityLocation(rule.logical_model_id, detail.id)">
              <Activity class="h-3.5 w-3.5" />
              {{ t("apiKeyPage.actions.explainLogicalAcl") }}
              <ExternalLink class="h-3.5 w-3.5" />
            </RouterLink>
          </Button>
          <p
            v-else-if="rule.target_kind === 'LOGICAL_MODEL' && rule.logical_model_id"
            class="mt-2 text-xs leading-5 text-amber-700"
          >
            {{ t("apiKeyPage.rule.logicalUnavailable") }}
          </p>
          <p class="mt-1 text-xs text-gray-500">
            {{ t("apiKeyPage.rule.priority", { value: rule.rule_order }) }}
          </p>
          <p v-if="rule.note" class="mt-2 text-sm text-gray-500">
            {{ rule.note }}
          </p>
        </div>
      </div>
    </section>

    <section class="space-y-3 border-t border-gray-100 pt-6">
      <div class="flex items-center justify-between gap-3">
        <div class="flex items-center gap-2">
          <Activity class="h-4 w-4 text-gray-400" />
          <h3 class="text-base font-semibold text-gray-900">
            {{ t("apiKeyPage.sections.runtimeTitle") }}
          </h3>
        </div>
        <Badge :class="runtimeRejectionBadgeClass(runtimeRejection)" class="text-[11px]">
          {{ runtimeRejection.label }}
        </Badge>
      </div>

      <dl class="grid grid-cols-1 gap-px overflow-hidden rounded-lg border border-gray-200 bg-gray-100 sm:grid-cols-2">
        <div class="bg-white px-3 py-3">
          <dt class="text-xs uppercase tracking-wide text-gray-500">
            {{ t("apiKeyPage.runtime.currentConcurrency") }}
          </dt>
          <dd class="mt-1 text-sm text-gray-900">
            {{ runtime.current_concurrency }}
          </dd>
        </div>
        <div class="bg-white px-3 py-3">
          <dt class="text-xs uppercase tracking-wide text-gray-500">
            {{ t("apiKeyPage.runtime.currentMinuteRequests") }}
          </dt>
          <dd class="mt-1 text-sm text-gray-900">
            {{ runtime.current_minute_request_count }}
          </dd>
        </div>
        <div class="bg-white px-3 py-3">
          <dt class="text-xs uppercase tracking-wide text-gray-500">
            {{ t("apiKeyPage.runtime.dailyRequests") }}
          </dt>
          <dd class="mt-1 text-sm text-gray-900">
            {{ runtime.daily_request_count }}
          </dd>
        </div>
        <div class="bg-white px-3 py-3">
          <dt class="text-xs uppercase tracking-wide text-gray-500">
            {{ t("apiKeyPage.runtime.dailyKnownTokenLowerBound") }}
          </dt>
          <dd class="mt-1 text-sm text-gray-900">
            {{ runtime.daily_known_token_lower_bound }}
          </dd>
        </div>
        <div class="bg-white px-3 py-3">
          <dt class="text-xs uppercase tracking-wide text-gray-500">
            {{ t("apiKeyPage.runtime.dailyTokenUsageGaps") }}
          </dt>
          <dd class="mt-1 text-sm text-gray-900">
            {{ runtime.daily_token_usage_gap_count }}
          </dd>
        </div>
        <div class="bg-white px-3 py-3">
          <dt class="text-xs uppercase tracking-wide text-gray-500">
            {{ t("apiKeyPage.runtime.monthlyKnownTokenLowerBound") }}
          </dt>
          <dd class="mt-1 text-sm text-gray-900">
            {{ runtime.monthly_known_token_lower_bound }}
          </dd>
        </div>
        <div class="bg-white px-3 py-3">
          <dt class="text-xs uppercase tracking-wide text-gray-500">
            {{ t("apiKeyPage.runtime.monthlyTokenUsageGaps") }}
          </dt>
          <dd class="mt-1 text-sm text-gray-900">
            {{ runtime.monthly_token_usage_gap_count }}
          </dd>
        </div>
        <div class="bg-white px-3 py-3">
          <dt class="text-xs uppercase tracking-wide text-gray-500">
            {{ t("apiKeyPage.runtime.runtimeRejectionReason") }}
          </dt>
          <dd class="mt-1 text-sm text-gray-900">
            {{ runtimeRejection.label }}
          </dd>
        </div>
      </dl>
    </section>
  </div>
</template>
