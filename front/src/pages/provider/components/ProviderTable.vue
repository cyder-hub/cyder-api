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
  <div class="app-table-region overflow-hidden border border-border bg-background">
    <Table scroll>
      <TableHeader sticky>
        <TableRow class="bg-muted/50 hover:bg-muted/50">
          <TableHead>{{ t("providerPage.table.name") }}</TableHead>
          <TableHead>{{ t("providerPage.table.key") }}</TableHead>
          <TableHead>{{ t("providerPage.table.channel") }}</TableHead>
          <TableHead>{{ t("providerPage.table.balance") }}</TableHead>
          <TableHead>{{ t("providerPage.table.status") }}</TableHead>
          <TableHead class="text-right">{{ t("common.actions") }}</TableHead>
        </TableRow>
      </TableHeader>
      <TableBody>
        <TableRow v-for="provider in providers" :key="provider.id">
          <TableCell class="font-medium"><Button variant="link" class="h-auto max-w-full whitespace-normal break-words p-0 text-left" @click="$emit('view', provider)">{{ provider.name }}</Button></TableCell>
          <TableCell class="font-mono text-xs text-muted-foreground">
            {{ provider.provider_key }}
          </TableCell>
          <TableCell>
            <Badge variant="outline">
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
              <Button variant="ghost" size="sm" @click="$emit('view', provider)">{{ t("common.view") }}</Button>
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
