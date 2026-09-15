<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from "vue";
import { Database, Loader2, RefreshCcw, RotateCcw } from "lucide-vue-next";
import { useI18n } from "vue-i18n";

import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  getCostAnalysisStatus,
  rebuildCostAnalysisProjection,
  requiresCostAnalysisProjectionUpgrade,
} from "@/services/costAnalysis";
import type { CostAnalysisStatus } from "@/services/types";
import { toastController } from "@/services/uiFeedback";
import { formatTimestamp } from "@/utils/datetime";
import { normalizeError } from "@/utils/error";

const POLL_INTERVAL_MS = 3_000;

const { t, locale } = useI18n();
const status = ref<CostAnalysisStatus | null>(null);
const loading = ref(false);
const rebuilding = ref(false);
const error = ref<string | null>(null);
const confirmationOpen = ref(false);
let statusController: AbortController | null = null;
let rebuildController: AbortController | null = null;
let pollTimer: ReturnType<typeof setTimeout> | null = null;
let disposed = false;

const upgradeRequired = computed(
  () => status.value !== null && requiresCostAnalysisProjectionUpgrade(status.value),
);

const statusLabel = computed(() => {
  if (!status.value) return t("settingsPage.costAnalysis.status.unavailable");
  if (status.value.mode === "REBUILDING") {
    return t("settingsPage.costAnalysis.status.rebuilding");
  }
  if (status.value.mode === "REBUILD_FAILED") {
    return t("settingsPage.costAnalysis.status.rebuildFailed");
  }
  return status.value.health === "HEALTHY"
    ? t("settingsPage.costAnalysis.status.ready")
    : t("settingsPage.costAnalysis.status.degraded");
});

const statusDescription = computed(() => {
  if (!status.value) {
    return loading.value
      ? t("common.loading")
      : t("settingsPage.costAnalysis.loadFailed");
  }
  if (upgradeRequired.value) return t("settingsPage.costAnalysis.upgradeRequired");
  if (status.value.mode === "REBUILDING") {
    return t("settingsPage.costAnalysis.rebuildingDescription");
  }
  if (status.value.mode === "REBUILD_FAILED") {
    return t("settingsPage.costAnalysis.rebuildFailedDescription");
  }
  return t("settingsPage.costAnalysis.readyDescription");
});

const badgeClass = computed(() => {
  if (status.value?.mode === "REBUILD_FAILED") {
    return "border-red-200 bg-red-50 text-red-700";
  }
  if (status.value?.mode === "REBUILDING") {
    return "border-blue-200 bg-blue-50 text-blue-700";
  }
  if (status.value?.health === "DEGRADED") {
    return "border-amber-200 bg-amber-50 text-amber-700";
  }
  return "border-emerald-200 bg-emerald-50 text-emerald-700";
});

const lastCompletedAt = computed(() => {
  const value = status.value?.last_rebuild_completed_at;
  return value == null
    ? t("common.notAvailable")
    : formatTimestamp(value, locale.value) || t("common.notAvailable");
});

function clearPoll(): void {
  if (pollTimer !== null) clearTimeout(pollTimer);
  pollTimer = null;
}

function schedulePoll(): void {
  clearPoll();
  if (disposed || status.value?.mode !== "REBUILDING") return;
  pollTimer = setTimeout(() => void loadStatus(false), POLL_INTERVAL_MS);
}

async function loadStatus(showLoading = true): Promise<void> {
  statusController?.abort();
  const controller = new AbortController();
  statusController = controller;
  if (showLoading) loading.value = true;
  try {
    status.value = await getCostAnalysisStatus(controller.signal);
    error.value = null;
    schedulePoll();
  } catch (cause) {
    if (!controller.signal.aborted) {
      error.value = normalizeError(
        cause,
        t("settingsPage.costAnalysis.loadFailed"),
      ).message;
      schedulePoll();
    }
  } finally {
    if (statusController === controller) {
      statusController = null;
      loading.value = false;
    }
  }
}

