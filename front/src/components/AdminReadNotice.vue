<script setup lang="ts">
import { useI18n } from "vue-i18n";
import { AlertCircle } from "lucide-vue-next";
import { Button } from "@/components/ui/button";
import HelpHint from "@/components/HelpHint.vue";
import type { AdminReadIssue } from "@/composables/adminStatisticsRead";
defineProps<{ issue: AdminReadIssue | null }>();
const emit=defineEmits<{retry:[]}>();
const {t}=useI18n();
</script>
<template>
  <div
    class="my-2 flex flex-wrap items-center gap-2 rounded-lg border border-red-200/80 bg-red-50/80 px-3 py-2 text-xs font-medium text-red-700"
    role="alert"
    data-admin-read-error
  >
    <AlertCircle class="size-3.5 shrink-0 text-red-600" aria-hidden="true" />
    <span>{{ t('adminStatistics.loadFailed') }}</span>
    <HelpHint
      :label="t('adminStatistics.loadFailed')"
      :content="t(`adminStatistics.errors.${issue?.reason ?? 'UNAVAILABLE'}`)"
      class="size-4"
    />
    <Button
      variant="outline"
      size="sm"
      class="ml-auto h-7 min-h-0 sm:h-7 sm:min-h-0 rounded-md border-red-200 bg-white px-2.5 text-xs text-red-700 shadow-none hover:bg-red-50"
      @click="emit('retry')"
    >{{ t('adminStatistics.retry') }}</Button>
  </div>
</template>
