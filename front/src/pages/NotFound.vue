<template>
  <div class="app-page flex min-h-[calc(100dvh-var(--app-mobile-topbar-height,0px))] items-center">
    <div class="app-page-shell w-full">
      <section
        class="mx-auto flex max-w-lg flex-col items-center rounded-2xl border border-gray-200/80 bg-white px-6 py-10 text-center shadow-xs sm:px-8 sm:py-12"
      >
        <p class="font-mono text-xs font-medium tracking-[0.24em] text-gray-400">
          404
        </p>
        <h1 class="mt-3 text-2xl font-semibold tracking-tight text-gray-900 sm:text-3xl">
          {{ t("common.pageNotFound") }}
        </h1>
        <p class="mt-3 max-w-md text-sm leading-6 text-gray-500">
          {{ t("common.pageNotFoundDescription") }}
        </p>
        <Button
          @click="$router.push({ name: RouteName.Account })"
          variant="default"
          class="mt-6 w-full sm:w-auto"
        >
          {{ t("common.goHome") }}
        </Button>
      </section>
    </div>
  </div>
</template>

<script setup lang="ts">
import { RouteName } from "@/router/route-names";
import { useAppI18n } from "@/i18n";
import { Button } from "@/components/ui/button";

const { t } = useAppI18n();
</script>