async function startRebuild(): Promise<void> {
  if (rebuilding.value || status.value?.mode === "REBUILDING") return;
  rebuilding.value = true;
  error.value = null;
  rebuildController = new AbortController();
  try {
    await rebuildCostAnalysisProjection({}, rebuildController.signal);
    confirmationOpen.value = false;
    toastController.success(t("settingsPage.costAnalysis.started"));
    await loadStatus(false);
  } catch (cause) {
    if (!rebuildController.signal.aborted) {
      error.value = normalizeError(
        cause,
        t("settingsPage.costAnalysis.startFailed"),
      ).message;
    }
  } finally {
    rebuildController = null;
    rebuilding.value = false;
  }
}

onMounted(() => void loadStatus());
onUnmounted(() => {
  disposed = true;
  clearPoll();
  statusController?.abort();
  rebuildController?.abort();
});
</script>

<template>
  <section id="cost-analysis" class="flex scroll-mt-6 flex-col gap-4">
    <div>
      <h2 class="text-base font-semibold text-foreground">
        {{ t("settingsPage.costAnalysis.title") }}
      </h2>
      <p class="mt-1 text-sm text-muted-foreground">
        {{ t("settingsPage.costAnalysis.description") }}
      </p>
    </div>

    <div class="border-y border-border py-4">
      <div class="flex flex-col gap-4 sm:flex-row sm:items-start sm:justify-between">
        <div class="min-w-0">
          <div class="flex flex-wrap items-center gap-2">
            <Database class="size-4 text-muted-foreground" />
            <span class="text-sm font-medium text-foreground">{{ t("settingsPage.costAnalysis.projection") }}</span>
            <Badge variant="outline" :class="badgeClass">{{ statusLabel }}</Badge>
            <Badge v-if="status" variant="outline" class="font-mono">
              {{ t("settingsPage.costAnalysis.epoch", { epoch: status.active_epoch }) }}
            </Badge>
          </div>
          <p class="mt-2 max-w-2xl text-sm leading-6 text-muted-foreground">
            {{ statusDescription }}
          </p>
          <p v-if="error" class="mt-2 text-sm text-destructive" role="alert">{{ error }}</p>
          <p v-if="status" class="mt-2 text-xs text-muted-foreground">
            {{ t("settingsPage.costAnalysis.lastCompleted", { value: lastCompletedAt }) }}
          </p>
        </div>

        <div class="flex shrink-0 flex-col gap-2 sm:flex-row">
          <Button variant="outline" :disabled="loading || rebuilding" @click="loadStatus()">
            <Loader2 v-if="loading" class="animate-spin" />
            <RefreshCcw v-else />
            {{ t("common.refresh") }}
          </Button>
          <Button
            data-cost-analysis-rebuild
            :variant="upgradeRequired ? 'default' : 'outline'"
            :disabled="!status || loading || rebuilding || status.mode === 'REBUILDING'"
            @click="confirmationOpen = true"
          >
            <Loader2 v-if="rebuilding || status?.mode === 'REBUILDING'" class="animate-spin" />
            <RotateCcw v-else />
            {{ t("settingsPage.costAnalysis.rebuild") }}
          </Button>
        </div>
      </div>
    </div>

    <AlertDialog v-model:open="confirmationOpen">
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>{{ t("settingsPage.costAnalysis.confirm.title") }}</AlertDialogTitle>
          <AlertDialogDescription>
            {{ t("settingsPage.costAnalysis.confirm.description") }}
          </AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel :disabled="rebuilding">{{ t("common.cancel") }}</AlertDialogCancel>
          <AlertDialogAction
            data-cost-analysis-rebuild-confirm
            :disabled="rebuilding"
            @click="startRebuild"
          >
            <Loader2 v-if="rebuilding" class="animate-spin" />
            {{ t("settingsPage.costAnalysis.confirm.action") }}
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  </section>
</template>
