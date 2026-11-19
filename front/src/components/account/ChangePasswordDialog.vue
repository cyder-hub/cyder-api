<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { Eye, EyeOff } from "lucide-vue-next";
import { useAppI18n } from "@/i18n";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import TotpField from "@/pages/login/components/TotpField.vue";
import { getTotpStatus, rotatePassword } from "@/services/auth";
import { authErrorCode } from "@/services/authErrors";
import type { UserTotpState } from "@/services/types";
import { validateManagerPassword } from "@/services/managerPassword";
import { toastController } from "@/services/uiFeedback";
import { useAuthStore } from "@/store/authStore";
import { onAccountScopeChange } from "@/services/accountScope";
import { watchCredentialDialogVerification } from "@/composables/credentialDialogVerification";

const props = defineProps<{
  open: boolean;
  totpState?: UserTotpState;
}>();
const emit = defineEmits<{ (event: "update:open", value: boolean): void }>();
const { t } = useAppI18n();
const authStore = useAuthStore();
const effectiveTotpState = computed<UserTotpState>(() =>
  props.totpState ?? authStore.totpState ?? "unavailable",
);

const currentPassword = ref("");
const newPassword = ref("");
const confirmation = ref("");
const totpCode = ref("");
const showPasswords = ref(false);
const isLoading = ref(false);
const error = ref<string | null>(null);
let attemptEpoch = 0;

const reset = () => {
  currentPassword.value = "";
  newPassword.value = "";
  confirmation.value = "";
  totpCode.value = "";
  showPasswords.value = false;
  error.value = null;
};

watch(
  () => props.open,
  (open) => {
    reset();
    if (open && props.totpState === undefined) {
      const started = attemptEpoch;
      void getTotpStatus().catch(() => { if (started === attemptEpoch && props.open) authStore.setTotpState("unavailable"); });
    }
  },
);
const closeForScopeChange = () => {
  attemptEpoch += 1;
  reset();
  emit("update:open", false);
};
const stopScope = onAccountScopeChange(closeForScopeChange);
const { verifying, stopVerification } = watchCredentialDialogVerification(
  () => !isLoading.value && effectiveTotpState.value === "enabled", closeForScopeChange,
);
onBeforeUnmount(() => {
  attemptEpoch += 1;
  stopScope();
  stopVerification();
  reset();
});

const handleOpenChange = (open: boolean) => {
  if (!isLoading.value) {
    if (!open) reset();
    emit("update:open", open);
  }
};

const errorKeyForCode = (code: number | null) => {
  if (code === 1410) return effectiveTotpState.value === "enabled"
    ? "rotatePassword.errors.totpInvalid"
    : "rotatePassword.errors.currentPassword";
  if (code === 1411) return "rotatePassword.errors.totpRequired";
  if (code === 1412) return "rotatePassword.errors.policy";
  if (code === 1413) return "rotatePassword.errors.busy";
  if (code === 1414) return "rotatePassword.errors.unavailable";
  return "rotatePassword.errors.failed";
};

const submit = async () => {
  if (verifying.value || isLoading.value) return;
  if (effectiveTotpState.value === "unavailable") return;
  error.value = null;
  const validated = validateManagerPassword(newPassword.value);
  if (!validated.valid) {
    error.value = t("rotatePassword.errors.policy");
    return;
  }
  if (validated.normalized !== confirmation.value.normalize("NFC")) {
    error.value = t("rotatePassword.errors.confirmation");
    return;
  }

  isLoading.value = true;
  const started = attemptEpoch;
  try {
    await rotatePassword(
      currentPassword.value,
      validated.normalized,
      effectiveTotpState.value === "enabled" ? totpCode.value : undefined,
    );
    if (started !== attemptEpoch) return;
    toastController.success(t("rotatePassword.success"));
    reset();
    emit("update:open", false);
  } catch (caught) {
    if (started !== attemptEpoch) return;
    error.value = t(errorKeyForCode(authErrorCode(caught)));
  } finally {
    totpCode.value = "";
    isLoading.value = false;
  }
};
</script>

