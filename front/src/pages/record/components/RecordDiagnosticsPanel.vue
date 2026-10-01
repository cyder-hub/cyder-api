<template>
  <div class="p-4 sm:p-6">
    <div v-if="detailLoading" class="flex justify-center py-16">
      <Loader2 class="size-5 animate-spin" />
    </div>
    <div v-else-if="detailError" class="py-12 text-center">
      <p class="text-sm text-destructive">{{ detailError }}</p>
      <Button class="mt-4" variant="outline" @click="$emit('retry-detail')">{{
        t("common.retry")
      }}</Button>
    </div>
    <div v-else-if="record" class="flex flex-col gap-6">
      <SensitiveContentSummary :summary="record.sensitive_content" />
      <div v-if="record.diagnostics.length" class="flex flex-col gap-3">
        <article
          v-for="event in record.diagnostics"
          :key="event.ordinal"
          class="rounded-lg border border-border p-4"
        >
          <div class="flex flex-wrap items-center gap-2">
            <Badge variant="outline" class="font-mono"
              >#{{ event.ordinal }}</Badge
            >
            <p class="font-mono text-sm font-semibold">{{ event.code }}</p>
            <Badge v-if="event.component_ordinal != null" variant="secondary">{{
              t("recordV2.component", { ordinal: event.component_ordinal })
            }}</Badge>
          </div>
          <p
            v-if="event.detail"
            class="mt-3 whitespace-pre-wrap break-words text-sm text-muted-foreground"
          >
            {{ event.detail }}
          </p>
        </article>
      </div>
      <p v-else class="py-6 text-center text-sm text-muted-foreground">
        {{ t("recordV2.noDiagnostics") }}
      </p>
    </div>
    <p v-else class="py-12 text-center text-sm text-muted-foreground">
      {{ t("recordV2.noDiagnostics") }}
    </p>
  </div>
</template>

<script setup lang="ts">
import { useI18n } from "vue-i18n";
import { Loader2 } from "lucide-vue-next";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import SensitiveContentSummary from "@/components/sensitive-content/SensitiveContentSummary.vue";
import type { RequestRecordDetail } from "@/services/types";

defineProps<{
  detailLoading: boolean;
  detailError: string | null;
  record: RequestRecordDetail | null;
}>();
defineEmits<{ "retry-detail": [] }>();
const { t } = useI18n();
</script>
