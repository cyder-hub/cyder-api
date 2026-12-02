<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import type { FxRateFact, FxRateStatus } from "@/services/types";
import { formatTimestamp } from "@/utils/datetime";
import { buildFxHealthView, fxAvailability, fxSourceLabelKey, safeFxProviderErrorKey } from "../composables/fxRateState";
const props = defineProps<{ status: FxRateStatus | null; latestFact: FxRateFact | null; loading: boolean; error: string }>();
defineEmits<{ reload: [] }>();
const { t, locale } = useI18n();
const view = computed(() => props.status ? buildFxHealthView(props.status.health) : null);
const availability = computed(() => props.status ? fxAvailability(props.status) : null);
const providerError = computed(() => safeFxProviderErrorKey(props.status?.last_error_code ?? null));
const timestamp = (value: number) => formatTimestamp(value, locale.value);
</script>

<template>
  <section class="rounded-lg border border-border bg-background p-4 sm:p-6" aria-live="polite">
    <p v-if="loading && !status" class="text-sm text-muted-foreground" aria-busy="true">{{ t("fxRatePage.status.loading") }}</p>
    <div v-else-if="error && !status" class="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
      <p class="text-sm text-destructive" role="alert">{{ t("fxRatePage.status.loadFailed", { error }) }}</p>
      <Button variant="outline" size="sm" @click="$emit('reload')">{{ t("common.retry") }}</Button>
    </div>
    <template v-else-if="status && view && availability">
      <div class="flex flex-wrap items-center gap-2">
        <h2 class="text-sm font-semibold">{{ t("fxRatePage.status.title") }}</h2>
        <Badge variant="secondary">{{ t(view.labelKey) }}</Badge>
      </div>
      <p class="mt-2 text-sm" :class="{ 'font-semibold text-destructive': availability.blocked }" :role="availability.blocked ? 'alert' : 'status'">{{ t(availability.descriptionKey) }}</p>
      <p class="mt-1 text-xs text-muted-foreground">{{ t(view.descriptionKey) }}</p>
      <dl class="mt-4 grid grid-cols-1 gap-4 text-xs sm:grid-cols-2 lg:grid-cols-3">
        <div><dt class="text-muted-foreground">{{ t("fxRatePage.status.mode") }}</dt><dd class="mt-1">{{ t(status.automatic_enabled ? "fxRatePage.mode.automatic" : "fxRatePage.mode.disabled") }}</dd></div>
        <div v-if="latestFact"><dt class="text-muted-foreground">{{ t("fxRatePage.status.provider") }}</dt><dd class="mt-1">{{ t(fxSourceLabelKey(latestFact.source)) }}</dd></div>
        <div v-if="status.last_attempt_at !== null"><dt class="text-muted-foreground">{{ t("fxRatePage.status.lastAttempt") }}</dt><dd class="mt-1">{{ timestamp(status.last_attempt_at) }}</dd></div>
        <div v-if="status.last_success_at !== null"><dt class="text-muted-foreground">{{ t("fxRatePage.status.lastSuccess") }}</dt><dd class="mt-1">{{ timestamp(status.last_success_at) }}</dd></div>
        <div v-if="providerError"><dt class="text-muted-foreground">{{ t("fxRatePage.status.lastError") }}</dt><dd class="mt-1 text-destructive">{{ t(providerError) }}</dd></div>
      </dl>
    </template>
  </section>
</template>
