<script setup lang="ts">
import { Download, Loader2, ShieldAlert } from "lucide-vue-next";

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
import type {
  CostAnalysisExportPreview,
  CostAnalysisFilter,
} from "@/services/types";
import { formatTimestamp } from "@/utils/datetime";
import { formatNumberValue } from "@/utils/number";

defineProps<{
  open: boolean;
  preview: CostAnalysisExportPreview | null;
  loading: boolean;
  error: string | null;
  filters: CostAnalysisFilter;
}>();

const emit = defineEmits<{
  close: [];
  confirm: [];
}>();

const { t, locale } = useAppI18n();
</script>

<template>
  <Dialog :open="open" @update:open="(value) => !value && emit('close')">
    <DialogContent>
      <DialogHeader>
        <DialogTitle>{{ t("costPage.export.title") }}</DialogTitle>
        <DialogDescription>{{ t("costPage.export.description") }}</DialogDescription>
      </DialogHeader>

      <div v-if="loading && !preview" class="flex items-center justify-center py-8 text-sm text-gray-500">
        <Loader2 class="mr-2 h-4 w-4 animate-spin" />
        {{ t("costPage.export.previewing") }}
      </div>
      <div v-else-if="preview" class="space-y-3">
        <dl class="grid grid-cols-1 gap-px overflow-hidden rounded-lg border border-gray-200 bg-gray-100 sm:grid-cols-2">
          <div class="bg-white p-3">
            <dt class="text-xs text-gray-500">{{ t("costPage.export.rows") }}</dt>
            <dd class="mt-1 font-mono text-sm text-gray-900">{{ formatNumberValue(preview.exact_row_count) }}</dd>
          </div>
          <div class="bg-white p-3">
            <dt class="text-xs text-gray-500">{{ t("costPage.export.timezone") }}</dt>
            <dd class="mt-1 font-mono text-sm text-gray-900">{{ preview.effective_timezone }}</dd>
          </div>
          <div class="bg-white p-3 sm:col-span-2">
            <dt class="text-xs text-gray-500">{{ t("costPage.export.range") }}</dt>
            <dd class="mt-1 text-sm text-gray-900">
              {{ formatTimestamp(preview.range.start_time, locale) }} —
              {{ formatTimestamp(preview.range.end_time, locale) }}
            </dd>
          </div>
        </dl>
        <div class="flex gap-3 rounded-lg border border-amber-200 bg-amber-50 p-3 text-sm leading-6 text-amber-800">
          <ShieldAlert class="mt-0.5 h-4 w-4 shrink-0" />
          <p>{{ t("costPage.export.sensitiveWarning") }}</p>
        </div>
        <section class="rounded-lg border border-gray-200 p-3" aria-labelledby="cost-export-identity-title">
          <h3 id="cost-export-identity-title" class="text-sm font-semibold text-gray-900">{{ t("costPage.export.identityTitle") }}</h3>
          <p class="mt-1 text-xs leading-5 text-gray-500">{{ t("costPage.export.identityDescription") }}</p>
          <dl class="mt-3 grid grid-cols-1 gap-3 text-xs sm:grid-cols-3">
            <div class="rounded-md bg-gray-50 p-2.5">
              <dt class="text-gray-500">{{ t("costPage.export.requestedIdentity") }}</dt>
              <dd class="mt-1 font-mono text-gray-900">{{ filters.requested_model_namespace ?? t("costPage.filter.all") }} · {{ filters.requested_model_variant ?? t("costPage.filter.all") }}</dd>
            </div>
            <div class="rounded-md bg-gray-50 p-2.5">
              <dt class="text-gray-500">{{ t("costPage.export.logicalIdentity") }}</dt>
              <dd class="mt-1 font-mono text-gray-900">{{ filters.logical_model_id ? `#${filters.logical_model_id}` : t("costPage.filter.all") }}</dd>
            </div>
            <div class="rounded-md bg-gray-50 p-2.5">
              <dt class="text-gray-500">{{ t("costPage.export.physicalIdentity") }}</dt>
              <dd class="mt-1 font-mono text-gray-900">P {{ filters.provider_id ? `#${filters.provider_id}` : t("costPage.filter.all") }} · M {{ filters.model_id ? `#${filters.model_id}` : t("costPage.filter.all") }} · API {{ filters.channel_type ?? t("costPage.filter.all") }} / {{ filters.api_id ?? t("costPage.filter.all") }}</dd>
            </div>
          </dl>
        </section>
      </div>
      <p v-if="error" class="text-sm text-red-700" role="alert">{{ error }}</p>

      <DialogFooter class="flex-col-reverse sm:flex-row">
        <Button variant="secondary" class="w-full sm:w-auto" :disabled="loading" @click="emit('close')">
          {{ t("common.cancel") }}
        </Button>
        <Button class="w-full sm:w-auto" :disabled="loading || !preview || preview.exact_row_count === 0" @click="emit('confirm')">
          <Loader2 v-if="loading" class="h-4 w-4 animate-spin" />
          <Download v-else class="h-4 w-4" />
          {{ t("costPage.export.confirm") }}
        </Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>
</template>
