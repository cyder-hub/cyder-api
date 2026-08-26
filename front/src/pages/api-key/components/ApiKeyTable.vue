<script setup lang="ts">
import { useI18n } from "vue-i18n";

import { Badge } from "@/components/ui/badge";
import type { ApiKeyItem, ApiKeyRuntimeSnapshot } from "@/services/types";
import {
  buildRuntimeRejectionView,
  emptyRuntimeSnapshot,
  lifecycleLabel,
  limitLabel,
  maskedApiKey,
  runtimeRejectionBadgeClass,
  statusBadgeClass,
} from "../composables/useApiKeyDetail";
import { formatCreditAmount } from "../composables/creditAccountState";

const props = defineProps<{
  apiKeys: ApiKeyItem[];
  runtimeById: Map<number, ApiKeyRuntimeSnapshot>;
  selectedKeyId: number | null;
}>();

const emit = defineEmits<{
  (event: "select", id: number): void;
}>();

const { t } = useI18n();

function runtimeFor(key: ApiKeyItem) {
  return props.runtimeById.get(key.id) ?? emptyRuntimeSnapshot(key.id);
}

function runtimeRejectionFor(key: ApiKeyItem) {
  return buildRuntimeRejectionView(key, runtimeFor(key), t);
}
</script>

<template>
  <div class="space-y-4">
    <div class="rounded-xl border border-gray-200 bg-white flex flex-col">
      <div class="border-b border-gray-100 px-4 py-3 sm:px-5">
        <h2 class="text-base font-semibold text-gray-900">
          {{ t("apiKeyPage.sections.listTitle") }}
        </h2>
        <p class="mt-1 text-xs text-gray-500">
          {{ t("apiKeyPage.sections.listDescription") }}
        </p>
      </div>

      <div class="divide-y divide-gray-100 min-h-0 flex-1 overflow-y-auto">
        <button
          v-for="key in apiKeys"
          :key="key.id"
          type="button"
          class="w-full px-4 py-3 text-left transition-colors sm:px-5"
          :class="
            selectedKeyId === key.id
              ? 'bg-gray-50'
              : 'bg-white hover:bg-gray-50/70'
          "
          @click="emit('select', key.id)"
        >
          <div class="flex items-start justify-between gap-3">
            <div class="min-w-0 flex-1">
              <h3 class="truncate text-sm font-semibold text-gray-900">
                {{ key.name }}
              </h3>
              <p class="mt-1 font-mono text-xs text-gray-500">
                {{ maskedApiKey(key) }}
              </p>
            </div>
            <Badge :class="statusBadgeClass(key)" class="shrink-0 text-[11px]">
              {{ lifecycleLabel(key, t) }}
            </Badge>
          </div>

          <dl class="mt-3 grid grid-cols-2 gap-2 text-xs md:grid-cols-4">
            <div>
              <dt class="text-gray-400">
                {{ t("apiKeyPage.table.rateLimitRpm") }}
              </dt>
              <dd class="mt-0.5 font-medium text-gray-700">
                {{ limitLabel(key.rate_limit_rpm, t) }}
              </dd>
            </div>
            <div>
              <dt class="text-gray-400">
                {{ t("apiKeyPage.table.maxConcurrency") }}
              </dt>
              <dd class="mt-0.5 font-medium text-gray-700">
                {{ limitLabel(key.max_concurrent_requests, t) }}
              </dd>
            </div>
            <div>
              <dt class="text-gray-400">
                {{ t("apiKeyPage.table.quotaDailyRequests") }}
              </dt>
              <dd class="mt-0.5 font-medium text-gray-700">
                {{ limitLabel(key.quota_daily_requests, t) }}
              </dd>
            </div>
            <div>
              <dt class="text-gray-400">
                {{ t("apiKeyPage.runtime.currentConcurrency") }}
              </dt>
              <dd class="mt-0.5 font-medium text-gray-700">
                {{ runtimeFor(key).current_concurrency }}
              </dd>
            </div>
          </dl>

          <div class="mt-3 grid grid-cols-1 gap-2 rounded-lg bg-gray-50/70 p-2.5 text-xs sm:grid-cols-3">
            <div>
              <p class="text-gray-400">{{ t("creditAccount.available") }}</p>
              <p class="mt-0.5 break-all font-mono font-medium" :class="key.credit_account.is_negative ? 'text-red-700' : 'text-gray-700'">
                {{ formatCreditAmount(key.credit_account.available_amount_micros, key.credit_account.currency_code, key.credit_account.available_sub_micro_nonzero) }}
              </p>
            </div>
            <div>
              <p class="text-gray-400">{{ t("creditAccount.unknownExposure") }}</p>
              <p class="mt-0.5 font-medium" :class="key.credit_account.unknown_exposure_count ? 'text-amber-700' : 'text-gray-700'">
                {{ key.credit_account.unknown_exposure_count }}
              </p>
            </div>
            <div>
              <p class="text-gray-400">{{ t("creditAccount.inFlight") }}</p>
              <p class="mt-0.5 font-medium text-gray-700">{{ key.credit_account.in_flight_count }}</p>
            </div>
          </div>

          <Badge
            :class="runtimeRejectionBadgeClass(runtimeRejectionFor(key))"
            class="mt-3 text-[11px]"
          >
            {{ runtimeRejectionFor(key).label }}
          </Badge>
        </button>
      </div>
    </div>
  </div>
</template>
