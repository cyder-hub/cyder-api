<script setup lang="ts">
import { RouteName } from "@/router/route-names";
import { onBeforeUnmount, ref, watch } from "vue";
import { useRouter } from "vue-router";
import { Loader2 } from "lucide-vue-next";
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
import PasswordField from "@/pages/login/components/PasswordField.vue";
import TotpField from "@/pages/login/components/TotpField.vue";
import type { UserTotpState } from "@/services/types";
import { logoutAll } from "@/services/auth";
import { authErrorCode } from "@/services/authErrors";
import { toastController } from "@/services/uiFeedback";
import { onAccountScopeChange } from "@/services/accountScope";
import { watchCredentialDialogVerification } from "@/composables/credentialDialogVerification";

const props = defineProps<{
  open: boolean;
  totpState: UserTotpState;
}>();
const emit = defineEmits<{ "update:open": [value: boolean] }>();
const { t } = useAppI18n();
const router = useRouter();

const currentPassword = ref("");
const totpCode = ref("");
const isLoading = ref(false);
const error = ref<string | null>(null);

let attemptEpoch = 0;
const reset = () => {
  attemptEpoch += 1;
  isLoading.value = false;
  currentPassword.value = "";
  totpCode.value = "";
  error.value = null;
};

watch(
  () => props.open,
  () => reset(),
);

const closeForScope = () => { reset(); emit("update:open", false); };
const stopScope = onAccountScopeChange(closeForScope);
const { verifying, stopVerification } = watchCredentialDialogVerification(
  () => !isLoading.value && props.totpState === "enabled", closeForScope,
);
onBeforeUnmount(() => { stopScope(); stopVerification(); reset(); });

const handleOpenChange = (open: boolean) => {
  if (!isLoading.value) emit("update:open", open);
};

const errorKeyForCode = (code: number | null) => {
  if (code === 1410) return props.totpState === "enabled"
    ? "securityPage.errors.totpInvalid"
    : "securityPage.errors.currentPassword";
  if (code === 1413) return "securityPage.errors.rateLimited";
  if (code === 1414) return "securityPage.errors.unavailable";
  return "securityPage.sessions.logoutAllFailed";
};

const submit = async () => {
  if (
    verifying.value ||
    isLoading.value ||
    props.totpState === "unavailable" ||
    (props.totpState === "disabled" && currentPassword.value.length === 0) ||
    (props.totpState === "enabled" && totpCode.value.length !== 6)
  ) {
    return;
  }
  isLoading.value = true;
  error.value = null;
  const started = attemptEpoch;
  try {
    await logoutAll(
      currentPassword.value,
      props.totpState === "enabled" ? totpCode.value : undefined,
    );
    if (started !== attemptEpoch) return;
    toastController.success(t("securityPage.sessions.logoutAllSuccess"));
    emit("update:open", false);
    await router.replace({ name: RouteName.Login });
  } catch (caught) {
    if (started !== attemptEpoch) return;
    currentPassword.value = "";
    totpCode.value = "";
    error.value = t(errorKeyForCode(authErrorCode(caught)));
  } finally {
    if (started === attemptEpoch) isLoading.value = false;
  }
};
</script>

<template>
  <Dialog v-if="!verifying" :open="open" @update:open="handleOpenChange">
    <DialogContent
      :class="totpState === 'enabled' ? 'totp-prompt' : 'sm:max-w-sm'"
      @interact-outside="event => { if (totpState === 'enabled') event.preventDefault(); }"
    >
      <DialogHeader class="pr-8 text-left">
        <DialogTitle>{{ t("securityPage.sessions.logoutAllTitle") }}</DialogTitle>
        <DialogDescription>
          {{ t("securityPage.sessions.logoutAllDescription") }}
        </DialogDescription>
      </DialogHeader>
      <form id="logout-all" class="space-y-4" @submit.prevent="submit">
        <PasswordField
          v-if="totpState === 'disabled'"
          v-model="currentPassword"
          :disabled="isLoading"
          :label="t('securityPage.currentPassword')"
          :placeholder="t('securityPage.currentPasswordPlaceholder')"
        />
        <TotpField
          v-if="totpState === 'enabled'"
          v-model="totpCode"
          centered
          :disabled="isLoading"
          :label="t('securityPage.currentTotpCode')"
        />
        <div
          v-if="error"
          class="rounded-lg border border-red-200 bg-red-50 px-3 py-2 text-sm text-red-700"
        >
          {{ error }}
        </div>
      </form>
      <DialogFooter>
        <Button variant="ghost" class="w-full sm:w-auto" :disabled="isLoading" @click="handleOpenChange(false)">
          {{ t("common.cancel") }}
        </Button>
        <Button
          variant="destructive"
          class="w-full sm:w-auto"
          :disabled="
            isLoading ||
            totpState === 'unavailable' ||
            (totpState === 'disabled' && currentPassword.length === 0) ||
            (totpState === 'enabled' && totpCode.length !== 6)
          "
          type="submit"
          form="logout-all"
        >
          <Loader2 v-if="isLoading" class="h-4 w-4 animate-spin" />
          {{ t("securityPage.sessions.logoutAllAction") }}
        </Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>
</template>
