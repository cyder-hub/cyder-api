<script setup lang="ts">
import { RouteName } from "@/router/route-names";
import { useRouter } from "vue-router";
import { ShieldAlert } from "lucide-vue-next";
import { useAppI18n } from "@/i18n";
import { Button } from "@/components/ui/button";

const { t } = useAppI18n();
const router = useRouter();
</script>

<template>
  <div class="app-page flex min-h-full items-center py-12">
    <div class="app-page-shell w-full">
      <section class="mx-auto flex max-w-lg flex-col items-center rounded-2xl border border-gray-200/80 bg-white px-6 py-10 text-center shadow-xs sm:px-8 sm:py-12">
        <div class="mb-4 flex h-11 w-11 items-center justify-center rounded-xl border border-gray-200/80 bg-gray-50 text-gray-600">
          <ShieldAlert class="h-5 w-5" />
        </div>
        <p class="font-mono text-xs font-medium tracking-[0.24em] text-gray-400">403</p>
        <h1 class="mt-3 text-2xl font-semibold tracking-tight text-gray-900 sm:text-3xl">
          {{ t("account.forbiddenTitle") }}
        </h1>
        <p class="mt-3 max-w-md text-sm leading-6 text-gray-500">
          {{ t("account.forbiddenDescription") }}
        </p>
        <Button variant="default" class="mt-6 w-full sm:w-auto" @click="router.push({ name: RouteName.Account })">
          {{ t("account.title") }}
        </Button>
      </section>
    </div>
  </div>
</template>
