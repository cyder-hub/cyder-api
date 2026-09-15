<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import { Badge } from "@/components/ui/badge";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { getProviderRuntimeSnapshot } from "@/services/providerRuntime";
import type { ProviderRuntimeItem } from "@/services/types";
import { formatTimestamp } from "@/utils/datetime";
import { sourceProfileLabel } from "@/pages/provider-edit/composables/sourceProfileContract";

const { t } = useI18n();
const items = ref<ProviderRuntimeItem[]>([]);
const showSuccessRate = computed(() => items.value.some((item) => item.success_rate != null));
const showTtft = computed(() => items.value.some((item) => item.avg_ttft_ms != null));
const showLatency = computed(() => items.value.some((item) => item.avg_total_latency_ms != null));
const showLastRequest = computed(() => items.value.some((item) => item.last_request_at != null));
onMounted(async () => {
  try {
    const response = await getProviderRuntimeSnapshot({ window: "1h", sort: "request_count", direction: "desc" });
    items.value = response.items.filter((item) => item.request_count > 0);
  } catch { items.value = []; }
});
</script>

<template>
  <section v-if="items.length" id="runtime" class="border border-border bg-background">
    <h2 class="border-b border-border px-4 py-3 text-sm font-semibold">{{ t("dashboard.activeRuntime.title") }}</h2>
    <div class="overflow-hidden">
      <Table scroll container-class="h-auto max-h-[20rem]"><TableHeader sticky><TableRow class="bg-muted/50 hover:bg-muted/50"><TableHead>{{ t("dashboard.activeRuntime.provider") }}</TableHead><TableHead>{{ t("dashboard.activeRuntime.requests") }}</TableHead><TableHead v-if="showSuccessRate">{{ t("dashboard.activeRuntime.successRate") }}</TableHead><TableHead v-if="showTtft">TTFT</TableHead><TableHead v-if="showLatency">{{ t("dashboard.activeRuntime.latency") }}</TableHead><TableHead v-if="showLastRequest">{{ t("dashboard.activeRuntime.lastRequest") }}</TableHead></TableRow></TableHeader>
        <TableBody><TableRow v-for="item in items" :key="item.source_id"><TableCell><p class="font-medium">{{ item.provider_name }}</p><p class="mt-1 text-xs text-muted-foreground">{{ sourceProfileLabel(item.source_profile_type) }}</p></TableCell><TableCell class="font-mono text-xs">{{ item.request_count }}</TableCell><TableCell v-if="showSuccessRate"><Badge v-if="item.success_rate != null" variant="outline" :class="item.runtime_level === 'degraded' && 'border-amber-300 bg-amber-50 text-amber-800'">{{ `${(item.success_rate * 100).toFixed(1)}%` }}</Badge></TableCell><TableCell v-if="showTtft" class="font-mono text-xs">{{ item.avg_ttft_ms == null ? '' : `${Math.round(item.avg_ttft_ms)} ms` }}</TableCell><TableCell v-if="showLatency" class="font-mono text-xs">{{ item.avg_total_latency_ms == null ? '' : `${Math.round(item.avg_total_latency_ms)} ms` }}</TableCell><TableCell v-if="showLastRequest" class="text-xs text-muted-foreground">{{ item.last_request_at == null ? '' : formatTimestamp(item.last_request_at) }}</TableCell></TableRow></TableBody>
      </Table>
    </div>
  </section>
</template>
