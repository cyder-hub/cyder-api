<script setup lang="ts">
import { computed } from "vue";
import {
  CircleCheck,
  CircleX,
  TriangleAlert,
} from "lucide-vue-next";
import { useI18n } from "vue-i18n";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogFooter,
  DialogHeader,
  DialogScrollContent,
  DialogDescription,
  DialogTitle,
} from "@/components/ui/dialog";
import { ScrollArea } from "@/components/ui/scroll-area";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import type {
  ProviderBalanceKeyResult,
  ProviderBalanceQueryError,
  ProviderBalanceItemResult,
} from "@/services/types";
import { formatTimestamp } from "@/utils/datetime";

const props = defineProps<{
  open: boolean;
  providerName: string;
  item: ProviderBalanceItemResult | null;
}>();

const emit = defineEmits<{
  "update:open": [open: boolean];
}>();

const { t, locale } = useI18n();

const amountLabel = computed(() => {
  if (props.item?.balance === null || props.item?.balance === undefined) return "";
  return `${props.item.balance} ${props.item.currency}`;
});

function statusClass(status: ProviderBalanceItemResult["status"]): string {
  switch (status) {
    case "SUCCESS":
      return "border-emerald-200 bg-emerald-50 text-emerald-700";
    case "PARTIAL":
      return "border-amber-200 bg-amber-50 text-amber-700";
    case "FAILED":
      return "border-red-200 bg-red-50 text-red-700";
  }
}

function keyMask(key: ProviderBalanceKeyResult): string {
  return `${key.key_prefix}••••${key.key_last4}`;
}

function keyAmount(key: ProviderBalanceKeyResult): string {
  if (key.balance === null || !props.item) return "";
  return `${key.balance} ${props.item.currency}`;
}

function errorLabel(error: ProviderBalanceQueryError | null): string {
  return error
    ? t(`providerPage.balance.errors.${error.code}`)
    : t("common.notAvailable");
}

function formatTime(value: number): string {
  return formatTimestamp(value, locale.value) || t("common.notAvailable");
}
</script>

