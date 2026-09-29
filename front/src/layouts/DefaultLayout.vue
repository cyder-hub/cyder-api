<script setup lang="ts">
import ConsoleShell from "./ConsoleShell.vue";
import ManagerReauthDialog from "@/components/manager/ManagerReauthDialog.vue";
import { navItems } from "@/router/nav-items";
</script>

<template>
  <ConsoleShell :items="navItems">
    <ManagerReauthDialog />
  </ConsoleShell>
</template>
