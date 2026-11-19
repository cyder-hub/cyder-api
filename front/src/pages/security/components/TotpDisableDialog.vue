<script setup lang="ts">
import { onBeforeUnmount, ref, watch } from "vue";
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
import TotpField from "@/pages/login/components/TotpField.vue";
import { disableTotp } from "@/services/auth";
import { authErrorCode } from "@/services/authErrors";
import { toastController } from "@/services/uiFeedback";
import { onAccountScopeChange } from "@/services/accountScope";
import { watchCredentialDialogVerification } from "@/composables/credentialDialogVerification";

const props = defineProps<{ open: boolean }>();
const emit = defineEmits<{
  "update:open": [value: boolean];
  completed: [];
}>();
const { t } = useAppI18n();

const totpCode = ref("");
const isLoading = ref(false);
const error = ref<string | null>(null);

let attemptEpoch = 0;
const reset = () => {
  attemptEpoch += 1;
  isLoading.value = false;
  totpCode.value = "";
  error.value = null;
};

watch(
  () => props.open,
  () => reset(),
);

const errorKeyForCode = (code: number | null) => {
  if (code === 1410) return "securityPage.errors.totpInvalid";
  if (code === 1411) return "securityPage.errors.stateChanged";
  if (code === 1413) return "securityPage.errors.busy";
  if (code === 1414) return "securityPage.errors.unavailable";
  return "securityPage.errors.failed";
};

const closeForScope = () => { reset(); emit("update:open", false); };
const stopScope = onAccountScopeChange(closeForScope);
const { verifying, stopVerification } = watchCredentialDialogVerification(() => !isLoading.value, closeForScope);
onBeforeUnmount(() => { stopScope(); stopVerification(); reset(); });

const handleOpenChange = (open: boolean) => {
  if (!isLoading.value) emit("update:open", open);
};

const submit = async () => {
  if (verifying.value || isLoading.value || totpCode.value.length !== 6) return;
  isLoading.value = true;
  error.value = null;
  const started = attemptEpoch;
  try {
    await disableTotp(totpCode.value);
    if (started !== attemptEpoch) return;
    toastController.success(t("securityPage.disable.success"));
    emit("completed");
    emit("update:open", false);
    reset();
  } catch (caught) {
    if (started !== attemptEpoch) return;
    totpCode.value = "";
    error.value = t(errorKeyForCode(authErrorCode(caught)));
  } finally {
    if (started === attemptEpoch) isLoading.value = false;
  }
};
</script>

<template>
  <Dialog v-if="!verifying" :open="open" @update:open="handleOpenChange">
    <DialogContent class="totp-prompt" :show-close-button="!isLoading" @interact-outside.prevent>
      <DialogHeader>
        <DialogTitle>{{ t("securityPage.disable.title") }}</DialogTitle>
        <DialogDescription>{{ t("securityPage.disable.description") }}</DialogDescription>
      </DialogHeader>
      <form id="totp-disable" class="space-y-4" @submit.prevent="submit">
        <TotpField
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
        <Button variant="ghost" :disabled="isLoading" @click="handleOpenChange(false)">
          {{ t("common.cancel") }}
        </Button>
        <Button type="submit" form="totp-disable" variant="destructive" :disabled="isLoading || totpCode.length !== 6">
          <Loader2 v-if="isLoading" class="h-4 w-4 animate-spin" />
          {{ t("securityPage.disable.action") }}
        </Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>
</template>
