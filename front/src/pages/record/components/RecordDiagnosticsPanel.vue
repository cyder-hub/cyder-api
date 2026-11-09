<script setup lang="ts">
import { useI18n } from "vue-i18n";
import { Loader2 } from "lucide-vue-next";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import { Separator } from "@/components/ui/separator";
import SensitiveContentSummary from "@/components/sensitive-content/SensitiveContentSummary.vue";
import RecordTransformSide from "./RecordTransformSide.vue";
import type { RequestDiagnosticFacts } from "@/services/types";
import { formatDate, formatMilliseconds } from "../composables/recordFormat";
defineProps<{ loading: boolean; error: string | null; facts: RequestDiagnosticFacts | null }>();
defineEmits<{ retry: [] }>();
const { t, te } = useI18n();
const label = (value: string) => te(`recordPage.diagnostics.enum.${value}`) ? t(`recordPage.diagnostics.enum.${value}`) : t("common.notAvailable");
</script>

<template>
  <div class="p-4 sm:p-6" data-request-diagnostics>
    <div v-if="loading" class="flex justify-center py-16"><Loader2 class="size-5 animate-spin" /></div>
    <div v-else-if="error" class="flex flex-col items-center gap-4 py-12 text-center"><p class="text-sm text-destructive" role="alert">{{ error }}</p><Button variant="outline" @click="$emit('retry')">{{ t("common.retry") }}</Button></div>
    <div v-else-if="facts" class="flex flex-col gap-6">
      <section class="flex flex-col gap-3" data-processing-basics>
        <h3 class="text-sm font-semibold">{{ t('recordDiagnosticLabels.basicFacts') }}</h3>
        <div class="flex flex-wrap gap-2"><Badge variant="secondary">{{ label(facts.status) }}</Badge><Badge variant="outline">{{ label(facts.detail.terminal_stage) }}</Badge><Badge v-if="facts.request_source === 'ADMIN_DIAGNOSTIC'" variant="outline">{{ t('recordUsageLabels.adminDiagnostic') }}</Badge></div>
        <dl class="grid grid-cols-1 gap-3 text-sm sm:grid-cols-2">
          <div><dt class="text-xs text-muted-foreground">{{ t('recordUsageLabels.requestId') }}</dt><dd class="mt-1 break-all font-mono text-xs">{{ facts.request_id }}</dd></div>
          <div v-if="facts.detail.request_contract"><dt class="text-xs text-muted-foreground">{{ t('recordMoneyLabels.requestContract') }}</dt><dd class="mt-1">{{ label(facts.detail.request_contract) }}</dd></div>
          <div v-if="facts.detail.downstream_url" class="sm:col-span-2"><dt class="text-xs text-muted-foreground">{{ t('recordMoneyLabels.downstreamUrl') }}</dt><dd class="mt-1 break-all font-mono text-xs">{{ facts.detail.downstream_url }}</dd></div>
          <div v-if="facts.detail.downstream_http_status !== undefined"><dt class="text-xs text-muted-foreground">{{ t('recordMoneyLabels.httpStatus') }}</dt><dd class="mt-1">{{ facts.detail.downstream_http_status }}</dd></div>
        </dl>
        <p v-if="facts.error_code" class="break-words text-sm text-destructive">{{ label(facts.error_code) }}</p>
        <p v-if="facts.detail.error_summary" class="whitespace-pre-wrap break-words text-sm text-destructive">{{ facts.detail.error_summary }}</p>
      </section>
      <Separator />
      <RecordTransformSide :title="t('recordDiagnosticLabels.request')" :status="facts.request_transform_status" :side="facts.transform.request" />
      <Separator />
      <section class="flex flex-col gap-5" data-processing-protection>
        <SensitiveContentSummary :summary="facts.sensitive_content" />
        <div class="flex flex-col gap-3" data-saved-patch>
          <h3 class="text-sm font-semibold">{{ t('recordMoneyLabels.patch') }} <Badge v-if="facts.detail.patch" variant="outline">{{ t(`recordMoneyLabels.patchStatuses.${facts.detail.patch.result}`) }}</Badge></h3>
          <template v-if="facts.detail.patch">
            <p v-if="facts.detail.patch.planned_rules" class="text-xs">{{ t('recordMoneyLabels.plannedRules', { count: facts.detail.patch.planned_rules.length }) }}</p>
            <p v-if="facts.detail.patch.evaluation_issue" class="text-xs text-destructive">{{ t(`recordMoneyLabels.patchIssues.${facts.detail.patch.evaluation_issue.code}`) }}</p>
            <p v-if="facts.detail.patch.overrides?.length" class="text-xs">{{ t('recordMoneyLabels.overrides', { count: facts.detail.patch.overrides.length }) }}</p>
            <p v-if="facts.detail.patch.conflicts?.length" class="text-xs text-destructive">{{ t('recordMoneyLabels.conflicts', { count: facts.detail.patch.conflicts.length }) }}</p>
            <p v-if="facts.detail.patch.failed_rule" class="text-xs">{{ t('recordMoneyLabels.failedRule', { version: facts.detail.patch.failed_rule.version_id, ordinal: facts.detail.patch.failed_rule.rule_ordinal }) }}</p>
          </template>
          <p v-else class="text-xs text-muted-foreground">{{ t('recordDiagnosticLabels.patchMissing') }}</p>
        </div>
      </section>
      <Separator />
      <section class="flex flex-col gap-3" data-processing-upstream>
        <h3 class="text-sm font-semibold">{{ t('recordDiagnosticLabels.upstreamFacts') }}</h3>
        <dl class="grid grid-cols-1 gap-3 text-xs sm:grid-cols-2">
          <div v-if="facts.detail.actual_upstream_method"><dt class="text-muted-foreground">{{ t('recordMoneyLabels.upstreamMethod') }}</dt><dd class="mt-1 font-mono">{{ facts.detail.actual_upstream_method }}</dd></div>
          <div v-if="facts.detail.upstream_request_sent_at !== undefined"><dt class="text-muted-foreground">{{ t('recordDiagnosticLabels.sentAt') }}</dt><dd class="mt-1">{{ formatDate(facts.detail.upstream_request_sent_at) }}</dd></div>
          <div v-if="facts.detail.upstream_response_headers_after_ms !== undefined"><dt class="text-muted-foreground">{{ t('recordDiagnosticLabels.responseHeaders') }}</dt><dd class="mt-1 font-mono">{{ formatMilliseconds(facts.detail.upstream_response_headers_after_ms) }}</dd></div>
          <div v-if="facts.detail.upstream_first_body_chunk_after_ms !== undefined"><dt class="text-muted-foreground">{{ t('recordDiagnosticLabels.firstBody') }}</dt><dd class="mt-1 font-mono">{{ formatMilliseconds(facts.detail.upstream_first_body_chunk_after_ms) }}</dd></div>
          <div v-if="facts.detail.actual_upstream_url" class="sm:col-span-2"><dt class="text-muted-foreground">{{ t('recordMoneyLabels.upstreamUrl') }}</dt><dd class="mt-1 break-all font-mono">{{ facts.detail.actual_upstream_url }}</dd></div>
        </dl>
        <p v-if="!facts.detail.actual_upstream_method && !facts.detail.actual_upstream_url && facts.detail.upstream_request_sent_at === undefined" class="text-xs text-muted-foreground">{{ t('recordDiagnosticLabels.upstreamMissing') }}</p>
      </section>
      <Separator />
      <RecordTransformSide :title="t('recordDiagnosticLabels.response')" :status="facts.response_transform_status" :side="facts.transform.response" />
    </div>
  </div>
</template>
