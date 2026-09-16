<script setup lang="ts">
import { MoreHorizontal } from "lucide-vue-next";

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
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from "@/components/ui/tooltip";
import { useAppI18n } from "@/i18n";
import type {
  ProviderBalanceItemResult,
  ProviderSummaryItem,
  UpstreamSource,
} from "@/services/types";
import { sourceProfileLabel } from "@/pages/provider-edit/composables/sourceProfileContract";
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

const { t } = useAppI18n();

function sourceLabel(source: UpstreamSource) {
  return sourceProfileLabel(source.profile_type);
}

function safeSourceUrl(source: UpstreamSource) {
  if (!source.base_url) return "";
  try {
    const url = new URL(source.base_url);
    url.username = "";
    url.password = "";
    url.search = "";
    url.hash = "";
    return url.toString();
  } catch {
    return "";
  }
}
</script>

<template>
  <div class="app-table-region overflow-hidden rounded-lg border border-border bg-background">
    <Table scroll>
      <TableHeader sticky>
        <TableRow class="bg-muted/50 hover:bg-muted/50">
          <TableHead>{{ t("providerPage.table.name") }}</TableHead>
          <TableHead>{{ t("providerPage.table.key") }}</TableHead>
          <TableHead>{{ t("providerPage.table.sources") }}</TableHead>
          <TableHead>{{ t("providerPage.table.balance") }}</TableHead>
          <TableHead>{{ t("providerPage.table.status") }}</TableHead>
          <TableHead class="text-right">{{ t("common.actions") }}</TableHead>
        </TableRow>
      </TableHeader>
      <TableBody>
        <TableRow v-for="provider in providers" :key="provider.id">
          <TableCell class="font-medium">{{ provider.name }}</TableCell>
          <TableCell class="font-mono text-xs text-muted-foreground">
            {{ provider.provider_key }}
          </TableCell>
          <TableCell>
            <TooltipProvider :delay-duration="180">
              <div class="flex max-w-xl flex-wrap gap-1.5">
                <Tooltip v-for="source in sourcesByProviderId.get(provider.id) ?? []" :key="source.id">
                  <TooltipTrigger as-child>
                    <Badge :variant="source.is_default ? 'default' : 'outline'" :class="!source.is_enabled && 'opacity-50 line-through'">
                      {{ sourceLabel(source) }}
                    </Badge>
                  </TooltipTrigger>
                  <TooltipContent class="max-w-sm space-y-1.5 p-3">
                    <p v-if="safeSourceUrl(source)" class="break-all font-mono text-xs">{{ safeSourceUrl(source) }}</p>
                    <p class="text-xs">{{ source.is_enabled ? t("common.enabled") : t("common.disabled") }}</p>
                  </TooltipContent>
                </Tooltip>
              </div>
            </TooltipProvider>
          </TableCell>
          <TableCell>
            <ProviderBalanceCell
              :provider="provider"
              :result="balances[provider.id]"
              :loading="balanceLoading"
              @details="$emit('balanceDetails', $event)"
            />
          </TableCell>
          <TableCell>
            <div class="flex flex-wrap gap-1.5">
              <Badge :class="providerStateClass(provider)">
                {{ providerStateLabel(provider) }}
              </Badge>
              <Badge
                v-if="runtimeLevels[provider.id]"
                :class="runtimeBadgeClass(runtimeLevels[provider.id])"
              >
                {{ runtimeLevelLabel(runtimeLevels[provider.id]) }}
              </Badge>
            </div>
          </TableCell>
          <TableCell>
            <div class="flex items-center justify-end gap-1">
              <Button variant="ghost" size="sm" @click="$emit('records', provider)">
                {{ t("providerPage.viewRecords") }}
              </Button>
              <DropdownMenu>
                <DropdownMenuTrigger as-child>
                  <Button variant="ghost" size="icon-sm" :aria-label="t('common.more')">
                    <MoreHorizontal />
                  </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="end">
                  <DropdownMenuGroup>
                    <DropdownMenuItem @select="$emit('edit', provider)">
                      {{ t("common.edit") }}
                    </DropdownMenuItem>
                    <DropdownMenuItem @select="$emit('sources', provider)">
                      {{ t("providerPage.sources.manage") }}
                    </DropdownMenuItem>
                  </DropdownMenuGroup>
                  <DropdownMenuSeparator />
                  <DropdownMenuGroup>
                    <DropdownMenuItem class="text-destructive" @select="$emit('delete', provider)">
                      {{ t("common.delete") }}
                    </DropdownMenuItem>
                  </DropdownMenuGroup>
                </DropdownMenuContent>
              </DropdownMenu>
            </div>
          </TableCell>
        </TableRow>
      </TableBody>
    </Table>
  </div>
</template>
