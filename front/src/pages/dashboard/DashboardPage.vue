<script setup lang="ts">
import { useI18n } from "vue-i18n";
import PageHeader from "@/components/PageHeader.vue";
import DashboardHomeOverview from "./components/DashboardHomeOverview.vue";

const { t } = useI18n();
</script>

<template>
  <div class="app-page">
    <div class="app-page-shell flex flex-col gap-6">
      <PageHeader :title="t('sidebar.dashboard')" />
      <DashboardHomeOverview />

    </div>
  </div>
</template>