<template>
  <Dialog v-if="!verifying" :open="open" @update:open="handleOpenChange">
    <DialogContent
      class="border border-gray-200 bg-white p-0 sm:max-w-lg"
      @interact-outside="event => { if (effectiveTotpState === 'enabled') event.preventDefault(); }"
    >
      <DialogHeader class="border-b border-gray-100 px-4 py-4 sm:px-6">
        <DialogTitle class="text-lg font-semibold text-gray-900">
          {{ t("rotatePassword.title") }}
        </DialogTitle>
        <DialogDescription class="text-sm text-gray-500">
          {{ t("rotatePassword.description") }}
        </DialogDescription>
      </DialogHeader>

      <form id="change-password" class="space-y-4 px-4 sm:px-6" @submit.prevent="submit">
        <div class="space-y-2">
          <Label class="text-sm font-medium text-gray-700">
            {{ t("rotatePassword.currentPassword") }}
          </Label>
          <Input
            v-model="currentPassword"
            :type="showPasswords ? 'text' : 'password'"
            :disabled="isLoading"
            autocomplete="current-password"
            required
            class="w-full"
          />
        </div>
        <div
          v-if="effectiveTotpState === 'unavailable'"
          class="rounded-lg border border-red-200 bg-red-50 px-3 py-2 text-sm text-red-700"
        >
          {{ t("rotatePassword.errors.totpUnavailable") }}
        </div>
        <div class="space-y-2">
          <Label class="text-sm font-medium text-gray-700">
            {{ t("rotatePassword.newPassword") }}
          </Label>
          <div class="relative">
            <Input
              v-model="newPassword"
              :type="showPasswords ? 'text' : 'password'"
              :disabled="isLoading"
              autocomplete="new-password"
              required
              class="w-full pr-11"
            />
            <Button
              type="button"
              variant="ghost"
              size="icon"
              class="absolute inset-y-0 right-0 h-full rounded-l-none text-gray-400 hover:text-gray-700"
              :aria-label="t(showPasswords ? 'authPassword.hide' : 'authPassword.show')"
              @click="showPasswords = !showPasswords"
            >
              <EyeOff v-if="showPasswords" class="h-4 w-4" />
              <Eye v-else class="h-4 w-4" />
            </Button>
          </div>
          <p class="text-xs leading-5 text-gray-500">{{ t("authPassword.policy") }}</p>
        </div>
        <div class="space-y-2">
          <Label class="text-sm font-medium text-gray-700">
            {{ t("rotatePassword.confirmPassword") }}
          </Label>
          <Input
            v-model="confirmation"
            :type="showPasswords ? 'text' : 'password'"
            :disabled="isLoading"
            autocomplete="new-password"
            required
            class="w-full"
          />
        </div>
        <TotpField
          v-if="effectiveTotpState === 'enabled'"
          v-model="totpCode"
          centered
          :disabled="isLoading"
          :label="t('securityPage.currentTotpCode')"
        />
        <div
          v-if="error"
          class="rounded-lg border border-red-200 bg-red-50 px-3 py-2 text-sm text-red-600"
        >
          {{ error }}
        </div>
      </form>

      <DialogFooter class="border-t border-gray-100 px-4 py-4 sm:px-6">
        <Button variant="ghost" class="w-full text-gray-600 sm:w-auto" :disabled="isLoading" @click="handleOpenChange(false)">
          {{ t("common.cancel") }}
        </Button>
        <Button
          class="w-full sm:w-auto"
          :disabled="isLoading || effectiveTotpState === 'unavailable' || (effectiveTotpState === 'enabled' && totpCode.length !== 6)"
          type="submit"
          form="change-password"
        >
          {{ isLoading ? t("common.saving") : t("rotatePassword.submit") }}
        </Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>
</template>
