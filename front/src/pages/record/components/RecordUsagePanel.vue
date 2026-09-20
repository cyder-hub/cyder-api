<template>
  <section class="space-y-5" data-record-usage-v2>
    <div class="flex flex-wrap items-center gap-2">
      <Badge variant="outline">{{ label(record.usage_completeness) }}</Badge>
      <Badge variant="outline">{{ label(record.usage_finality) }}</Badge>
    </div>

    <div v-if="componentOrdinals.length" class="space-y-4">
      <article v-for="ordinal in componentOrdinals" :key="ordinal" class="rounded-lg border border-border">
        <header class="border-b border-border bg-muted/30 px-4 py-3">
          <h3 class="text-sm font-semibold">{{ t("recordV2.component", { ordinal }) }}</h3>
        </header>
        <div class="divide-y divide-border">
          <div v-for="quantity in quantitiesFor(ordinal)" :key="quantity.quantity_ordinal" class="grid gap-2 px-4 py-3 text-xs sm:grid-cols-[minmax(0,1fr)_auto]">
            <div class="min-w-0">
              <p class="font-medium">{{ quantityLabel(quantity) }}</p>
              <p class="mt-1 break-words text-muted-foreground">{{ label(quantity.accounting_role) }} · {{ label(quantity.observation_scope) }}<span v-if="quantity.source"> · {{ label(quantity.source) }}</span></p>
              <p v-if="quantity.unknown_reason" class="mt-1 break-words text-destructive">{{ quantity.unknown_reason }}</p>
            </div>
            <p class="font-mono text-sm font-semibold">{{ quantity.quantity == null ? t("common.notAvailable") : number(quantity.quantity) }}</p>
          </div>
        </div>
      </article>
    </div>
    <p v-else class="text-sm text-muted-foreground">{{ t("recordV2.noUsage") }}</p>

    <div>
      <h3 class="text-sm font-semibold">{{ t("recordV2.imageResults") }}</h3>
      <div v-if="record.image_results.length" class="mt-3 grid gap-3 lg:grid-cols-2">
        <article v-for="image in record.image_results" :key="`${image.component_ordinal}:${image.result_ordinal}`" class="rounded-lg border border-border p-4">
          <div class="flex items-start justify-between gap-3">
            <div>
              <p class="font-mono text-xs">{{ image.result_id }}</p>
              <p class="mt-1 text-xs text-muted-foreground">{{ label(image.result_class) }} · {{ label(image.source) }}</p>
            </div>
            <Badge variant="outline">{{ t("recordV2.component", { ordinal: image.component_ordinal }) }}</Badge>
          </div>
          <dl class="mt-4 grid grid-cols-3 gap-3 text-xs">
            <div><dt class="text-muted-foreground">{{ t("recordV2.produced") }}</dt><dd class="mt-1 font-medium">{{ t("common.yes") }}</dd></div>
            <div><dt class="text-muted-foreground">{{ t("recordV2.materialized") }}</dt><dd class="mt-1 font-medium">{{ image.projected ? t("common.yes") : t("common.no") }}</dd></div>
            <div><dt class="text-muted-foreground">{{ t("recordV2.delivery") }}</dt><dd class="mt-1 font-medium">{{ deliveryLabel }}</dd></div>
          </dl>
          <dl class="mt-4 grid gap-2 text-xs sm:grid-cols-2">
            <div><dt class="text-muted-foreground">{{ t("recordV2.dimensions") }}</dt><dd class="mt-1 font-mono">{{ image.width == null || image.height == null ? t("common.notAvailable") : `${image.width}×${image.height}` }}</dd></div>
            <div><dt class="text-muted-foreground">{{ t("recordV2.resolution") }}</dt><dd class="mt-1">{{ spec(image.resolution_namespace, image.resolution_value) }}</dd></div>
            <div><dt class="text-muted-foreground">{{ t("recordV2.quality") }}</dt><dd class="mt-1">{{ spec(image.quality_namespace, image.quality_value) }}</dd></div>
          </dl>
        </article>
      </div>
      <p v-else class="mt-2 text-sm text-muted-foreground">{{ t("recordV2.noImages") }}</p>
    </div>
  </section>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import { Badge } from "@/components/ui/badge";
import type { RequestRecordDetail, RequestUsageQuantity } from "@/services/types";

const props = defineProps<{ record: RequestRecordDetail }>();
const { t, te } = useI18n();
const number = (value: number) => new Intl.NumberFormat().format(value);
const label = (value: string | null) => {
  if (!value) return t("common.notAvailable");
  const key = `recordPage.diagnostics.enum.${value}`;
  return te(key) ? t(key) : value;
};
const componentOrdinals = computed(() => [...new Set(props.record.usage_quantities.map((item) => item.component_ordinal))].sort((a, b) => a - b));
const quantitiesFor = (ordinal: number) => props.record.usage_quantities.filter((item) => item.component_ordinal === ordinal);
const quantityLabel = (item: RequestUsageQuantity) =>
  [item.measure, item.direction, item.modality, item.cache_kind, item.purpose]
    .filter((part) => part && part !== "NONE")
    .map((part) => label(part))
    .join(" · ");
const spec = (namespace: string | null, value: string | null) => namespace && value ? `${namespace} / ${value}` : t("common.notAvailable");
const deliveryLabel = computed(() => `${label(props.record.terminal_stage)} · ${label(props.record.visibility)}`);
</script>
