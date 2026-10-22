<script setup lang="ts">
import { useI18n } from "vue-i18n";
import { Loader2 } from "lucide-vue-next";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import SensitiveContentSummary from "@/components/sensitive-content/SensitiveContentSummary.vue";
import type { RequestRecordDetail } from "@/services/types";
defineProps<{ detailLoading: boolean; detailError: string | null; record: RequestRecordDetail | null }>();
defineEmits<{ "retry-detail": [] }>();
const { t, te } = useI18n();
const label = (value: string) => te(`recordPage.diagnostics.enum.${value}`) ? t(`recordPage.diagnostics.enum.${value}`) : t("common.notAvailable");
</script>
<template>
  <div class="p-4 sm:p-6">
    <div v-if="detailLoading" class="flex justify-center py-16"><Loader2 class="size-5 animate-spin" /></div>
    <div v-else-if="detailError" class="py-12 text-center"><p class="text-sm text-destructive">{{ detailError }}</p><Button class="mt-4" variant="outline" @click="$emit('retry-detail')">{{ t("common.retry") }}</Button></div>
    <div v-else-if="record" class="flex flex-col gap-5">
      <SensitiveContentSummary :summary="record.sensitive_content" />
      <dl class="grid grid-cols-1 gap-3 text-sm sm:grid-cols-2">
        <div><dt class="text-xs text-muted-foreground">{{ t('recordV22.terminalStage') }}</dt><dd class="mt-1">{{ label(record.detail.terminal_stage) }}</dd></div>
        <div v-if="record.detail.downstream_http_status !== undefined"><dt class="text-xs text-muted-foreground">{{ t('recordV22.httpStatus') }}</dt><dd class="mt-1">{{ record.detail.downstream_http_status }}</dd></div>
        <div v-if="record.detail.actual_upstream_method"><dt class="text-xs text-muted-foreground">{{ t('recordV22.upstreamMethod') }}</dt><dd class="mt-1 font-mono">{{ record.detail.actual_upstream_method }}</dd></div>
        <div v-if="record.detail.request_contract"><dt class="text-xs text-muted-foreground">{{ t('recordV22.requestContract') }}</dt><dd class="mt-1">{{ label(record.detail.request_contract) }}</dd></div>
      </dl>
      <p v-if="record.detail.error_summary" class="whitespace-pre-wrap break-words text-sm text-destructive">{{ record.detail.error_summary }}</p>
      <dl v-if="record.detail.actual_upstream_url || record.detail.downstream_url" class="flex flex-col gap-3 text-xs">
        <div v-if="record.detail.downstream_url"><dt class="text-muted-foreground">{{ t('recordV22.downstreamUrl') }}</dt><dd class="mt-1 break-all font-mono">{{ record.detail.downstream_url }}</dd></div>
        <div v-if="record.detail.actual_upstream_url"><dt class="text-muted-foreground">{{ t('recordV22.upstreamUrl') }}</dt><dd class="mt-1 break-all font-mono">{{ record.detail.actual_upstream_url }}</dd></div>
      </dl>
      <section v-if="record.detail.patch" class="flex flex-col gap-3 border-t border-border pt-4" data-saved-patch>
        <h3 class="text-sm font-semibold">{{ t('recordV22.patch') }} <Badge variant="outline">{{ t(`recordV22.patchStatuses.${record.detail.patch.result}`) }}</Badge></h3>
        <p v-if="record.detail.patch.planned_rules" class="text-xs">{{ t('recordV22.plannedRules', { count: record.detail.patch.planned_rules.length }) }}</p>
        <p v-if="record.detail.patch.evaluation_issue" class="text-xs text-destructive">{{ t(`recordV22.patchIssues.${record.detail.patch.evaluation_issue.code}`) }}</p>
        <p v-if="record.detail.patch.overrides?.length" class="text-xs">{{ t('recordV22.overrides', { count: record.detail.patch.overrides.length }) }}</p>
        <p v-if="record.detail.patch.conflicts?.length" class="text-xs text-destructive">{{ t('recordV22.conflicts', { count: record.detail.patch.conflicts.length }) }}</p>
        <p v-if="record.detail.patch.failed_rule" class="text-xs">{{ t('recordV22.failedRule', { version: record.detail.patch.failed_rule.version_id, ordinal: record.detail.patch.failed_rule.rule_ordinal }) }}</p>
      </section>
      <template v-for="fx in record.billing.fx" :key="fx.fx_rate_fact_id"><p v-for="(issue, index) in fx.issues" :key="index" class="text-sm text-destructive">{{ t('recordV22.fxOverflow', { use: t(`recordV22.fxUses.${issue.use}`) }) }}</p></template>
    </div>
  </div>
</template>
