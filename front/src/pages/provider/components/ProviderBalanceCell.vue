<script setup lang="ts">
import { computed } from "vue";
import {
  CircleCheck,
  CircleX,
  Loader2,
  TriangleAlert,
} from "lucide-vue-next";

import { Button } from "@/components/ui/button";
import {
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
} from "@/components/ui/tooltip";
import { useAppI18n } from "@/i18n";
import type {
  ProviderBalanceItemResult,
  ProviderSummaryItem,
} from "@/services/types";

const props = defineProps<{
  provider: ProviderSummaryItem;
  result?: ProviderBalanceItemResult;
  loading: boolean;
}>();

defineEmits<{
  details: [provider: ProviderSummaryItem];
}>();

const { t } = useAppI18n();

const statusLabel = computed(() =>
  props.result
    ? t(`providerPage.balance.status.${props.result.status}`)
    : "",
);

const amountLabel = computed(() => {
  if (!props.result || props.result.balance === null) return "";
  return `${props.result.balance} ${props.result.currency}`;
});

const buttonLabel = computed(() =>
  t("providerPage.balance.openDetails", {
    provider: props.provider.name,
    status: statusLabel.value,
  }),
);
</script>

<template>
  <div v-if="provider.balance_query_available && result" class="flex min-w-0 items-center">
    <TooltipProvider :delay-duration="180">
      <Tooltip>
        <TooltipTrigger as-child>
          <Button
            variant="ghost"
            size="sm"
            class="h-auto min-h-9 max-w-full justify-start px-2 font-mono text-xs"
            :aria-label="buttonLabel"
            @click="$emit('details', provider)"
          >
            <CircleCheck
              v-if="result.status === 'SUCCESS'"
              class="size-4 text-emerald-600"
              aria-hidden="true"
            />
            <TriangleAlert
              v-else-if="result.status === 'PARTIAL'"
              class="size-4 text-amber-600"
              aria-hidden="true"
            />
            <CircleX v-else class="size-4 text-red-600" aria-hidden="true" />
            <span
              class="truncate"
              :class="result.status === 'FAILED' && 'font-sans text-red-700'"
            >
              {{ amountLabel || statusLabel }}
            </span>
            <Loader2
              v-if="loading"
              class="size-3.5 animate-spin text-muted-foreground"
              aria-hidden="true"
            />
          </Button>
        </TooltipTrigger>
        <TooltipContent>
          <p>{{ statusLabel }}</p>
          <p class="text-xs opacity-80">
            {{
              t("providerPage.balance.resultCounts", {
                success: result.success_count,
                failure: result.failure_count,
              })
            }}
          </p>
        </TooltipContent>
      </Tooltip>
    </TooltipProvider>
  </div>
</template>
