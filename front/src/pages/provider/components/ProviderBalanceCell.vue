<script setup lang="ts">
import { computed } from "vue";
import { CircleCheck, CircleX, Loader2, TriangleAlert } from "lucide-vue-next";
import { Button } from "@/components/ui/button";
import { useI18n } from "vue-i18n";
import type { ProviderBalanceItemResult, ProviderSummaryItem } from "@/services/types";
import { useProviderBalanceStore } from "@/store/providerBalanceStore";
import { allowanceAvailabilityKey, allowanceStatusKey, supportsAllowanceQuery } from "../composables/providerAllowancePresentation";
import ProviderAllowanceMetrics from "./ProviderAllowanceMetrics.vue";
const props = defineProps<{ provider: ProviderSummaryItem; result?: ProviderBalanceItemResult; loading: boolean }>();
defineEmits<{ details: [provider: ProviderSummaryItem] }>();
const { t } = useI18n();
const store = useProviderBalanceStore();
const item = computed(() => store.resultFor(props.provider.id) ?? props.result);
const attempt = computed(() => store.attemptsByProviderId[props.provider.id]);
const statusLabel = computed(() => item.value ? t(allowanceStatusKey(item.value.status)) : t(allowanceAvailabilityKey(props.provider)));
const buttonLabel = computed(() => t('providerPage.balance.openDetails', { provider: props.provider.name, status: statusLabel.value }));
</script>
<template>
  <span v-if="!supportsAllowanceQuery(provider)" class="px-2 text-xs text-muted-foreground">/</span>
  <Button v-else variant="ghost" size="sm" class="h-auto min-h-9 min-w-0 max-w-full flex-1 shrink justify-start whitespace-normal px-2 text-xs sm:h-auto" :aria-label="buttonLabel" @click="$emit('details', provider)">
    <Loader2 v-if="store.isLoading(provider.id) || loading" class="size-3.5 shrink-0 animate-spin" aria-hidden="true" />
    <CircleCheck v-else-if="item?.status === 'SUCCESS' && !attempt?.stale" class="size-4 shrink-0 text-emerald-600" aria-hidden="true" />
    <TriangleAlert v-else-if="item?.status === 'PARTIAL' || attempt?.stale" class="size-4 shrink-0 text-amber-600" aria-hidden="true" />
    <CircleX v-else-if="item" class="size-4 shrink-0 text-red-600" aria-hidden="true" />
    <span class="min-w-0 flex-1 text-left">
      <ProviderAllowanceMetrics v-if="item?.groups.length" :metrics="item.groups.map(group => group.metric)" compact />
      <span v-else>{{ statusLabel }}</span>
    </span>
  </Button>
</template>
