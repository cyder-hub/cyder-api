<script setup lang="ts">
import { onMounted } from "vue";
import { useI18n } from "vue-i18n";
import { useRouter } from "vue-router";
import PageHeader from "@/components/PageHeader.vue";
import * as dashboardService from "@/services/dashboard";
import type { TransformDiagnosticIssueAggregate, TransformDiagnosticOutcome } from "@/services/types";
import DashboardActiveRuntime from "./components/DashboardActiveRuntime.vue";
import DashboardFxRates from "./components/DashboardFxRates.vue";
import DashboardOperationsPanel from "./components/DashboardOperationsPanel.vue";
import DashboardPeriodOverview from "./components/DashboardPeriodOverview.vue";
import { useDashboardData } from "./composables/useDashboardData";
import { useDashboardOperations } from "./composables/useDashboardOperations";
import { buildTransformIssueRecordLocation, buildTransformOutcomeRecordLocation } from "../record/composables/useRecordQuery";

const { t } = useI18n();
const router = useRouter();
const data = useDashboardData({ api: dashboardService, t, getUnknownErrorMessage: () => t("common.unknownError") });
const operations = useDashboardOperations(data.operationsSection, { t });
const goToRuntime = () => document.querySelector("#runtime")?.scrollIntoView({ behavior: "smooth" });
const goToRecords = () => router.push({ name: "Record" });
const goToTransformOutcome = (outcome: TransformDiagnosticOutcome) => router.push(buildTransformOutcomeRecordLocation(outcome, data.operationsSection.value.transform_diagnostics));
const goToTransformIssue = (issue: TransformDiagnosticIssueAggregate) => router.push(buildTransformIssueRecordLocation(issue, data.operationsSection.value.transform_diagnostics));
onMounted(() => data.fetchDashboard());
</script>

<template>
  <div class="app-page">
    <div class="app-page-shell space-y-6">
      <PageHeader :title="t('sidebar.dashboard')" />
      <DashboardPeriodOverview />
      <DashboardFxRates />
      <DashboardActiveRuntime />
      <DashboardOperationsPanel
        :loading="data.operationsLoading.value"
        :error="data.operationsError.value"
        :operations-section="data.operationsSection.value"
        :degraded-providers="operations.degradedProviders.value"
        :format-count="operations.formatCount"
        :format-percentage="operations.formatPercentage"
        :format-latency="operations.formatLatency"
        :format-latency-coverage="operations.formatLatencyCoverage"
        :format-date-time="operations.formatDateTime"
        :runtime-level-badge-class="operations.runtimeLevelBadgeClass"
        :runtime-level-label="operations.runtimeLevelLabel"
        :top-transform-issues="operations.topTransformIssues.value"
        :transform-outcome-badge-class="operations.transformOutcomeBadgeClass"
        :transform-outcome-label="operations.transformOutcomeLabel"
        @view-runtime="goToRuntime"
        @view-records="goToRecords"
        @view-transform-outcome="goToTransformOutcome"
        @view-transform-issue="goToTransformIssue"
      />
    </div>
  </div>
</template>
