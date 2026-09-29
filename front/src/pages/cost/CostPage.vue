<script setup lang="ts">
import { RouteName } from "@/router/route-names";
import { computed, onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import { useRouter } from "vue-router";
import { Loader2, RefreshCw } from "lucide-vue-next";
import PageHeader from "@/components/PageHeader.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import * as api from "@/services/costAnalysis";
import type { CostAnalysisReconciliationResult, CostAnalysisStatus, CostAnalysisUsdBackfillRun } from "@/services/types";
import { formatTimestamp } from "@/utils/datetime";
import { normalizeError } from "@/utils/error";

const { t, locale } = useI18n();
const router = useRouter();
const status = ref<CostAnalysisStatus | null>(null);
const backfill = ref<CostAnalysisUsdBackfillRun | null>(null);
const reconciliation = ref<CostAnalysisReconciliationResult | null>(null);
const loading = ref(false);
const action = ref<"reconcile" | "backfill" | null>(null);
const error = ref("");
const now = Date.now();
const startInput = ref(new Date(now - 24 * 60 * 60 * 1000).toISOString().slice(0, 16));
const endInput = ref(new Date(now).toISOString().slice(0, 16));
const range = computed(() => ({ start_time: new Date(startInput.value).getTime(), end_time: new Date(endInput.value).getTime() }));
const validRange = computed(() => Number.isFinite(range.value.start_time) && Number.isFinite(range.value.end_time) && range.value.start_time < range.value.end_time);

const load = async () => {
  loading.value = true;
  error.value = "";
  try {
    [status.value, backfill.value] = await Promise.all([api.getCostAnalysisStatus(), api.getCostAnalysisUsdBackfillStatus()]);
  } catch (cause) {
    error.value = normalizeError(cause, t("costV2.loadFailed")).message;
  } finally {
    loading.value = false;
  }
};
const reconcile = async () => {
  if (!validRange.value) return;
  action.value = "reconcile";
  error.value = "";
  try {
    reconciliation.value = await api.runCostAnalysisReconciliation({ ...range.value, limit: 500 });
    await load();
  } catch (cause) {
    error.value = normalizeError(cause, t("costV2.reconcileFailed")).message;
  } finally {
    action.value = null;
  }
};
const startBackfill = async () => {
  action.value = "backfill";
  error.value = "";
  try {
    backfill.value = await api.startCostAnalysisUsdBackfill();
    await load();
  } catch (cause) {
    error.value = normalizeError(cause, t("costV2.backfillFailed")).message;
  } finally {
    action.value = null;
  }
};
const date = (value: number | null | undefined) => value == null ? t("common.notAvailable") : formatTimestamp(value, locale.value) || t("common.notAvailable");
onMounted(load);
</script>

<template>
  <div class="app-page">
    <div class="app-page-shell space-y-6">
      <PageHeader :title="t('costPage.title')">
        <template #meta><p class="mt-1 max-w-3xl text-sm text-muted-foreground">{{ t("costV2.description") }}</p></template>
        <template #actions>
          <Button variant="outline" :disabled="loading" @click="load"><RefreshCw class="size-4" />{{ t("common.refresh") }}</Button>
        </template>
      </PageHeader>

      <div v-if="loading && !status" class="flex justify-center py-16"><Loader2 class="size-5 animate-spin" /></div>
      <p v-if="error" class="rounded-lg border border-destructive/20 bg-destructive/5 px-4 py-3 text-sm text-destructive" role="alert">{{ error }}</p>

      <section v-if="status" class="rounded-xl border border-border bg-background p-5">
        <div class="flex flex-wrap items-center justify-between gap-3">
          <div><h2 class="text-sm font-semibold">{{ t("costV2.projection") }}</h2><p class="mt-1 text-xs text-muted-foreground">{{ t("costV2.generatedAt", { value: date(status.generated_at) }) }}</p></div>
          <Badge variant="outline">{{ status.projection_mode }}</Badge>
        </div>
        <dl class="mt-4 grid gap-4 text-sm sm:grid-cols-3">
          <div><dt class="text-muted-foreground">{{ t("costV2.schema") }}</dt><dd class="mt-1 font-mono">{{ status.schema_version }}</dd></div>
          <div><dt class="text-muted-foreground">{{ t("costV2.background") }}</dt><dd class="mt-1">{{ status.accepting_background_work ? t("common.yes") : t("common.no") }}</dd></div>
          <div><dt class="text-muted-foreground">{{ t("costV2.requestEvidence") }}</dt><dd class="mt-1"><Button variant="link" class="h-auto p-0" @click="router.push({ name: RouteName.Record })">{{ t("costV2.openRecords") }}</Button></dd></div>
        </dl>
      </section>

      <section class="rounded-xl border border-border bg-background p-5">
        <h2 class="text-sm font-semibold">{{ t("costV2.reconciliation") }}</h2>
        <p class="mt-1 text-xs text-muted-foreground">{{ t("costV2.reconciliationHint") }}</p>
        <div class="mt-4 grid gap-4 sm:grid-cols-2">
          <div><Label for="cost-start">{{ t("costV2.start") }}</Label><Input id="cost-start" v-model="startInput" class="mt-1" type="datetime-local" /></div>
          <div><Label for="cost-end">{{ t("costV2.end") }}</Label><Input id="cost-end" v-model="endInput" class="mt-1" type="datetime-local" /></div>
        </div>
        <p v-if="!validRange" class="mt-2 text-xs text-destructive">{{ t("costV2.invalidRange") }}</p>
        <div class="mt-4 flex flex-wrap items-center gap-3">
          <Button :disabled="!validRange || action !== null" @click="reconcile"><Loader2 v-if="action === 'reconcile'" class="size-4 animate-spin" />{{ t("costV2.runReconciliation") }}</Button>
          <p v-if="reconciliation" class="text-xs text-muted-foreground">{{ t("costV2.reconciliationResult", reconciliation.counts) }}</p>
        </div>
      </section>

      <section class="rounded-xl border border-border bg-background p-5">
        <div class="flex flex-col gap-4 sm:flex-row sm:items-start sm:justify-between">
          <div><h2 class="text-sm font-semibold">{{ t("costV2.usdBackfill") }}</h2><p class="mt-1 text-xs text-muted-foreground">{{ t("costV2.usdBackfillHint") }}</p></div>
          <Button variant="outline" :disabled="action !== null || !status?.accepting_background_work" @click="startBackfill"><Loader2 v-if="action === 'backfill'" class="size-4 animate-spin" />{{ t("costV2.startBackfill") }}</Button>
        </div>
        <dl v-if="backfill" class="mt-4 grid gap-3 text-sm sm:grid-cols-3 lg:grid-cols-6">
          <div><dt class="text-muted-foreground">{{ t("costV2.status") }}</dt><dd class="mt-1">{{ backfill.status }}</dd></div>
          <div><dt class="text-muted-foreground">{{ t("costV2.scanned") }}</dt><dd class="mt-1 font-mono">{{ backfill.scanned_count }}</dd></div>
          <div><dt class="text-muted-foreground">{{ t("costV2.succeeded") }}</dt><dd class="mt-1 font-mono">{{ backfill.succeeded_count }}</dd></div>
          <div><dt class="text-muted-foreground">{{ t("costV2.skipped") }}</dt><dd class="mt-1 font-mono">{{ backfill.skipped_count }}</dd></div>
          <div><dt class="text-muted-foreground">{{ t("costV2.failed") }}</dt><dd class="mt-1 font-mono">{{ backfill.failed_count }}</dd></div>
          <div><dt class="text-muted-foreground">{{ t("costV2.finished") }}</dt><dd class="mt-1">{{ date(backfill.finished_at) }}</dd></div>
        </dl>
        <p v-else class="mt-4 text-sm text-muted-foreground">{{ t("costV2.noBackfill") }}</p>
      </section>
    </div>
  </div>
</template>
