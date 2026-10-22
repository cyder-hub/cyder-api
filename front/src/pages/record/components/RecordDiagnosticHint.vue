<script setup lang="ts">
import { useI18n } from "vue-i18n";
import { Activity } from "lucide-vue-next";
import HelpHint from "@/components/HelpHint.vue";
import type { RequestRecordListItem } from "@/services/types";
defineProps<{ record: RequestRecordListItem }>();
const { t, te } = useI18n();
const label = (value: string | null) => value && te(`recordPage.diagnostics.enum.${value}`) ? t(`recordPage.diagnostics.enum.${value}`) : t("common.notAvailable");
</script>
<template>
  <span class="flex shrink-0" @click.stop @keydown.stop>
    <HelpHint :label="t('recordV2.adminDiagnostic')" side="right" align="start" content-class="w-64">
      <template #icon><Activity class="size-4" aria-hidden="true" /></template>
      <dl class="flex flex-col gap-2"><div><dt class="text-xs text-muted-foreground">{{ t('recordV2.diagnosticCase') }}</dt><dd class="text-xs">{{ label(record.diagnostic_case_id) }}</dd></div><div><dt class="text-xs text-muted-foreground">{{ t('recordV2.diagnosticEntry') }}</dt><dd class="text-xs">{{ label(record.diagnostic_entry_kind) }}</dd></div><div v-if="record.diagnostic_step_ordinal !== null"><dt class="text-xs text-muted-foreground">{{ t('recordV2.diagnosticStep') }}</dt><dd class="text-xs">{{ record.diagnostic_step_ordinal }}</dd></div></dl>
    </HelpHint>
  </span>
</template>
