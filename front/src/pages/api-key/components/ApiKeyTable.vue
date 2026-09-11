<script setup lang="ts">
import { useI18n } from "vue-i18n";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import type { AccountCurrency, ApiKeyItem, ApiKeyRuntimeSnapshot } from "@/services/types";
import { formatCreditAmount } from "../composables/creditAccountState";
import {
  lifecycleLabel,
  limitLabel,
  maskedApiKey,
  statusBadgeClass,
} from "../composables/useApiKeyDetail";

defineProps<{
  apiKeys: ApiKeyItem[];
  runtimeById: Map<number, ApiKeyRuntimeSnapshot>;
  todayCostById: Map<number, { amountMicros: number; currency: AccountCurrency }>;
  selectedKeyId: number | null;
}>();

defineEmits<{ select: [id: number] }>();
const { t } = useI18n();

function todayCost(
  key: ApiKeyItem,
  values: Map<number, { amountMicros: number; currency: AccountCurrency }>,
) {
  const value = values.get(key.id);
  if (!value) return t("common.notAvailable");
  return formatCreditAmount(
    value.amountMicros,
    value.currency,
    false,
  );
}
</script>

<template>
  <div class="overflow-hidden rounded-lg border border-border bg-background">
    <Table>
      <TableHeader>
        <TableRow class="bg-muted/50 hover:bg-muted/50">
          <TableHead>{{ t("apiKeyPage.table.name") }}</TableHead>
          <TableHead>{{ t("apiKeyPage.table.maskedKey") }}</TableHead>
          <TableHead>{{ t("apiKeyPage.table.maxConcurrency") }}</TableHead>
          <TableHead>{{ t("apiKeyPage.table.quotaDailyRequests") }}</TableHead>
          <TableHead>{{ t("creditAccount.available") }}</TableHead>
          <TableHead>{{ t("apiKeyPage.table.todayCost") }}</TableHead>
          <TableHead class="text-right">{{ t("common.actions") }}</TableHead>
        </TableRow>
      </TableHeader>
      <TableBody>
        <TableRow
          v-for="key in apiKeys"
          :key="key.id"
          class="cursor-pointer"
          :data-state="selectedKeyId === key.id ? 'selected' : undefined"
          @click="$emit('select', key.id)"
        >
          <TableCell>
            <div class="flex items-center gap-2">
              <span class="font-medium">{{ key.name }}</span>
              <Badge :class="statusBadgeClass(key)">{{ lifecycleLabel(key, t) }}</Badge>
            </div>
          </TableCell>
          <TableCell class="font-mono text-xs text-muted-foreground">{{ maskedApiKey(key) }}</TableCell>
          <TableCell>{{ limitLabel(key.max_concurrent_requests, t) }}</TableCell>
          <TableCell>{{ limitLabel(key.quota_daily_requests, t) }}</TableCell>
          <TableCell class="font-mono text-xs">
            {{ formatCreditAmount(key.credit_account.available_amount_micros, key.credit_account.currency_code, key.credit_account.available_sub_micro_nonzero) }}
          </TableCell>
          <TableCell class="font-mono text-xs">{{ todayCost(key, todayCostById) }}</TableCell>
          <TableCell class="text-right">
            <Button variant="ghost" size="sm" @click.stop="$emit('select', key.id)">{{ t("common.view") }}</Button>
          </TableCell>
        </TableRow>
      </TableBody>
    </Table>
  </div>
</template>
