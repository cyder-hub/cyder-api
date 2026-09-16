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
  UpstreamSource,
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
  sourcesByProviderId: Map<number, UpstreamSource[]>;
  runtimeLevels: ProviderRuntimeLevelMap;
  providerStateLabel: ProviderLabelResolver;
  providerStateClass: ProviderBadgeClassResolver;
  runtimeLevelLabel: RuntimeLabelResolver;
  runtimeBadgeClass: RuntimeBadgeClassResolver;
  balances: Record<number, ProviderBalanceItemResult>;
  balanceLoading: boolean;
}>();

defineEmits<{
  edit: [provider: ProviderSummaryItem];
  sources: [provider: ProviderSummaryItem];
  records: [provider: ProviderSummaryItem];
  delete: [provider: ProviderSummaryItem];
  balanceDetails: [provider: ProviderSummaryItem];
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
      <template #header>
        <div class="flex items-center gap-1.5">
          <Badge :class="providerStateClass(provider)">{{ providerStateLabel(provider) }}</Badge>
          <Badge v-if="runtimeLevels[provider.id]" :class="runtimeBadgeClass(runtimeLevels[provider.id])">
            {{ runtimeLevelLabel(runtimeLevels[provider.id]) }}
          </Badge>
        </div>
      </template>

      <div class="flex flex-wrap gap-1.5">
        <Badge
          v-for="source in sourcesByProviderId.get(provider.id) ?? []"
          :key="source.id"
          :variant="source.is_default ? 'default' : 'outline'"
          :class="!source.is_enabled && 'opacity-50 line-through'"
        >
          {{ source.profile_type }}
        </Badge>
      </div>

      <div v-if="provider.balance_query_available" class="flex items-center justify-between gap-3 border-t pt-3">
        <span class="text-xs text-muted-foreground">{{ t("providerPage.table.balance") }}</span>
        <ProviderBalanceCell
          :provider="provider"
          :result="balances[provider.id]"
          :loading="balanceLoading"
          @details="$emit('balanceDetails', $event)"
        />
      </div>

      <template #actions>
        <Button variant="ghost" size="sm" @click="$emit('records', provider)">{{ t("providerPage.viewRecords") }}</Button>
        <DropdownMenu>
          <DropdownMenuTrigger as-child>
            <Button variant="ghost" size="icon-sm" :aria-label="t('common.more')"><MoreHorizontal /></Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end">
            <DropdownMenuGroup>
              <DropdownMenuItem @select="$emit('edit', provider)">{{ t("common.edit") }}</DropdownMenuItem>
              <DropdownMenuItem @select="$emit('sources', provider)">{{ t("providerPage.sources.manage") }}</DropdownMenuItem>
            </DropdownMenuGroup>
            <DropdownMenuSeparator />
            <DropdownMenuGroup>
              <DropdownMenuItem class="text-destructive" @select="$emit('delete', provider)">{{ t("common.delete") }}</DropdownMenuItem>
            </DropdownMenuGroup>
          </DropdownMenuContent>
        </DropdownMenu>
      </template>
    </MobileCrudCard>
  </div>
</template>
