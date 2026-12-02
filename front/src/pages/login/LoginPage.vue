<template>
  <div class="flex min-h-[calc(100dvh-(var(--app-page-y)*2))] items-center justify-center">
    <div class="w-full max-w-md">
      <LoginForm
        :stage="stage"
        v-model:username="username"
        v-model:password="password"
        v-model:totp-code="totpCode"
        v-model:recovery-password="recoveryPassword"
        v-model:recovery-code="recoveryCode"
        :recovery-manual-secret="recoveryManualSecret"
        :recovery-otpauth-uri="recoveryOtpauthUri"
        :recovery-codes="recoveryCodes"
        v-model:recovery-codes-saved="recoveryCodesSaved"
        :remaining-seconds="remainingSeconds"
        :is-loading="isLoading"
        :error="error"
        @submit="handleLogin"
        @begin-password="beginPasswordStage"
        @begin-recovery="beginRecovery"
      />
    </div>
  </div>
</template>

<script setup lang="ts">
import { RouteName } from "@/router/route-names";
import { onBeforeRouteLeave, useRouter } from "vue-router";
import { useAppI18n } from "@/i18n";
import {
  completeTotpLogin,
  confirmRecovery,
  finishRecovery,
  pendingRecoveryCodes,
  discardPendingRecovery,
  getBootstrapStatus,
  login,
  startRecovery,
} from "@/services/auth";
import { useAuthStore } from "@/store/authStore";
import LoginForm from "./components/LoginForm.vue";
import { useLoginForm } from "./composables/useLoginForm";

const { t } = useAppI18n();
const router = useRouter();
const authStore = useAuthStore();
onBeforeRouteLeave(discardPendingRecovery);

const loginError = (code: number | null) => {
  if (code === 1477) return t("loginPage.errors.challengeExpired");
  if (code === 1478) return t("loginPage.errors.challengeExhausted");
  if (code === 1400) return t("loginPage.errors.invalidRequest");
  if (code === 1410) {
    if (stage.value === "totp") return t("loginPage.errors.totpInvalid");
    if (stage.value === "recovery_credentials" || stage.value === "recovery_totp") return t("loginPage.errors.recoveryInvalid");
    return t("loginPage.loginFailed");
  }
  if (code === 1413) return t("loginPage.errors.busy");
  if (code === 1414) return t("loginPage.errors.unavailable");
  if (code === 1411) return t("loginPage.errors.totpUnavailable");
  return t("loginPage.loginFailed");
};

const {
  stage,
  username,
  password,
  totpCode,
  recoveryPassword,
  recoveryCode,
  recoveryManualSecret,
  recoveryOtpauthUri,
  recoveryCodes,
  recoveryCodesSaved,
  remainingSeconds,
  isLoading,
  error,
  handleLogin,
  beginPasswordStage,
  beginRecovery,
} = useLoginForm({
  login,
  completeTotpLogin,
  startRecovery,
  confirmRecovery,
  finishRecovery,
  pendingRecoveryCodes,
  errorForCode: loginError,
  onUninitialized: async () => {
    await authStore.resolveBootstrapState(getBootstrapStatus, true);
    await router.replace({ name: RouteName.Bootstrap });
  },
  onSuccess: () => router.replace({ name: RouteName.Account }),
});
</script>
