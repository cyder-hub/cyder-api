<script setup lang="ts">
import { useAppI18n } from "@/i18n";

const { t } = useAppI18n();
</script>

<template>
  <div class="app-page">
    <div class="app-page-shell">
      <p class="text-sm text-muted-foreground">{{ t("selfConsole.preparing") }}</p>
    </div>
  </div>
</template>
