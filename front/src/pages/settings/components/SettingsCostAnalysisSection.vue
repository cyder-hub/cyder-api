<script setup lang="ts">
import { onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import { Loader2 } from "lucide-vue-next";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { getCostAnalysisStatus } from "@/services/costAnalysis";
import type { CostAnalysisStatus } from "@/services/types";
import { formatTimestamp } from "@/utils/datetime";
import { normalizeError } from "@/utils/error";

const { t, locale } = useI18n();
const status = ref<CostAnalysisStatus | null>(null);
const loading = ref(false);
const error = ref("");
const load = async () => {
  loading.value = true;
  error.value = "";
  try { status.value = await getCostAnalysisStatus(); }
  catch (cause) { error.value = normalizeError(cause, t("costV2.loadFailed")).message; }
  finally { loading.value = false; }
};
onMounted(load);
</script>

<template>
  <section id="cost-analysis" class="rounded-xl border border-border bg-background p-5">
    <div class="flex flex-wrap items-start justify-between gap-3">
      <div><h2 class="text-sm font-semibold">{{ t("settingsPage.costAnalysis.title") }}</h2><p class="mt-1 text-xs text-muted-foreground">{{ t("costV2.description") }}</p></div>
      <Button variant="outline" size="sm" :disabled="loading" @click="load"><Loader2 v-if="loading" class="size-4 animate-spin" />{{ t("common.refresh") }}</Button>
    </div>
    <p v-if="error" class="mt-4 text-sm text-destructive">{{ error }}</p>
    <div v-else-if="status" class="mt-4 flex flex-wrap items-center gap-3 text-sm">
      <Badge variant="outline">{{ status.projection_mode }}</Badge>
      <span>{{ t("costV2.schema") }} <span class="font-mono">{{ status.schema_version }}</span></span>
      <span class="text-muted-foreground">{{ formatTimestamp(status.generated_at, locale) }}</span>
    </div>
  </section>
</template>
