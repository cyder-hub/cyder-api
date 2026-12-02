<script setup lang="ts">
import { computed, onBeforeUnmount, watch } from "vue";
import { onBeforeRouteLeave } from "vue-router";
import { encodeQR } from "qr";
import { Check, Copy, Download, Loader2 } from "lucide-vue-next";
import { useAppI18n } from "@/i18n";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { Label } from "@/components/ui/label";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import TotpField from "@/pages/login/components/TotpField.vue";
import PasswordField from "@/pages/login/components/PasswordField.vue";
import {
  confirmTotpEnrollment,
  confirmTotpReplacement,
  startTotpEnrollment,
  startTotpReplacement,
} from "@/services/auth";
import { copyText } from "@/utils/clipboard";
import { toastController } from "@/services/uiFeedback";
import TotpQrMatrix from "./TotpQrMatrix.vue";
import { createSelfTotpSetup, type TotpSetupMode } from "../selfTotpSetupState";


const props = defineProps<{
  open: boolean;
  mode: TotpSetupMode;
}>();

const emit = defineEmits<{
  "update:open": [value: boolean];
  completed: [];
}>();

const { t } = useAppI18n();
let recoveryDownloadUrl = "";
const { stage, currentPassword, currentTotpCode, newTotpCode, manualSecret, qrMatrix, recoveryCodes, recoveryCodesSaved, remainingSeconds, isLoading, verifying, error: errorCode, start, confirm, reset: resetSetup, finish: finishSetup, dispose: disposeSetup } = createSelfTotpSetup({
  mode: () => props.mode,
  startEnrollment: startTotpEnrollment, startReplacement: startTotpReplacement,
  confirmEnrollment: confirmTotpEnrollment, confirmReplacement: confirmTotpReplacement,
  qr: (uri) => encodeQR(uri, "raw", { ecc: "medium", border: 4 }),
  completed: () => emit("completed"),
  close: () => { revokeDownloadUrl(); emit("update:open", false); },
});
const error = computed(() => errorCode.value ? t(`securityPage.errors.${errorCode.value}`) : null);
const title = computed(() =>
  t(
    props.mode === "enroll"
      ? "securityPage.setup.enrollTitle"
      : "securityPage.setup.replaceTitle",
  ),
);

const revokeDownloadUrl = () => {
  if (!recoveryDownloadUrl) return;
  URL.revokeObjectURL(recoveryDownloadUrl);
  recoveryDownloadUrl = "";
};

const reset = () => { resetSetup(); revokeDownloadUrl(); };
const copyManualSecret = async () => {
  const copied = await copyText(manualSecret.value);
  if (copied) toastController.success(t("securityPage.setup.secretCopied"));
};

const copyRecoveryCodes = async () => {
  const copied = await copyText(recoveryCodes.value.join("\n"));
  if (copied) {
    toastController.success(t("securityPage.setup.recoveryCopied"));
  }
};

const downloadRecoveryCodes = () => {
  revokeDownloadUrl();
  const blob = new Blob([`${recoveryCodes.value.join("\n")}\n`], {
    type: "text/plain;charset=utf-8",
  });
  recoveryDownloadUrl = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = recoveryDownloadUrl;
  link.download = "cyder-recovery-codes.txt";
  link.click();
  setTimeout(revokeDownloadUrl, 0);
};

const finish = finishSetup;

const handleOpenChange = (open: boolean) => {
  if (open) {
    emit("update:open", true);
    return;
  }
  if (
    isLoading.value ||
    (stage.value === "recovery_codes" && !recoveryCodesSaved.value)
  ) {
    return;
  }
  emit("update:open", false);
  reset();
};

watch(
  () => [props.open, props.mode],
  reset,
);

onBeforeRouteLeave(() => reset());
onBeforeUnmount(() => { disposeSetup(); revokeDownloadUrl(); });
defineExpose({ reset });
</script>

