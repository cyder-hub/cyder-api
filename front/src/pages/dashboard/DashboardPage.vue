<script setup lang="ts">
import { useI18n } from "vue-i18n";
import PageHeader from "@/components/PageHeader.vue";
import DashboardFxRates from "./components/DashboardFxRates.vue";
import DashboardPeriodOverview from "./components/DashboardPeriodOverview.vue";

const { t } = useI18n();
</script>

<template>
  <div class="app-page">
    <div class="app-page-shell space-y-6">
      <PageHeader :title="t('sidebar.dashboard')" />
      <DashboardPeriodOverview />
      <DashboardFxRates />
    </div>
  </div>
</template>
