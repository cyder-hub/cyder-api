<script setup lang="ts">
import { useI18n } from "vue-i18n";

import { Badge } from "@/components/ui/badge";
import type { RateCardSummary } from "@/services/types";
import { buildRateCardStatusTokens } from "../composables/rateCardListState";

const props = defineProps<{ card: RateCardSummary }>();
const { t } = useI18n();

function label(key: string): string {
  switch (key) {
    case "active":
      return t("rateCardPage.status.active");
    case "archived":
      return t("rateCardPage.status.archived");
    case "current":
      return t("rateCardPage.status.current");
    case "future":
      return t("rateCardPage.status.future");
    case "draft":
      return t("rateCardPage.status.draft");
    case "warning.ARCHIVED":
      return t("rateCardPage.warning.ARCHIVED");
    case "warning.NO_CURRENT_VERSION":
      return t("rateCardPage.warning.NO_CURRENT_VERSION");
    case "warning.FUTURE_ONLY":
      return t("rateCardPage.warning.FUTURE_ONLY");
    case "warning.DRAFT_PRESENT":
      return t("rateCardPage.warning.DRAFT_PRESENT");
    case "warning.RELOAD_ON_REVISION_CONFLICT":
      return t("rateCardPage.warning.RELOAD_ON_REVISION_CONFLICT");
    default:
      return key;
  }
}
</script>

<template>
  <div class="flex flex-wrap gap-1.5">
    <Badge
      v-for="token in buildRateCardStatusTokens(props.card)"
      :key="token.key"
      variant="outline"
      :class="{
        'border-emerald-200 bg-emerald-50 text-emerald-700': token.tone === 'success',
        'border-amber-200 bg-amber-50 text-amber-700': token.tone === 'warning',
        'border-red-200 bg-red-50 text-red-700': token.tone === 'danger',
        'border-gray-200 bg-gray-50 text-gray-600': token.tone === 'neutral',
      }"
    >
      {{ label(token.key) }}
    </Badge>
  </div>
</template>
