<script setup lang="ts">
import { onUnmounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { useRouter } from "vue-router";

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
import { getCostAnalysisStatus } from "@/services/costAnalysis";
import {
  claimCostAnalysisRecoveryNotice,
  resetCostAnalysisRecoveryNotice,
} from "@/services/costAnalysisRecoveryNotice";
import { useAuthStore } from "@/store/authStore";

const { t } = useI18n();
const router = useRouter();
const authStore = useAuthStore();
const open = ref(false);
let statusController: AbortController | null = null;

async function checkStatus(): Promise<void> {
  statusController?.abort();
  const controller = new AbortController();
  statusController = controller;
  try {
    const status = await getCostAnalysisStatus(controller.signal);
    if (claimCostAnalysisRecoveryNotice(status)) open.value = true;
  } catch {
    // This prompt is advisory. Cost Analysis views retain their own errors.
  } finally {
    if (statusController === controller) statusController = null;
  }
}

function openSettings(): void {
  open.value = false;
  void router.push({ name: "Settings", hash: "#cost-analysis" });
}

watch(
  () => authStore.lifecycle,
  (lifecycle) => {
    if (lifecycle === "authenticated") {
      void checkStatus();
      return;
    }
    if (lifecycle === "anonymous") {
      statusController?.abort();
      open.value = false;
      resetCostAnalysisRecoveryNotice();
    }
  },
  { immediate: true },
);

onUnmounted(() => statusController?.abort());
</script>

<template>
  <AlertDialog v-model:open="open">
    <AlertDialogContent data-cost-analysis-recovery-notice>
      <AlertDialogHeader>
        <AlertDialogTitle>{{ t("settingsPage.costAnalysis.notice.title") }}</AlertDialogTitle>
        <AlertDialogDescription>
          {{ t("settingsPage.costAnalysis.notice.description") }}
        </AlertDialogDescription>
      </AlertDialogHeader>
      <AlertDialogFooter>
        <AlertDialogCancel data-cost-analysis-recovery-later>
          {{ t("settingsPage.costAnalysis.notice.later") }}
        </AlertDialogCancel>
        <AlertDialogAction data-cost-analysis-recovery-settings @click="openSettings">
          {{ t("settingsPage.costAnalysis.notice.openSettings") }}
        </AlertDialogAction>
      </AlertDialogFooter>
    </AlertDialogContent>
  </AlertDialog>
</template>
