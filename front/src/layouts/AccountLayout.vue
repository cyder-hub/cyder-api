<script setup lang="ts">
import ConsoleShell from "./ConsoleShell.vue";
import { selfNavItems } from "@/router/nav-items";
</script>

<template>
  <ConsoleShell :items="selfNavItems" :show-sections="false" />
</template>
