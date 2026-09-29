<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import { useRouter } from "vue-router";
import { RouteName } from "@/router/route-names";
import { Loader2, RefreshCw } from "lucide-vue-next";
import PageHeader from "@/components/PageHeader.vue";
import StatsStrip from "@/components/StatsStrip.vue";
import { Button } from "@/components/ui/button";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { getProviderRuntimeSnapshot } from "@/services/providerRuntime";
import type { ProviderRuntimeSnapshot, ProviderRuntimeWindow } from "@/services/types";
import { formatTimestamp } from "@/utils/datetime";
import { normalizeError } from "@/utils/error";

const { t, locale } = useI18n();
const router = useRouter();
const windowValue = ref<ProviderRuntimeWindow>("1h");
const snapshot = ref<ProviderRuntimeSnapshot | null>(null);
const loading = ref(false);
const error = ref("");
const load = async () => {
  loading.value = true;
  error.value = "";
  try { snapshot.value = await getProviderRuntimeSnapshot({ window: windowValue.value }); }
  catch (cause) { error.value = normalizeError(cause, t("common.unknownError")).message; }
  finally { loading.value = false; }
};
const summary = computed(() => {
  const items = snapshot.value?.items ?? [];
  return [
    { key: "providers", label: t("providerRuntimeV2.providers"), value: items.length },
    { key: "requests", label: t("providerRuntimeV2.requests"), value: items.reduce((sum, item) => sum + item.request_count, 0) },
    { key: "success", label: t("providerRuntimeV2.success"), value: items.reduce((sum, item) => sum + item.success_count, 0) },
    { key: "errors", label: t("providerRuntimeV2.errors"), value: items.reduce((sum, item) => sum + item.error_count, 0) },
    { key: "cancelled", label: t("providerRuntimeV2.cancelled"), value: items.reduce((sum, item) => sum + item.cancelled_count, 0) },
  ];
});
const date = (value: number | null) => value == null ? t("common.notAvailable") : formatTimestamp(value, locale.value) || t("common.notAvailable");
onMounted(load);
</script>

<template>
  <div class="app-page">
    <div class="app-page-shell space-y-6">
      <PageHeader :title="t('providerRuntimePage.title')">
        <template #actions>
          <Select v-model="windowValue" @update:model-value="load">
            <SelectTrigger class="w-full sm:w-36"><SelectValue /></SelectTrigger>
            <SelectContent><SelectItem v-for="value in ['15m', '1h', '6h', '24h']" :key="value" :value="value">{{ t(`providerRuntimePage.window.${value}`) }}</SelectItem></SelectContent>
          </Select>
          <Button variant="outline" :disabled="loading" @click="load"><RefreshCw class="size-4" />{{ t("common.refresh") }}</Button>
        </template>
      </PageHeader>
      <p v-if="snapshot" class="text-xs text-muted-foreground">{{ t("providerRuntimeV2.generatedAt", { value: date(snapshot.generated_at) }) }}</p>
      <p v-if="error" class="rounded-lg border border-destructive/20 bg-destructive/5 px-4 py-3 text-sm text-destructive">{{ error }}</p>
      <div v-if="loading && !snapshot" class="flex justify-center py-16"><Loader2 class="size-5 animate-spin" /></div>
      <template v-if="snapshot">
        <StatsStrip :items="summary" />
        <section class="rounded-xl border border-border bg-background">
          <div v-if="snapshot.items.length" class="divide-y divide-border md:hidden">
            <button v-for="item in snapshot.items" :key="item.provider_id" type="button" class="w-full p-4 text-left focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset" @click="router.push({ name: RouteName.ProviderEdit, params: { id: item.provider_id } })">
              <strong class="text-sm">{{ t("providerRuntimeV2.provider", { id: item.provider_id }) }}</strong>
              <dl class="mt-3 grid grid-cols-2 gap-3 text-xs">
                <div><dt class="text-muted-foreground">{{ t("providerRuntimeV2.requests") }}</dt><dd class="mt-1 font-mono">{{ item.request_count }}</dd></div>
                <div><dt class="text-muted-foreground">{{ t("providerRuntimeV2.errors") }}</dt><dd class="mt-1 font-mono">{{ item.error_count }}</dd></div>
                <div><dt class="text-muted-foreground">{{ t("providerRuntimeV2.lastRequest") }}</dt><dd class="mt-1">{{ date(item.last_request_at) }}</dd></div>
                <div><dt class="text-muted-foreground">{{ t("providerRuntimeV2.lastError") }}</dt><dd class="mt-1">{{ date(item.last_error_at) }}</dd></div>
              </dl>
            </button>
          </div>
          <div v-if="snapshot.items.length" class="app-table-region hidden md:block">
            <Table scroll><TableHeader sticky><TableRow><TableHead>{{ t("providerRuntimeV2.providerId") }}</TableHead><TableHead>{{ t("providerRuntimeV2.requests") }}</TableHead><TableHead>{{ t("providerRuntimeV2.success") }}</TableHead><TableHead>{{ t("providerRuntimeV2.errors") }}</TableHead><TableHead>{{ t("providerRuntimeV2.cancelled") }}</TableHead><TableHead>{{ t("providerRuntimeV2.lastRequest") }}</TableHead><TableHead>{{ t("providerRuntimeV2.lastError") }}</TableHead></TableRow></TableHeader>
            <TableBody><TableRow v-for="item in snapshot.items" :key="item.provider_id" tabindex="0" class="cursor-pointer" @click="router.push({ name: RouteName.ProviderEdit, params: { id: item.provider_id } })" @keydown.enter="router.push({ name: RouteName.ProviderEdit, params: { id: item.provider_id } })"><TableCell class="font-mono">{{ item.provider_id }}</TableCell><TableCell>{{ item.request_count }}</TableCell><TableCell>{{ item.success_count }}</TableCell><TableCell>{{ item.error_count }}</TableCell><TableCell>{{ item.cancelled_count }}</TableCell><TableCell>{{ date(item.last_request_at) }}</TableCell><TableCell>{{ date(item.last_error_at) }}</TableCell></TableRow></TableBody></Table>
          </div>
          <p v-else class="p-8 text-center text-sm text-muted-foreground">{{ t("providerRuntimeV2.empty") }}</p>
        </section>
      </template>
    </div>
  </div>
</template>
