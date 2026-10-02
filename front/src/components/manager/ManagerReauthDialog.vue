<script setup lang="ts">
import { RouteName } from "@/router/route-names";
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { useRoute, useRouter } from "vue-router";
import { Loader2 } from "lucide-vue-next";
import { useAppI18n } from "@/i18n";
import PasswordField from "@/pages/login/components/PasswordField.vue";
import TotpField from "@/pages/login/components/TotpField.vue";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import {
  getTotpStatus,
  reauthenticateUser,
} from "@/services/auth";
import { authErrorCode } from "@/services/authErrors";
import {
  registerManagerReauthPresenter,
} from "@/services/managerReauth";
import { useAuthStore } from "@/store/authStore";
import type { ManagerReauthStatus } from "@/services/types/auth";
import { onAccountScopeChange, onAccountVerificationChange } from "@/services/accountScope";

const { t } = useAppI18n();
const route = useRoute();
const router = useRouter();
const authStore = useAuthStore();
const open = ref(false);
const scope = ref<ManagerReauthStatus["scope"]>("secret_governance");
const password = ref("");
const totpCode = ref("");
const error = ref<string | null>(null);
const isLoading = ref(false);
let resolvePrompt: ((accepted: boolean) => void) | null = null;
let unregisterPresenter: (() => void) | null = null;
let attemptEpoch = 0;

const canSubmit = computed(
  () =>
    !isLoading.value &&
    authStore.totpState !== "unavailable" &&
    (authStore.totpState === "enabled"
      ? totpCode.value.length === 6
      : password.value.length > 0),
);

const resetCredentials = () => {
  password.value = "";
  totpCode.value = "";
  error.value = null;
};

const finish = (accepted: boolean) => {
  attemptEpoch += 1;
  const resolve = resolvePrompt;
  resolvePrompt = null;
  open.value = false;
  resetCredentials();
  resolve?.(accepted);
};

const present = (requestedScope: ManagerReauthStatus["scope"]): Promise<boolean> => {
  resetCredentials();
  scope.value = requestedScope;
  open.value = true;
  const started = attemptEpoch;
  void getTotpStatus().catch(() => { if (started === attemptEpoch && open.value) authStore.setTotpState("unavailable"); });
  return new Promise<boolean>((resolve) => {
    resolvePrompt = resolve;
  });
};

const handleOpenChange = (nextOpen: boolean) => {
  if (isLoading.value) return;
  if (!nextOpen) finish(false);
};

const errorKeyForCode = (code: number | null) => {
  if (code === 1410) return authStore.totpState === "enabled"
    ? "managerReauth.errors.totpInvalid"
    : "managerReauth.errors.passwordInvalid";
  if (code === 1411) return "managerReauth.errors.methodChanged";
  if (code === 1413) return "managerReauth.errors.rateLimited";
  if (code === 1414) return "managerReauth.errors.unavailable";
  return "managerReauth.errors.failed";
};

const submit = async () => {
  if (!canSubmit.value) return;
  isLoading.value = true;
  error.value = null;
  const started = attemptEpoch;
  try {
    const reauth =
      authStore.totpState === "enabled"
        ? await reauthenticateUser({
            scope: scope.value,
            method: "totp",
            totp_code: totpCode.value,
          })
        : await reauthenticateUser({
            scope: scope.value,
            method: "password",
            password: password.value,
          });
    if (started !== attemptEpoch) return;
    authStore.setReauth(reauth);
    finish(true);
  } catch (caught) {
    if (started !== attemptEpoch) return;
    const code = authErrorCode(caught);
    resetCredentials();
    error.value = t(errorKeyForCode(code));
  } finally {
    isLoading.value = false;
  }
};

const openSecurity = async () => {
  finish(false);
  await router.push({ name: RouteName.AccountProfile, hash: "#security" });
};

watch(
  () => authStore.lifecycle,
  (lifecycle) => {
    if (lifecycle === "anonymous" && open.value) finish(false);
  },
);

watch(
  () => route.fullPath,
  () => {
    if (resolvePrompt) finish(false);
  },
);

onMounted(() => {
  unregisterPresenter = registerManagerReauthPresenter(present);
});

const stopScope = onAccountScopeChange(() => {
  if (resolvePrompt) finish(false);
});
const stopVerification = onAccountVerificationChange((state) => {
  if (state.pending && resolvePrompt) finish(false);
});

onBeforeUnmount(() => {
  stopScope();
  stopVerification();
  unregisterPresenter?.();
  unregisterPresenter = null;
  if (resolvePrompt) finish(false);
});
</script>

<template>
  <Dialog :open="open" @update:open="handleOpenChange">
    <DialogContent
      layer="system"
      class="border border-gray-200 bg-white p-0 sm:max-w-lg"
    >
      <DialogHeader class="border-b border-gray-100 px-4 py-4 sm:px-6">
        <DialogTitle>{{ t("managerReauth.title") }}</DialogTitle>
        <DialogDescription>
          {{ t(`managerReauth.descriptions.${scope}`) }}
        </DialogDescription>
      </DialogHeader>

      <div class="space-y-4 px-4 py-5 sm:px-6">
        <PasswordField
          v-if="authStore.totpState === 'disabled'"
          v-model="password"
          :disabled="isLoading"
          :label="t('managerReauth.passwordLabel')"
          :placeholder="t('managerReauth.passwordPlaceholder')"
        />
        <TotpField
          v-else-if="authStore.totpState === 'enabled'"
          v-model="totpCode"
          :disabled="isLoading"
          :label="t('managerReauth.totpLabel')"
          :placeholder="t('managerReauth.totpPlaceholder')"
        />
        <div
          v-else
          class="rounded-lg border border-red-200 bg-red-50 px-3 py-2 text-sm leading-6 text-red-700"
        >
          {{ t("managerReauth.unavailable") }}
        </div>
        <div
          v-if="error"
          class="rounded-lg border border-red-200 bg-red-50 px-3 py-2 text-sm text-red-700"
        >
          {{ error }}
        </div>
      </div>

      <DialogFooter class="border-t border-gray-100 px-4 py-4 sm:px-6">
        <Button
          variant="ghost"
          class="w-full text-gray-600 sm:w-auto"
          :disabled="isLoading"
          @click="handleOpenChange(false)"
        >
          {{ t("common.cancel") }}
        </Button>
        <Button
          v-if="authStore.totpState !== 'unavailable'"
          class="w-full sm:w-auto"
          :disabled="!canSubmit"
          @click="submit"
        >
          <Loader2 v-if="isLoading" class="h-4 w-4 animate-spin" />
          {{ t("managerReauth.confirm") }}
        </Button>
        <Button
          v-else
          variant="outline"
          class="w-full sm:w-auto"
          @click="openSecurity"
        >
          {{ t("managerReauth.openSecurity") }}
        </Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>
</template>
