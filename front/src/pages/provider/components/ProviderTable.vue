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
import { useAppI18n } from "@/i18n";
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

const { t } = useAppI18n();

</script>

<template>
  <div class="app-table-region overflow-hidden rounded-xl border border-gray-200/80 bg-white">
    <Table scroll>
      <TableHeader sticky>
        <TableRow class="border-b border-gray-200/80 bg-gray-50/80 hover:bg-gray-50/80">
          <TableHead class="text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ t("providerPage.table.name") }}</TableHead>
          <TableHead class="text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ t("providerPage.table.key") }}</TableHead>
          <TableHead class="text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ t("providerPage.table.channel") }}</TableHead>
          <TableHead class="text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ t("providerPage.table.balance") }}</TableHead>
          <TableHead class="text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ t("providerPage.table.status") }}</TableHead>
          <TableHead class="text-right text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ t("common.actions") }}</TableHead>
        </TableRow>
      </TableHeader>
      <TableBody>
        <TableRow
          v-for="provider in providers"
          :key="provider.id"
          class="border-b border-gray-100 transition-colors hover:bg-gray-50/70"
        >
          <TableCell class="font-medium text-gray-900">
            <Button
              variant="link"
              class="h-auto max-w-full whitespace-normal break-words p-0 text-left font-semibold text-gray-900 hover:text-gray-700 sm:h-auto"
              @click="$emit('view', provider)"
            >
              {{ provider.name }}
            </Button>
          </TableCell>
          <TableCell class="font-mono text-xs text-gray-500">
            {{ provider.provider_key }}
          </TableCell>
          <TableCell>
            <Badge variant="outline" class="border-gray-200/80 bg-gray-50/80 font-medium text-gray-700">
              {{ t(`providerEditPage.channel.types.${provider.channel_type}`) }}
            </Badge>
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
            <div class="flex flex-wrap items-center gap-1.5">
              <Badge :class="['gap-1.5 font-medium', providerStateClass(provider)]">
                <span
                  class="h-1.5 w-1.5 shrink-0 rounded-full"
                  :class="provider.is_enabled ? 'bg-emerald-500' : 'bg-gray-400'"
                />
                {{ providerStateLabel(provider) }}
              </Badge>
              <Badge
                v-if="runtimeLevels[provider.id]"
                :class="['gap-1.5 font-medium', runtimeBadgeClass(runtimeLevels[provider.id])]"
              >
                <span
                  class="h-1.5 w-1.5 shrink-0 rounded-full"
                  :class="runtimeLevels[provider.id] === 'degraded' ? 'bg-orange-500' : runtimeLevels[provider.id] === 'healthy' ? 'bg-emerald-500' : 'bg-gray-400'"
                />
                {{ runtimeLevelLabel(runtimeLevels[provider.id]) }}
              </Badge>
            </div>
          </TableCell>
          <TableCell>
            <div class="flex items-center justify-end gap-1">
              <Button variant="ghost" size="sm" class="h-8 px-2.5 text-xs text-gray-700 hover:text-gray-950" @click="$emit('view', provider)">{{ t("common.view") }}</Button>
              <Button variant="ghost" size="sm" class="h-8 px-2.5 text-xs text-gray-600 hover:text-gray-950" @click="$emit('records', provider)">
                {{ t("providerPage.viewRecords") }}
              </Button>
              <DropdownMenu>
                <DropdownMenuTrigger as-child>
                  <Button variant="ghost" size="icon-sm" class="h-8 w-8 text-gray-500 hover:text-gray-900" :aria-label="t('common.more')">
                    <MoreHorizontal class="h-4 w-4" />
                  </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="end">
                  <DropdownMenuGroup>
                    <DropdownMenuItem @select="$emit('edit', provider)">
                      {{ t("common.edit") }}
                    </DropdownMenuItem>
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
          </TableCell>
        </TableRow>
      </TableBody>
    </Table>
  </div>
</template>
