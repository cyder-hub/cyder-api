<script setup lang="ts">
import { ref } from "vue";
import { KeyRound } from "lucide-vue-next";
import { useAppI18n } from "@/i18n";
import { Button } from "@/components/ui/button";
import { useAuthStore } from "@/store/authStore";
import ChangePasswordDialog from "@/components/account/ChangePasswordDialog.vue";

const { t } = useAppI18n();
const auth = useAuthStore();
const changePasswordOpen = ref(false);
</script>

<template>
  <div class="app-page-shell app-page-shell--narrow space-y-8">
    <div>
      <h1 class="text-lg font-semibold tracking-tight text-gray-900 sm:text-xl">{{ t("account.title") }}</h1>
    </div>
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
          <dd class="font-medium text-gray-900">{{ t(auth.subject?.role === 'admin' ? 'account.adminRole' : 'account.userRole') }}</dd>
        </div>
        <div class="flex flex-col gap-1 py-4 sm:flex-row sm:items-center sm:justify-between">
          <dt class="text-gray-500">{{ t("account.loginStatus") }}</dt>
          <dd class="font-medium text-gray-900">{{ t("account.signedIn") }}</dd>
        </div>
      </dl>
    </section>
    <div>
      <Button variant="outline" @click="changePasswordOpen = true">
        <KeyRound class="mr-1.5 size-4" />{{ t("rotatePassword.title") }}
      </Button>
    </div>
    <ChangePasswordDialog v-model:open="changePasswordOpen" />
  </div>
</template>
