<template>
  <div class="p-4 sm:p-6">
    <div v-if="loading" class="flex justify-center py-16"><Loader2 class="size-5 animate-spin" /></div>
    <div v-else-if="error" class="py-12 text-center">
      <p class="text-sm text-destructive">{{ error }}</p>
      <Button class="mt-4" variant="outline" @click="$emit('retry')">{{ t("common.retry") }}</Button>
    </div>
    <div v-else-if="record" class="space-y-7">
      <section>
        <div class="flex flex-wrap items-center gap-2">
          <Badge :variant="getStatusBadgeVariant(record.status)">{{ label(record.status) }}</Badge>
          <Badge variant="outline">{{ label(record.operation) }}</Badge>
          <Badge variant="outline">{{ label(record.terminal_stage) }}</Badge>
          <Badge v-if="record.diagnostic" variant="secondary">{{ t("recordV2.adminDiagnostic") }}</Badge>
        </div>
        <dl class="mt-4 grid gap-4 text-sm sm:grid-cols-2 lg:grid-cols-4">
          <Field :label="t('recordV2.requestId')" :value="record.request_id" mono />
          <Field :label="t('recordPage.table.model')" :value="record.requested_model_name" />
          <Field :label="t('recordPage.table.user')" :value="record.user_name" />
          <Field :label="t('recordPage.detail.fields.apiKey')" :value="record.api_key_name" data-record-key-name />
          <Field :label="t('recordPage.detail.fields.apiKeyMask')" :value="record.api_key_mask" mono data-record-key-mask />
          <Field v-if="record.provider_name" :label="t('recordPage.detail.fields.provider')" :value="record.provider_name" data-record-provider-name />
          <Field v-if="record.provider_credential_mask" :label="t('recordPage.detail.fields.providerCredentialMask')" :value="record.provider_credential_mask" mono data-record-provider-mask />
          <Field :label="t('recordPage.table.time')" :value="formatDate(record.received_at)" />
          <Field :label="t('recordPage.detail.fields.totalDuration')" :value="formatMilliseconds(record.total_duration_ms)" mono />
          <Field v-if="record.first_response_body_after_ms != null" :label="t('recordV2.firstResponseBody')" :value="formatMilliseconds(record.first_response_body_after_ms)" mono />
          <Field v-if="record.first_token_after_ms != null" label="TTFT" :value="formatMilliseconds(record.first_token_after_ms)" mono />
          <Field :label="t('recordV2.visibility')" :value="label(record.visibility)" />
          <Field :label="t('recordV2.requestCount')" :value="String(record.request_count)" mono />
          <template v-if="record.diagnostic">
            <Field :label="t('recordV2.diagnosticCase')" :value="label(record.diagnostic.case_id)" />
            <Field :label="t('recordV2.diagnosticEntry')" :value="label(record.diagnostic.entry_kind)" />
            <Field :label="t('recordV2.selectedChannelApi')" :value="`${label(record.diagnostic.channel_type)} · ${label(record.diagnostic.api_id)}`" mono />
            <Field :label="t('recordV2.diagnosticStep')" :value="String(record.diagnostic.step_ordinal)" mono />
          </template>
          <Field :label="t('recordV2.usageCompleteness')" :value="label(record.usage_completeness)" />
          <Field :label="t('recordV2.usageFinality')" :value="label(record.usage_finality)" />
        </dl>
        <p v-if="record.error_code" class="mt-4 rounded-md bg-destructive/5 px-3 py-2 text-sm text-destructive">{{ label(record.error_code) }}</p>
      </section>

      <section>
        <h2 class="mb-3 text-sm font-semibold">{{ t("recordV2.usageAndCost") }}</h2>
        <RecordUsageCostPanel :record="record" />
      </section>

      <section>
        <div class="flex items-center justify-between gap-3">
          <h2 class="text-sm font-semibold">{{ t("recordPage.detail.tabs.diagnostics") }}</h2>
          <Button variant="outline" size="sm" @click="$emit('open-diagnostics')">{{ t("recordV2.openDiagnostics") }}</Button>
        </div>
        <p class="mt-2 text-sm text-muted-foreground">{{ t("recordV2.diagnosticCount", { count: record.diagnostics.length }) }}</p>
      </section>
    </div>
  </div>
</template>

<script setup lang="ts">
import { defineComponent, h } from "vue";
import { useI18n } from "vue-i18n";
import { Loader2 } from "lucide-vue-next";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import type { RequestRecordDetail } from "@/services/types";
import { formatDate, formatMilliseconds, getStatusBadgeVariant } from "../composables/recordFormat";
import RecordUsageCostPanel from "./RecordUsageCostPanel.vue";

defineProps<{ loading: boolean; error: string | null; record: RequestRecordDetail | null }>();
defineEmits<{ retry: []; "open-diagnostics": [] }>();
const { t, te } = useI18n();
const label = (value: string | null) => {
  if (!value) return t("common.notAvailable");
  const key = `recordPage.diagnostics.enum.${value}`;
  return te(key) ? t(key) : value;
};
const Field = defineComponent({
  props: { label: { type: String, required: true }, value: { type: String, required: true }, mono: { type: Boolean, default: false } },
  setup(field) {
    return () => h("div", { class: "min-w-0" }, [
      h("dt", { class: "text-xs text-muted-foreground" }, field.label),
      h("dd", { class: ["mt-1 break-words", field.mono && "font-mono text-xs"] }, field.value),
    ]);
  },
});
</script>
