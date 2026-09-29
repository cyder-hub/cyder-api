<script setup lang="ts">
import { RouterView } from "vue-router";
import { useAppI18n } from "@/i18n";
import IdentityMenu from "@/components/account/IdentityMenu.vue";

const { t } = useAppI18n();
</script>

<template>
  <div class="min-h-dvh bg-gray-50">
    <header class="border-b border-gray-200 bg-white [padding-top:env(safe-area-inset-top)]">
      <div class="app-page-shell flex min-h-14 items-center justify-between gap-3 px-[var(--app-page-x)] sm:min-h-16">
        <span class="min-w-0 truncate text-sm font-semibold tracking-tight text-gray-900 sm:text-base">{{ t("app.header") }}</span>
        <IdentityMenu />
      </div>
    </header>
    <main class="app-page"><RouterView /></main>
  </div>
</template>
