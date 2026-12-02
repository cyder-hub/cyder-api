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
    <HelpHint :label="t('recordUsageLabels.adminDiagnostic')" side="right" align="start" content-class="w-64">
      <template #icon><Activity class="size-4" aria-hidden="true" /></template>
      <dl><dt class="text-xs text-muted-foreground">{{ t('recordUsageLabels.selectedChannelApi') }}</dt><dd class="text-xs">{{ label(record.channel_type) }} · {{ label(record.api_id) }}</dd></dl>
    </HelpHint>
  </span>
</template>
