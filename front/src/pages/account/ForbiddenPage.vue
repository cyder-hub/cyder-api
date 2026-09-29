<script setup lang="ts">
import { RouteName } from "@/router/route-names";
import { useRouter } from "vue-router";
import { useAppI18n } from "@/i18n";
import { Button } from "@/components/ui/button";

const { t } = useAppI18n();
const router = useRouter();
</script>

<template>
  <div class="app-page"><div class="app-page-shell app-page-shell--narrow py-12 text-center">
    <p class="text-sm font-medium text-gray-500">403</p>
    <h1 class="mt-3 text-xl font-semibold text-gray-900">{{ t("account.forbiddenTitle") }}</h1>
    <p class="mt-2 text-sm text-gray-600">{{ t("account.forbiddenDescription") }}</p>
    <Button variant="outline" class="mt-6" @click="router.push({ name: RouteName.Account })">{{ t("account.title") }}</Button>
  </div>
  </div>
</template>
