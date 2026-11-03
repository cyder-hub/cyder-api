<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import { Dialog, DialogHeader, DialogScrollContent, DialogDescription, DialogTitle } from "@/components/ui/dialog";
import type { ProviderBalanceItemResult } from "@/services/types";
import { useProviderBalanceStore } from "@/store/providerBalanceStore";
import { formatTimestamp } from "@/utils/datetime";
import { allowanceErrorKey } from "../composables/providerAllowancePresentation";
import ProviderAllowanceDetails from "./ProviderAllowanceDetails.vue";
const props = defineProps<{ open: boolean; providerName: string; providerId?: number | null; availabilityKey?: string; item: ProviderBalanceItemResult | null }>();
const emit = defineEmits<{ 'update:open': [open: boolean] }>();
const { t, locale } = useI18n();
const store = useProviderBalanceStore();
const attempt = computed(() => store.attemptsByProviderId[props.providerId ?? props.item?.provider_id ?? 0]);
const shown = computed(() => props.providerId ? store.resultFor(props.providerId) : props.item);
const queryError = computed(() => attempt.value?.stale === 'QUERY_FAILED' && shown.value?.status !== 'FAILED' ? attempt.value.error : null);
</script>
<template>
  <Dialog :open="open" @update:open="emit('update:open', $event)">
    <DialogScrollContent>
      <DialogHeader>
        <DialogTitle>{{ t('providerPage.balance.detailsTitle', { provider: providerName }) }}</DialogTitle>
        <DialogDescription class="sr-only">{{ t('providerPage.balance.detailsDescription') }}</DialogDescription>
      </DialogHeader>
      <p v-if="attempt?.snapshotAt" class="text-xs text-muted-foreground">{{ t('providerPage.balance.snapshotAt', { time: formatTimestamp(attempt.snapshotAt, locale) }) }}</p>
      <p v-if="queryError" role="alert" class="text-xs text-red-700">{{ t(allowanceErrorKey({ code: queryError })) }}</p>
      <ProviderAllowanceDetails v-if="shown" :item="shown" />
      <p v-else-if="!queryError" class="text-sm text-muted-foreground">{{ t(availabilityKey ?? 'providerPage.balance.unqueried') }}</p>
    </DialogScrollContent>
  </Dialog>
</template>
