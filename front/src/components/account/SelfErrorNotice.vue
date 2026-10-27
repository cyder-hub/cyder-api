<script setup lang="ts">
import { computed } from "vue";
import { useRouter } from "vue-router";
import { Button } from "@/components/ui/button";
import HelpHint from "@/components/HelpHint.vue";
import { useAppI18n } from "@/i18n";
import { selfAssociatedRequestId, selfErrorDestination, selfHistoricalError, selfQueryActions } from "@/services/selfErrors";
import type { SelfQueryReason } from "@/services/types/selfErrors";

const props = withDefaults(defineProps<{
  context: "history" | "query";
  history?: unknown;
  requestId?: string;
  reason?: SelfQueryReason;
  title?: string;
  retryRead?: boolean;
}>(), { reason: "UNAVAILABLE", retryRead: false });
const emit = defineEmits<{ retry: [] }>();
const { t } = useAppI18n();
const router = useRouter();
const historical = computed(() => selfHistoricalError(props.history));
const actions = computed(() => props.context === "history" ? historical.value.actions : selfQueryActions(props.reason));
const requestId = computed(() => props.context === "history" ? selfAssociatedRequestId(props.requestId) : null);
</script>

<template>
  <div role="alert" class="min-w-0 space-y-3 border-b border-gray-200 py-3 text-sm" :data-self-error-context="context">
    <p v-if="title" class="font-medium">{{ title }}</p>
    <div class="flex items-center gap-1"><p>{{ context === 'history' ? t(`selfErrors.history.${historical.category}`) : t(`selfErrors.query.${reason}`) }}</p><HelpHint :label="t('common.details')" :content="t(context === 'history' ? 'selfErrors.historicalOnly' : 'selfErrors.queryOnly')" /></div>
    <div class="flex flex-wrap gap-2">
      <template v-for="action in actions" :key="action">
        <Button v-if="selfErrorDestination(action)" variant="outline" size="sm" :data-self-error-action="action" @click="router.push({ name: selfErrorDestination(action)! })">{{ t(`selfErrors.actions.${action}`) }}</Button>
        <HelpHint v-else :label="t(`selfErrors.actions.${action}`)" :data-self-error-action="action">
          <p>{{ t(`selfErrors.help.${action}`) }}</p>
          <template v-if="action === 'CONTACT_ADMIN'"><p v-if="requestId" class="break-all font-mono text-xs">{{ t("selfErrors.requestId", { id: requestId }) }}</p><p v-else class="text-xs text-muted-foreground">{{ t("selfErrors.noRequestId") }}</p></template>
        </HelpHint>
      </template>
      <Button v-if="context === 'query' && retryRead" variant="outline" size="sm" data-self-query-retry @click="emit('retry')">{{ t("selfErrors.retryRead") }}</Button>
    </div>
  </div>
</template>
