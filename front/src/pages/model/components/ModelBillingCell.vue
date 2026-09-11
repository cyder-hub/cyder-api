<script setup lang="ts">
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import { Loader2 } from "lucide-vue-next";
import { Badge } from "@/components/ui/badge";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { getRateCard } from "@/services/rateCards";
import type { ModelSummaryItem, RateCardDetail } from "@/services/types";
import { usageMeterLabel } from "@/utils/usageMeter";
import { formatPicoAmount } from "@/pages/rate-card/composables/rateCardNumbers";

const props = defineProps<{ model: ModelSummaryItem }>();
const { t } = useI18n();
const detail = ref<RateCardDetail | null>(null);
const loading = ref(false);
const failed = ref(false);
const card = computed(() => props.model.rate_card);
const current = computed(() => {
  if (!detail.value || !card.value?.current_version) return null;
  return detail.value.versions.find((version) => version.id === card.value?.current_version?.id) ?? null;
});
const profile = computed(() => current.value?.pricing.standard ?? current.value?.pricing.scheduled?.default_profile ?? null);
const meters = computed(() => profile.value?.base.items ?? []);
async function load(): Promise<void> {
  if (!card.value || detail.value || loading.value || failed.value) return;
  loading.value = true;
  try {
    detail.value = await getRateCard(card.value.rate_card_id);
  } catch {
    failed.value = true;
  } finally {
    loading.value = false;
  }
}
</script>

<template>
  <Badge v-if="model.billing_mode === 'FREE'" variant="outline">{{ t("modelBilling.mode.FREE") }}</Badge>
  <Badge v-else-if="!card || !card.current_version" variant="outline" class="border-amber-300 bg-amber-50 text-amber-800">
    {{ t("modelPage.billingStatus.noRateCard") }}
  </Badge>
  <Tooltip v-else>
    <TooltipTrigger as-child>
      <Badge variant="outline" class="cursor-help" tabindex="0" @pointerenter="load" @focus="load">
        {{ card.name }} · {{ card.currency_code }}
      </Badge>
    </TooltipTrigger>
    <TooltipContent class="w-80 p-3">
      <div v-if="loading" class="flex items-center text-xs"><Loader2 class="mr-2 h-3.5 w-3.5 animate-spin" />{{ t("common.loading") }}</div>
      <p v-else-if="failed" class="text-xs text-muted-foreground">{{ t("common.notAvailable") }}</p>
      <div v-else class="space-y-2">
        <p class="font-mono text-xs font-medium">{{ card.currency_code }}</p>
        <div v-for="item in meters" :key="item.meter" class="flex items-center justify-between gap-4 text-xs">
          <span>{{ usageMeterLabel(item.meter, t) }}</span>
          <span class="font-mono">{{ formatPicoAmount(item.amount_picos) }}</span>
        </div>
        <p v-if="(profile?.tiers.length ?? 0) > 0" class="border-t border-border pt-2 text-xs text-muted-foreground">
          {{ t("modelPage.billingStatus.tiers", { count: profile?.tiers.length }) }}
        </p>
      </div>
    </TooltipContent>
  </Tooltip>
</template>