<template>
  <Dialog :open="open" @update:open="emit('update:open', $event)">
    <DialogScrollContent class="sm:max-w-5xl">
      <DialogHeader>
        <DialogTitle>{{ t("providerPage.balance.detailsTitle", { provider: providerName }) }}</DialogTitle>
        <DialogDescription>
          {{ t("providerPage.balance.detailsDescription") }}
        </DialogDescription>
      </DialogHeader>

      <template v-if="item">
        <div class="grid grid-cols-1 gap-3 rounded-lg border bg-muted/30 p-3 sm:grid-cols-3">
          <div>
            <p class="text-xs text-muted-foreground">{{ t("providerPage.balance.statusLabel") }}</p>
            <Badge variant="outline" class="mt-1" :class="statusClass(item.status)">
              <CircleCheck v-if="item.status === 'SUCCESS'" aria-hidden="true" />
              <TriangleAlert v-else-if="item.status === 'PARTIAL'" aria-hidden="true" />
              <CircleX v-else aria-hidden="true" />
              {{ t(`providerPage.balance.status.${item.status}`) }}
            </Badge>
          </div>
          <div>
            <p class="text-xs text-muted-foreground">{{ t("providerPage.balance.amount") }}</p>
            <p v-if="amountLabel" class="mt-1 font-mono text-sm font-semibold">
              {{ amountLabel }}
            </p>
            <p v-else class="mt-1 text-sm text-muted-foreground">
              {{ t("providerPage.balance.noAmount") }}
            </p>
          </div>
          <div>
            <p class="text-xs text-muted-foreground">{{ t("providerPage.balance.results") }}</p>
            <p class="mt-1 text-sm">
              {{
                t("providerPage.balance.resultCounts", {
                  success: item.success_count,
                  failure: item.failure_count,
                })
              }}
            </p>
          </div>
        </div>

        <div
          v-if="item.error"
          role="alert"
          class="rounded-lg border border-red-200 bg-red-50 px-3 py-2 text-sm text-red-700"
        >
          {{ errorLabel(item.error) }}
          <span v-if="item.error.http_status !== null" class="ml-1 font-mono text-xs">
            {{ t("providerPage.balance.httpStatus", { status: item.error.http_status }) }}
          </span>
        </div>

        <ScrollArea class="h-[min(55dvh,32rem)] rounded-lg border">
          <div class="space-y-3 p-3 md:hidden">
            <article
              v-for="key in item.keys"
              :key="key.credential_id"
              class="space-y-3 rounded-lg border bg-background p-3"
            >
              <div class="flex flex-wrap items-start justify-between gap-2">
                <div class="min-w-0">
                  <p class="truncate text-sm font-medium">
                    {{ key.description || t("providerPage.balance.noDescription") }}
                  </p>
                  <code class="mt-1 block font-mono text-xs text-muted-foreground">
                    {{ keyMask(key) }}
                  </code>
                </div>
                <p v-if="keyAmount(key)" class="font-mono text-sm font-semibold">
                  {{ keyAmount(key) }}
                </p>
                <p v-else class="text-sm text-red-700">{{ errorLabel(key.error) }}</p>
              </div>
              <dl class="grid grid-cols-1 gap-2 text-xs text-muted-foreground sm:grid-cols-3">
                <div>
                  <dt>{{ t("providerPage.balance.attemptedAt") }}</dt>
                  <dd class="mt-0.5 text-foreground">{{ formatTime(key.attempted_at) }}</dd>
                </div>
                <div>
                  <dt>{{ t("providerPage.balance.completedAt") }}</dt>
                  <dd class="mt-0.5 text-foreground">{{ formatTime(key.completed_at) }}</dd>
                </div>
                <div>
                  <dt>{{ t("providerPage.balance.duration") }}</dt>
                  <dd class="mt-0.5 font-mono text-foreground">
                    {{ t("providerPage.balance.durationMs", { duration: key.duration_ms }) }}
                  </dd>
                </div>
              </dl>
              <p v-if="key.error?.http_status !== null && key.error?.http_status !== undefined" class="text-xs text-red-700">
                {{ t("providerPage.balance.httpStatus", { status: key.error.http_status }) }}
              </p>
            </article>
          </div>

          <div class="hidden min-w-[58rem] md:block">
            <Table>
              <TableHeader sticky>
                <TableRow class="bg-muted/60 hover:bg-muted/60">
                  <TableHead>{{ t("providerPage.balance.key") }}</TableHead>
                  <TableHead>{{ t("providerPage.balance.amount") }}</TableHead>
                  <TableHead>{{ t("providerPage.balance.attemptedAt") }}</TableHead>
                  <TableHead>{{ t("providerPage.balance.completedAt") }}</TableHead>
                  <TableHead>{{ t("providerPage.balance.duration") }}</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                <TableRow v-for="key in item.keys" :key="key.credential_id">
                  <TableCell class="max-w-64">
                    <p class="truncate text-sm font-medium" :title="key.description ?? undefined">
                      {{ key.description || t("providerPage.balance.noDescription") }}
                    </p>
                    <code class="font-mono text-xs text-muted-foreground">{{ keyMask(key) }}</code>
                  </TableCell>
                  <TableCell>
                    <p v-if="keyAmount(key)" class="font-mono text-xs font-semibold">
                      {{ keyAmount(key) }}
                    </p>
                    <div v-else class="max-w-56 text-xs text-red-700">
                      <p>{{ errorLabel(key.error) }}</p>
                      <p v-if="key.error?.http_status !== null && key.error?.http_status !== undefined" class="mt-1 font-mono">
                        {{ t("providerPage.balance.httpStatus", { status: key.error.http_status }) }}
                      </p>
                    </div>
                  </TableCell>
                  <TableCell class="whitespace-nowrap text-xs">{{ formatTime(key.attempted_at) }}</TableCell>
                  <TableCell class="whitespace-nowrap text-xs">{{ formatTime(key.completed_at) }}</TableCell>
                  <TableCell class="whitespace-nowrap font-mono text-xs">
                    {{ t("providerPage.balance.durationMs", { duration: key.duration_ms }) }}
                  </TableCell>
                </TableRow>
              </TableBody>
            </Table>
          </div>
        </ScrollArea>
      </template>

      <DialogFooter>
        <Button variant="outline" @click="emit('update:open', false)">
          {{ t("common.close") }}
        </Button>
      </DialogFooter>
    </DialogScrollContent>
  </Dialog>
</template>
