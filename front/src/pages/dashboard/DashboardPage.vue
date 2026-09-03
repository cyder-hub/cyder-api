<script setup lang="ts">
import { onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import { useRouter } from "vue-router";
import { RefreshCcw } from "lucide-vue-next";

import PageHeader from "@/components/PageHeader.vue";
import SectionHeader from "@/components/SectionHeader.vue";
import UsageChart from "@/components/UsageChart.vue";
import { Button } from "@/components/ui/button";
import * as dashboardService from "@/services/dashboard";
import type {
  TransformDiagnosticIssueAggregate,
  TransformDiagnosticOutcome,
} from "@/services/types";
import DashboardOperationsPanel from "./components/DashboardOperationsPanel.vue";
import DashboardKpiGrid from "./components/DashboardKpiGrid.vue";
import DashboardFxSignal from "./components/DashboardFxSignal.vue";
import DashboardRuntimePanel from "./components/DashboardRuntimePanel.vue";
import { useDashboardOperations } from "./composables/useDashboardOperations";
import { useDashboardData } from "./composables/useDashboardData";
import {
  buildTransformIssueRecordLocation,
  buildTransformOutcomeRecordLocation,
} from "../record/composables/useRecordQuery";

const { t: $t } = useI18n();
const router = useRouter();
const fxSignal = ref<InstanceType<typeof DashboardFxSignal> | null>(null);

const dashboardData = useDashboardData({
  api: dashboardService,
  t: $t,
  getUnknownErrorMessage: () => $t("common.unknownError"),
  logError: (message, error) => {
    console.error(message, error);
  },
});

const {
  operationsError,
  operationsLoading,
  operationsSection,
  fetchDashboard,
  formatDateTime,
  isRefreshing,
  kpiCards,
  kpiError,
  kpiLoading,
  resourceItems,
  resourcesError,
  resourcesLoading,
  runtimeBackendBadgeClass,
  runtimeBackendBadgeLabel,
  runtimeBackendDetail,
  runtimeBackendHeadline,
  runtimeBackendRows,
  runtimeBackendStatus,
  runtimeBadgeClass,
  runtimeItems,
  taskFailureCategoryLabel,
  taskPolicyBadgeClass,
  taskPolicyLabel,
  taskStateBadgeClass,
  taskStateLabel,
  taskSupervision,
} = dashboardData;

const dashboardOperations = useDashboardOperations(operationsSection, { t: $t });
const {
  formatCount,
  formatDateTime: formatOperationsDateTime,
  formatLatency,
  formatLatencyCoverage,
  formatPercentage,
  runtimeLevelBadgeClass,
  runtimeLevelLabel,
  degradedProviders,
  topTransformIssues,
  transformOutcomeBadgeClass,
  transformOutcomeLabel,
} = dashboardOperations;

const goToRuntime = () => {
  router.push({ name: "ProviderRuntime" });
};

const goToRecords = () => {
  router.push({ name: "Record" });
};

const goToTransformOutcome = (outcome: TransformDiagnosticOutcome) => {
  void router.push(
    buildTransformOutcomeRecordLocation(
      outcome,
      operationsSection.value.transform_diagnostics,
    ),
  );
};

const goToTransformIssue = (issue: TransformDiagnosticIssueAggregate) => {
  void router.push(
    buildTransformIssueRecordLocation(
      issue,
      operationsSection.value.transform_diagnostics,
    ),
  );
};

const goToFx = () => {
  router.push({ name: "FxRate" });
};

const handleRefresh = () => {
  void fetchDashboard();
  void fxSignal.value?.refresh();
};

onMounted(() => {
  fetchDashboard();
});
</script>

<template>
  <div class="app-page">
    <div class="app-page-shell">
      <PageHeader :title="$t('sidebar.dashboard')">
        <template #actions>
          <Button class="w-full sm:w-auto" :disabled="isRefreshing" @click="handleRefresh">
            <RefreshCcw class="mr-1.5 h-4 w-4" :class="{ 'animate-spin': isRefreshing }" />
            {{ $t("common.refresh") }}
          </Button>
        </template>
      </PageHeader>

      <DashboardFxSignal ref="fxSignal" class="mb-4 xl:mb-6" @open-fx="goToFx" />

      <div class="grid grid-cols-1 gap-4 md:grid-cols-2 lg:grid-cols-3 xl:gap-6">
        <div class="md:col-span-2 lg:col-span-3">
          <DashboardKpiGrid
            :loading="kpiLoading"
            :error="kpiError"
            :cards="kpiCards"
          />
        </div>

        <div class="md:col-span-2 lg:col-span-2">
          <section class="flex h-full flex-col rounded-lg border border-gray-200 bg-white">
            <SectionHeader
              :title="$t('dashboard.sections.trends.title')"
              class="border-b border-gray-100 px-4 py-4 sm:px-6"
            />
            <div class="flex-1 px-0 pb-0">
              <UsageChart class="h-full min-h-[400px]" />
            </div>
          </section>
        </div>

        <div class="md:col-span-2 lg:col-span-1">
          <DashboardOperationsPanel
            class="h-full"
            :loading="operationsLoading"
            :error="operationsError"
            :operations-section="operationsSection"
            :degraded-providers="degradedProviders"
            :format-count="formatCount"
            :format-percentage="formatPercentage"
            :format-latency="formatLatency"
            :format-latency-coverage="formatLatencyCoverage"
            :format-date-time="formatOperationsDateTime"
            :runtime-level-badge-class="runtimeLevelBadgeClass"
            :runtime-level-label="runtimeLevelLabel"
            :top-transform-issues="topTransformIssues"
            :transform-outcome-badge-class="transformOutcomeBadgeClass"
            :transform-outcome-label="transformOutcomeLabel"
            @view-runtime="goToRuntime"
            @view-records="goToRecords"
            @view-transform-outcome="goToTransformOutcome"
            @view-transform-issue="goToTransformIssue"
          />
        </div>

        <div class="md:col-span-2 lg:col-span-3">
          <DashboardRuntimePanel
            :loading="resourcesLoading"
            :error="resourcesError"
            :resource-items="resourceItems"
            :runtime-items="runtimeItems"
            :runtime-backend-status="runtimeBackendStatus"
            :runtime-backend-headline="runtimeBackendHeadline"
            :runtime-backend-detail="runtimeBackendDetail"
            :runtime-backend-rows="runtimeBackendRows"
            :runtime-backend-badge-label="runtimeBackendBadgeLabel"
            :runtime-backend-badge-class="runtimeBackendBadgeClass"
            :runtime-badge-class="runtimeBadgeClass"
            :format-date-time="formatDateTime"
            :task-supervision="taskSupervision"
            :task-policy-badge-class="taskPolicyBadgeClass"
            :task-policy-label="taskPolicyLabel"
            :task-state-badge-class="taskStateBadgeClass"
            :task-state-label="taskStateLabel"
            :task-failure-category-label="taskFailureCategoryLabel"
            @view-runtime="goToRuntime"
            @view-records="goToRecords"
          />
        </div>
      </div>
    </div>
  </div>
</template>
