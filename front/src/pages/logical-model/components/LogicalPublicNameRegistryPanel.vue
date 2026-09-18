<script setup lang="ts">
import { AlertTriangle, Loader2, RefreshCcw } from "lucide-vue-next";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import type { LogicalPublicNameRegistryReport } from "@/services/types";

defineProps<{
  report: LogicalPublicNameRegistryReport | null;
  loading: boolean;
  error: string | null;
}>();

defineEmits<{ refresh: [] }>();
</script>

<template>
  <section class="space-y-4 rounded-xl border border-gray-200 bg-white p-4 sm:p-5">
    <div class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
      <div class="min-w-0">
        <h2 class="text-base font-semibold text-gray-900">{{ $t("logicalModelPage.registry.title") }}</h2>
        <p class="mt-1 text-sm leading-5 text-gray-500">{{ $t("logicalModelPage.registry.description") }}</p>
      </div>
      <Button variant="outline" size="sm" class="w-full sm:w-auto" :disabled="loading" @click="$emit('refresh')">
        <Loader2 v-if="loading" class="mr-1.5 h-4 w-4 animate-spin" />
        <RefreshCcw v-else class="mr-1.5 h-4 w-4" />
        {{ $t("common.refresh") }}
      </Button>
    </div>

    <div v-if="error" role="alert" class="rounded-lg border border-red-200 bg-red-50 px-3.5 py-3 text-sm text-red-700">
      {{ error }}
    </div>
    <div v-else-if="loading && !report" class="flex items-center justify-center py-8 text-sm text-gray-500">
      <Loader2 class="mr-2 h-5 w-5 animate-spin" />
      {{ $t("logicalModelPage.registry.loading") }}
    </div>
    <template v-else-if="report">
      <div class="grid grid-cols-3 gap-3">
        <div v-for="item in [
          ['families', report.families.length],
          ['names', report.entries.length],
          ['diagnostics', report.diagnostics.length],
        ]" :key="String(item[0])" class="rounded-lg border border-gray-200 bg-gray-50 px-3 py-3">
          <p class="text-[11px] font-medium uppercase tracking-wide text-gray-500">{{ $t(`logicalModelPage.registry.counts.${item[0]}`) }}</p>
          <p class="mt-1 font-mono text-lg text-gray-900">{{ item[1] }}</p>
        </div>
      </div>

      <div v-if="report.diagnostics.length" class="space-y-2 rounded-lg border border-red-200 bg-red-50/50 p-3.5">
        <div class="flex items-center gap-2 text-sm font-medium text-red-800">
          <AlertTriangle class="h-4 w-4" />
          {{ $t("logicalModelPage.registry.untrusted") }}
        </div>
        <div v-for="diagnostic in report.diagnostics" :key="`${diagnostic.key.kind}-${diagnostic.key.public_name}-${diagnostic.key.variant_ids.join('-')}`" class="border-t border-red-100 pt-2 first:border-0 first:pt-0">
          <p class="text-xs font-medium text-red-800">{{ $t(`publicNameImpact.diagnostic.${diagnostic.key.kind}`) }}</p>
          <p class="mt-1 break-all font-mono text-[11px] text-red-700">
            {{ diagnostic.key.public_name || "-" }} · Logical {{ diagnostic.key.logical_model_ids.map((id) => `#${id}`).join(", ") || "-" }} · Provider {{ diagnostic.key.provider_ids.map((id) => `#${id}`).join(", ") || "-" }} · Variant {{ diagnostic.key.variant_ids.map((id) => `#${id}`).join(", ") || "-" }}
          </p>
        </div>
      </div>

      <div class="space-y-3">
        <article v-for="family in report.families" :key="family.logical_model_id" class="rounded-lg border border-gray-200 px-3.5 py-3">
          <div class="flex flex-col gap-2 sm:flex-row sm:items-start sm:justify-between">
            <div class="min-w-0">
              <p class="break-all font-mono text-sm font-medium text-gray-900">{{ family.base_name }}</p>
              <p class="mt-1 text-xs text-gray-500">Logical #{{ family.logical_model_id }} · Provider {{ family.provider_id ? `#${family.provider_id}` : "-" }} · {{ $t("logicalModelPage.registry.contractCount", { count: family.declared_request_contracts.length }) }}</p>
            </div>
            <Badge variant="outline" class="w-fit font-mono text-[11px]">{{ $t("logicalModelPage.registry.nameCount", { count: family.entries.length }) }}</Badge>
          </div>
          <div class="mt-3 flex flex-wrap gap-2">
            <Badge v-for="entry in family.entries" :key="entry.public_name" variant="outline" class="max-w-full break-all font-mono text-[11px]">
              {{ entry.public_name }}
            </Badge>
          </div>
          <div v-for="entry in family.entries.filter((item) => item.provenance.length)" :key="`${entry.public_name}-provenance`" class="mt-2 break-words font-mono text-[11px] text-gray-500">
            {{ entry.public_name }}: {{ entry.provenance.map((item) => `Provider #${item.provider_id} / ${item.request_contract} / Variant #${item.variant_id}`).join(" · ") }}
          </div>
        </article>
      </div>
    </template>
  </section>
</template>
