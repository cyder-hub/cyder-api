<script setup lang="ts">
import { computed } from "vue";
import { useRouter } from "vue-router";
import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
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
  <div role="alert" class="min-w-0 space-y-3 rounded-md border border-gray-200 bg-gray-50 p-3 text-sm" :data-self-error-context="context">
    <p v-if="title" class="font-medium">{{ title }}</p>
    <template v-if="context === 'history'"><p>{{ t(`selfErrors.history.${historical.category}`) }}</p><p class="text-xs text-muted-foreground">{{ t("selfErrors.historicalOnly") }}</p></template>
    <template v-else><p>{{ t(`selfErrors.query.${reason}`) }}</p><p class="text-xs text-muted-foreground">{{ t("selfErrors.queryOnly") }}</p></template>
    <div class="flex flex-wrap gap-2">
      <template v-for="action in actions" :key="action">
        <Button v-if="selfErrorDestination(action)" variant="outline" size="sm" :data-self-error-action="action" @click="router.push({ name: selfErrorDestination(action)! })">{{ t(`selfErrors.actions.${action}`) }}</Button>
        <Popover v-else><PopoverTrigger as-child><Button variant="outline" size="sm" :data-self-error-action="action">{{ t(`selfErrors.actions.${action}`) }}</Button></PopoverTrigger><PopoverContent class="max-w-[calc(100vw-2rem)] space-y-2 text-sm">
          <p>{{ t(`selfErrors.help.${action}`) }}</p>
          <template v-if="action === 'CONTACT_ADMIN'"><p v-if="requestId" class="break-all font-mono text-xs">{{ t("selfErrors.requestId", { id: requestId }) }}</p><p v-else class="text-xs text-muted-foreground">{{ t("selfErrors.noRequestId") }}</p></template>
        </PopoverContent></Popover>
      </template>
      <Button v-if="context === 'query' && retryRead" variant="outline" size="sm" data-self-query-retry @click="emit('retry')">{{ t("selfErrors.retryRead") }}</Button>
    </div>
  </div>
</template>
