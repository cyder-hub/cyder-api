<script setup lang="ts">
import GlobalConfirmDialog from "@/components/GlobalConfirmDialog.vue";
import CostAnalysisRecoveryNotice from "@/components/manager/CostAnalysisRecoveryNotice.vue";
import Toaster from "@/components/ui/toast/Toaster.vue";
</script>

<template>
  <router-view />
  <Toaster />
  <GlobalConfirmDialog />
  <CostAnalysisRecoveryNotice />
</template>

<style scoped></style>
