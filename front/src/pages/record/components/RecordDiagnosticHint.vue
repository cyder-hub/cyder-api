<script setup lang="ts">
import { useI18n } from "vue-i18n";
import { Activity } from "lucide-vue-next";
import HelpHint from "@/components/HelpHint.vue";
import type { RequestDiagnosticOrigin } from "@/services/types";

defineProps<{ diagnostic: RequestDiagnosticOrigin }>();
const { t } = useI18n();
</script>

<template>
  <span class="flex shrink-0" @click.stop @keydown.stop>
    <HelpHint :label="t('recordV2.adminDiagnostic')" side="right" align="start" content-class="w-64">
      <template #icon><Activity class="h-4 w-4" aria-hidden="true" /></template>
      <dl class="space-y-2">
        <div>
          <dt class="text-xs text-gray-500">{{ t('recordV2.diagnosticCase') }}</dt>
          <dd class="text-xs text-gray-900">{{ t(`recordPage.diagnostics.enum.${diagnostic.case_id}`) }}</dd>
        </div>
        <div>
          <dt class="text-xs text-gray-500">{{ t('recordV2.diagnosticEntry') }}</dt>
          <dd class="text-xs text-gray-900">{{ t(`recordPage.diagnostics.enum.${diagnostic.entry_kind}`) }}</dd>
        </div>
        <div>
          <dt class="text-xs text-gray-500">{{ t('recordV2.diagnosticStep') }}</dt>
          <dd class="text-xs text-gray-900">{{ diagnostic.step_ordinal }}</dd>
        </div>
      </dl>
    </HelpHint>
  </span>
</template>
