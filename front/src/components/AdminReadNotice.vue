<script setup lang="ts">
import { useI18n } from "vue-i18n";
import { Button } from "@/components/ui/button";
import HelpHint from "@/components/HelpHint.vue";
import type { AdminReadIssue } from "@/composables/adminStatisticsRead";
defineProps<{ issue: AdminReadIssue | null }>();
const emit=defineEmits<{retry:[]}>();
const {t}=useI18n();
</script>
<template>
  <div class="my-3 flex flex-wrap items-center gap-2 text-sm text-destructive" role="alert" data-admin-read-error>
    <span>{{t('adminStatistics.loadFailed')}}</span><HelpHint :label="t('adminStatistics.loadFailed')" :content="t(`adminStatistics.errors.${issue?.reason ?? 'UNAVAILABLE'}`)" />
    <Button v-if="issue?.reason !== 'DEFINITION_CONFLICT'" variant="outline" size="sm" @click="emit('retry')">{{t('adminStatistics.retry')}}</Button>
  </div>
</template>
