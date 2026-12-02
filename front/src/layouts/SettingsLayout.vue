<script setup lang="ts">
import { RouterView } from "vue-router";

import ManagerReauthDialog from "@/components/manager/ManagerReauthDialog.vue";
</script>

<template>
  <div class="h-dvh overflow-hidden bg-background">
    <RouterView />
    <ManagerReauthDialog />
  </div>
</template>
