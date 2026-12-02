<script setup lang="ts">
import { MoreHorizontal } from "lucide-vue-next";
import { useI18n } from "vue-i18n";

import MobileCrudCard from "@/components/MobileCrudCard.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import type {
  ProviderBalanceItemResult,
  ProviderSummaryItem,
} from "@/services/types";
import ProviderBalanceCell from "./ProviderBalanceCell.vue";
import type {
  ProviderBadgeClassResolver,
  ProviderLabelResolver,
  ProviderRuntimeLevelMap,
  RuntimeBadgeClassResolver,
  RuntimeLabelResolver,
} from "../types";

defineProps<{
  providers: ProviderSummaryItem[];
  runtimeLevels: ProviderRuntimeLevelMap;
  providerStateLabel: ProviderLabelResolver;
  providerStateClass: ProviderBadgeClassResolver;
  runtimeLevelLabel: RuntimeLabelResolver;
  runtimeBadgeClass: RuntimeBadgeClassResolver;
  balances: Record<number, ProviderBalanceItemResult>;
  balanceLoading: boolean;
  deletingProviderId: number | null;
}>();

defineEmits<{
  view: [provider: ProviderSummaryItem];
  edit: [provider: ProviderSummaryItem];
  records: [provider: ProviderSummaryItem];
  balanceDetails: [provider: ProviderSummaryItem];
  delete: [provider: ProviderSummaryItem];
}>();

const { t } = useI18n();
</script>

<template>
  <div class="grid grid-cols-1 gap-3">
    <MobileCrudCard
      v-for="provider in providers"
      :key="provider.id"
      :title="provider.name"
      :description="provider.provider_key"
    >
      <template #title>
        <Button
          variant="link"
          class="h-auto max-w-full truncate p-0 text-left font-semibold text-gray-900 sm:h-auto"
          @click="$emit('view', provider)"
        >
          {{ provider.name }}
        </Button>
      </template>
      <template #header>
        <div class="flex flex-wrap items-center justify-end gap-1.5">
          <Badge :class="['gap-1.5 font-medium', providerStateClass(provider)]">
            <span
              class="h-1.5 w-1.5 shrink-0 rounded-full"
              :class="provider.is_enabled ? 'bg-emerald-500' : 'bg-gray-400'"
            />
            {{ providerStateLabel(provider) }}
          </Badge>
          <Badge v-if="runtimeLevels[provider.id]" :class="['gap-1.5 font-medium', runtimeBadgeClass(runtimeLevels[provider.id])]">
            <span
              class="h-1.5 w-1.5 shrink-0 rounded-full"
              :class="runtimeLevels[provider.id] === 'degraded' ? 'bg-orange-500' : runtimeLevels[provider.id] === 'healthy' ? 'bg-emerald-500' : 'bg-gray-400'"
            />
            {{ runtimeLevelLabel(runtimeLevels[provider.id]) }}
          </Badge>
        </div>
      </template>

      <div class="flex flex-wrap gap-1.5">
        <Badge variant="outline" class="border-gray-200/80 bg-gray-50/80 font-medium text-gray-700">
          {{ t(`providerEditPage.channel.types.${provider.channel_type}`) }}
        </Badge>
      </div>

      <div class="flex items-center justify-between gap-3 border-t border-gray-100 pt-3">
        <span class="text-xs text-gray-500">{{ t("providerPage.table.balance") }}</span>
        <ProviderBalanceCell
          :provider="provider"
          :result="balances[provider.id]"
          :loading="balanceLoading"
          @details="$emit('balanceDetails', $event)"
        />
      </div>

      <template #actions>
        <div class="flex w-full items-center justify-end gap-1">
          <Button variant="ghost" size="sm" @click="$emit('view', provider)">{{ t("common.view") }}</Button>
          <Button variant="ghost" size="sm" @click="$emit('records', provider)">{{ t("providerPage.viewRecords") }}</Button>
          <DropdownMenu>
            <DropdownMenuTrigger as-child>
              <Button variant="ghost" size="icon-sm" :aria-label="t('common.more')"><MoreHorizontal /></Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end">
              <DropdownMenuGroup>
                <DropdownMenuItem @select="$emit('edit', provider)">{{ t("common.edit") }}</DropdownMenuItem>
              </DropdownMenuGroup>
              <DropdownMenuSeparator />
              <DropdownMenuGroup>
                <DropdownMenuItem variant="destructive" :disabled="deletingProviderId !== null" @select="$emit('delete', provider)">
                  {{ t("common.delete") }}
                </DropdownMenuItem>
              </DropdownMenuGroup>
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
      </template>
    </MobileCrudCard>
  </div>
</template>
