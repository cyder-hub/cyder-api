<script setup lang="ts">
import { Loader2, RefreshCcw, RotateCcw } from "lucide-vue-next";

import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { useAppI18n } from "@/i18n";
import { COST_ANALYSIS_PROJECTION_SCHEMA_UPGRADE_REQUIRED } from "@/services/costAnalysis";
import type {
  CostAnalysisReconciliationResult,
  CostAnalysisStatus,
} from "@/services/types";
import { formatNumberValue } from "@/utils/number";

defineProps<{
  open: boolean;
  status: CostAnalysisStatus | null;
  reconciliation: CostAnalysisReconciliationResult | null;
  reconciliationLoading: boolean;
  reconciliationError: string | null;
  rebuildLoading: boolean;
  rebuildError: string | null;
}>();

const emit = defineEmits<{
  close: [];
  preview: [];
  run: [];
  rebuild: [];
}>();

const { t } = useAppI18n();
</script>

<template>
  <Dialog :open="open" @update:open="(value) => !value && emit('close')">
    <DialogContent class="sm:max-w-2xl">
      <DialogHeader>
        <DialogTitle>{{ t("costPage.recovery.title") }}</DialogTitle>
        <DialogDescription>{{ t("costPage.recovery.description") }}</DialogDescription>
      </DialogHeader>

      <div class="space-y-4">
        <section class="rounded-lg border border-gray-200 p-4">
          <h3 class="text-sm font-semibold text-gray-900">{{ t("costPage.recovery.reconciliationTitle") }}</h3>
          <p class="mt-1 text-xs leading-5 text-gray-500">{{ t("costPage.recovery.reconciliationDescription") }}</p>
          <div v-if="reconciliation" class="mt-3 grid grid-cols-2 gap-2 sm:grid-cols-3">
            <div v-for="item in [
              { key: 'scanned', label: t('costPage.recovery.counts.scanned'), value: reconciliation.counts.scanned },
              { key: 'pending', label: t('costPage.recovery.counts.pending'), value: reconciliation.counts.pending },
              { key: 'missing', label: t('costPage.recovery.counts.missing'), value: reconciliation.counts.missing_projection },
              { key: 'conflict', label: t('costPage.recovery.counts.conflict'), value: reconciliation.counts.fingerprint_conflict },
              { key: 'corrupt', label: t('costPage.recovery.counts.corrupt'), value: reconciliation.counts.corrupt_child },
              { key: 'invalid', label: t('costPage.recovery.counts.invalid'), value: reconciliation.counts.invalid_reference },
              { key: 'failed', label: t('costPage.recovery.counts.failed'), value: reconciliation.counts.failed },
              { key: 'repaired', label: t('costPage.recovery.counts.repaired'), value: reconciliation.counts.repaired },
            ]" :key="item.key" class="rounded-md bg-gray-50 px-3 py-2">
              <p class="text-[11px] text-gray-500">{{ item.label }}</p>
              <p class="mt-0.5 font-mono text-sm text-gray-900">{{ formatNumberValue(item.value) }}</p>
            </div>
          </div>
          <p v-if="reconciliationError" class="mt-3 text-sm text-red-700" role="alert">{{ reconciliationError }}</p>
          <div class="mt-3 flex flex-col gap-2 sm:flex-row">
            <Button variant="outline" class="w-full sm:w-auto" :disabled="reconciliationLoading || rebuildLoading" @click="emit('preview')">
              <Loader2 v-if="reconciliationLoading" class="h-4 w-4 animate-spin" />
              <RefreshCcw v-else class="h-4 w-4" />
              {{ t("costPage.recovery.preview") }}
            </Button>
            <Button class="w-full sm:w-auto" :disabled="reconciliationLoading || rebuildLoading || !reconciliation" @click="emit('run')">
              {{ t("costPage.recovery.run") }}
            </Button>
          </div>
        </section>

        <section class="rounded-lg border border-red-200 bg-red-50/50 p-4">
          <h3 class="text-sm font-semibold text-red-900">{{ t("costPage.recovery.rebuildTitle") }}</h3>
          <p class="mt-1 text-xs leading-5 text-red-700">{{ status?.last_safe_error_code === COST_ANALYSIS_PROJECTION_SCHEMA_UPGRADE_REQUIRED ? t("costPage.recovery.upgradeRebuildDescription") : t("costPage.recovery.rebuildDescription") }}</p>
          <p v-if="rebuildError" class="mt-3 text-sm text-red-700" role="alert">{{ rebuildError }}</p>
          <Button variant="destructive" class="mt-3 w-full sm:w-auto" :disabled="rebuildLoading || reconciliationLoading || status?.mode === 'REBUILDING'" @click="emit('rebuild')">
            <Loader2 v-if="rebuildLoading" class="h-4 w-4 animate-spin" />
            <RotateCcw v-else class="h-4 w-4" />
            {{ t("costPage.recovery.rebuild") }}
          </Button>
        </section>
      </div>

      <DialogFooter>
        <Button variant="secondary" class="w-full sm:w-auto" @click="emit('close')">
          {{ t("common.close") }}
        </Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>
</template>
