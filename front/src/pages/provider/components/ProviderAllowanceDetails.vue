<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import type { ProviderBalanceItemResult } from "@/services/types";
import { allowanceDetailSections, allowanceErrorKey } from "../composables/providerAllowancePresentation";
import ProviderAllowanceMetrics from "./ProviderAllowanceMetrics.vue";

const props = defineProps<{ item: ProviderBalanceItemResult }>();
const { t } = useI18n();
const sections = computed(() => allowanceDetailSections(props.item));
const error = computed(() => props.item.error && !sections.value.some(section => section.errors.some(error => error.code === props.item.error?.code) || section.metrics.some(metric => metric.error?.code === props.item.error?.code)) ? props.item.error : null);
</script>

<template>
  <div class="min-w-0 divide-y divide-border">
    <p v-if="error" role="alert" class="pb-3 text-xs text-red-700">{{ t(allowanceErrorKey(error)) }}</p>
    <section v-for="section in sections" :key="section.id" data-allowance-source class="min-w-0 space-y-2 py-3 first:pt-0 last:pb-0">
      <div v-if="section.credentials.length" class="flex flex-wrap gap-x-4 gap-y-1 text-xs">
        <span v-for="key in section.credentials" :key="key.credential_id" class="min-w-0 break-all font-medium">
          {{ key.description || key.key_mask }}<code v-if="key.description" class="ml-2 font-normal text-muted-foreground">{{ key.key_mask }}</code>
        </span>
      </div>
      <ProviderAllowanceMetrics v-if="section.metrics.length" :metrics="section.metrics" />
      <p v-else-if="!section.errors.length && !error" class="text-xs text-muted-foreground">{{ t('providerPage.balance.unknown') }}</p>
      <p v-for="error in section.errors" :key="error.code" role="alert" class="text-xs text-red-700">{{ t(allowanceErrorKey(error)) }}</p>
    </section>
    <p v-if="!sections.length && !error" class="text-sm text-muted-foreground">{{ t('providerPage.balance.unknown') }}</p>
  </div>
</template>