<template>
  <Dialog v-if="!verifying" :open="open" @update:open="handleOpenChange">
    <DialogContent
      class="overflow-hidden"
      :class="stage === 'credentials' && mode === 'replace' ? 'totp-prompt' : 'sm:max-w-md'"
      v-bind="stage === 'credentials' ? { 'aria-describedby': undefined } : {}"
      :show-close-button="!isLoading && (stage !== 'recovery_codes' || recoveryCodesSaved)"
      @interact-outside.prevent
    >
      <DialogHeader class="pr-8 text-left">
        <DialogTitle>{{ stage === "recovery_codes" ? t("securityPage.setup.recoveryWarningTitle") : title }}</DialogTitle>
        <DialogDescription v-if="stage !== 'credentials'">{{ t(`securityPage.setup.${stage}Description`) }}</DialogDescription>
      </DialogHeader>

      <div class="min-h-0 overflow-y-auto p-1">
        <form
          v-if="stage === 'credentials'"
          id="totp-setup-credentials"
          class="space-y-5"
          @submit.prevent="start"
        >
          <PasswordField
            v-if="mode === 'enroll'"
            v-model="currentPassword"
            :disabled="isLoading"
            :label="t('securityPage.currentPassword')"
            :placeholder="t('securityPage.currentPasswordPlaceholder')"
          />
          <TotpField
            v-if="mode === 'replace'"
            v-model="currentTotpCode"
            centered
            :disabled="isLoading"
            :label="t('securityPage.currentTotpCode')"
          />
        </form>

        <form v-else-if="stage === 'setup'" id="totp-setup-confirm" class="space-y-5" @submit.prevent="confirm">
          <div class="mx-auto w-full max-w-[18rem] border border-gray-200 bg-white p-3">
            <TotpQrMatrix
              :matrix="qrMatrix"
              :label="t('securityPage.setup.qrLabel')"
            />
          </div>
          <div class="space-y-2 border-y border-gray-100 py-4">
            <p class="text-xs font-medium uppercase tracking-wider text-gray-500">
              {{ t("securityPage.setup.manualSecret") }}
            </p>
            <div class="flex items-start gap-2">
              <code class="min-w-0 flex-1 break-all font-mono text-sm text-gray-900">
                {{ manualSecret }}
              </code>
              <Button
                type="button"
                variant="outline"
                size="sm"
                :aria-label="t('securityPage.setup.copySecret')"
                @click="copyManualSecret"
              >
                <Copy class="h-4 w-4" />
                {{ t("securityPage.setup.copy") }}
              </Button>
            </div>
          </div>
          <div class="flex flex-col items-center gap-2">
            <TotpField
              v-model="newTotpCode"
              centered
              :disabled="isLoading"
              :label="t('securityPage.newTotpCode')"
            />
            <p class="text-xs text-muted-foreground">
              {{ t("securityPage.setup.expires", { seconds: remainingSeconds }) }}
            </p>
          </div>
        </form>

        <div v-else class="space-y-5">
          <ul class="grid grid-cols-1 gap-2 sm:grid-cols-2">
            <li
              v-for="code in recoveryCodes"
              :key="code"
              class="rounded-md border border-gray-200 bg-gray-50 px-3 py-2 font-mono text-sm text-gray-900"
            >
              {{ code }}
            </li>
          </ul>
          <div class="flex flex-col gap-2 sm:flex-row">
            <Button type="button" variant="outline" class="sm:flex-1" @click="copyRecoveryCodes">
              <Copy class="h-4 w-4" />
              {{ t("securityPage.setup.copyRecovery") }}
            </Button>
            <Button type="button" variant="outline" class="sm:flex-1" @click="downloadRecoveryCodes">
              <Download class="h-4 w-4" />
              {{ t("securityPage.setup.downloadRecovery") }}
            </Button>
          </div>
          <Label class="flex cursor-pointer items-start gap-3 border-t border-gray-100 pt-4">
            <Checkbox v-model="recoveryCodesSaved" class="mt-0.5" />
            <span class="text-sm leading-6 text-gray-700">
              {{ t("securityPage.setup.recoverySaved") }}
            </span>
          </Label>
        </div>

        <div
          v-if="error"
          class="mt-5 rounded-lg border border-red-200 bg-red-50 px-3 py-2 text-sm text-red-700"
        >
          {{ error }}
        </div>
      </div>

      <DialogFooter>
        <Button
          v-if="stage !== 'recovery_codes'"
          type="button"
          variant="ghost"
          class="w-full text-gray-600 sm:w-auto"
          :disabled="isLoading"
          @click="handleOpenChange(false)"
        >
          {{ t("common.cancel") }}
        </Button>
        <Button
          v-if="stage === 'credentials'"
          type="submit"
          form="totp-setup-credentials"
          class="w-full sm:w-auto"
          :disabled="isLoading || (mode === 'enroll' ? !currentPassword : currentTotpCode.length !== 6)"
        >
          <Loader2 v-if="isLoading" class="h-4 w-4 animate-spin" />
          {{ t("securityPage.setup.continue") }}
        </Button>
        <Button
          v-else-if="stage === 'setup'"
          type="submit"
          form="totp-setup-confirm"
          class="w-full sm:w-auto"
          :disabled="isLoading || newTotpCode.length !== 6"
        >
          <Loader2 v-if="isLoading" class="h-4 w-4 animate-spin" />
          {{ t("securityPage.setup.confirm") }}
        </Button>
        <Button
          v-else
          type="button"
          class="w-full sm:w-auto"
          :disabled="!recoveryCodesSaved"
          @click="finish"
        >
          <Check class="h-4 w-4" />
          {{ t("securityPage.setup.finish") }}
        </Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>
</template>
