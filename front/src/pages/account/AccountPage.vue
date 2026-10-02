<script setup lang="ts">
import { nextTick, onMounted } from "vue";
import { useAppI18n } from "@/i18n";
import { useAuthStore } from "@/store/authStore";
import SecurityPage from "@/pages/security/SecurityPage.vue";
import { useRoute } from "vue-router";

const { t } = useAppI18n();
const auth = useAuthStore();
const route = useRoute();
onMounted(async () => { await nextTick(); if (route.hash === "#security") document.getElementById("security")?.scrollIntoView({ block: "start" }); });
</script>

<template>
  <div class="app-page">
  <div class="app-page-shell app-page-shell--narrow space-y-8">
    <section class="rounded-lg border border-gray-200 bg-white px-4 py-2 sm:px-6">
      <dl class="divide-y divide-gray-100 text-sm">
        <div class="flex flex-col gap-1 py-4 sm:flex-row sm:items-center sm:justify-between">
          <dt class="text-gray-500">{{ t("account.nickname") }}</dt>
          <dd class="font-medium text-gray-900">{{ auth.subject?.nickname }}</dd>
        </div>
        <div class="flex flex-col gap-1 py-4 sm:flex-row sm:items-center sm:justify-between">
          <dt class="text-gray-500">{{ t("account.username") }}</dt>
          <dd class="font-mono text-gray-900">{{ auth.subject?.username }}</dd>
        </div>
        <div class="flex flex-col gap-1 py-4 sm:flex-row sm:items-center sm:justify-between">
          <dt class="text-gray-500">{{ t("account.role") }}</dt>
          <dd v-if="auth.subject" class="font-medium text-gray-900">{{ t(`account.${auth.subject.role}Role`) }}</dd>
        </div>
        <div class="flex flex-col gap-1 py-4 sm:flex-row sm:items-center sm:justify-between">
          <dt class="text-gray-500">{{ t("account.loginStatus") }}</dt>
          <dd class="font-medium text-gray-900">{{ t("account.signedIn") }}</dd>
        </div>
      </dl>
    </section>
    <SecurityPage />
  </div>
  </div>
</template>
