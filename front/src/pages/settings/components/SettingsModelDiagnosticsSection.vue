<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted } from "vue";
import { useI18n } from "vue-i18n";
import { Loader2 } from "lucide-vue-next";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { listUserKeyOptions } from "@/services/users";
import {
  getModelDiagnosticSettings,
  updateModelDiagnosticSettings,
} from "@/services/modelDiagnostics";
import type { UserKeyOption } from "@/services/types/users";
import { toastController } from "@/services/uiFeedback";
import { useAuthStore } from "@/store/authStore";
import { createDiagnosticSettingsState, NO_DIAGNOSTIC_KEY } from "../diagnosticSettingsState";

const NONE = NO_DIAGNOSTIC_KEY;
const { t } = useI18n();
const auth = useAuthStore();
const { settings, apiKeys, selected, loading, saving, error: stateError, conflict, canWrite, dirty, load, save, dispose } = createDiagnosticSettingsState({
  subject: () => auth.subject, get: getModelDiagnosticSettings, keys: listUserKeyOptions,
  update: updateModelDiagnosticSettings, saved: () => toastController.success(t("settingsPage.modelDiagnostics.saved")),
});
const error = computed(() => stateError.value ? t(`settingsPage.modelDiagnostics.${stateError.value}`) : null);
const isExpired = (key: UserKeyOption["key"]) => key.expires_at != null && key.expires_at <= Date.now();
const selectable = (option: UserKeyOption) => option.owner.is_enabled && option.key.is_enabled && !isExpired(option.key);
const keyLabel = (key: { name: string; key_prefix: string; key_last4: string }) =>
  `${key.name} · ${key.key_prefix}••••${key.key_last4}`;
const optionLabel = (option: UserKeyOption) =>
  `${option.owner.nickname || option.owner.username} / ${keyLabel(option.key)}`;
const availabilityLabel = computed(() =>
  t(`settingsPage.modelDiagnostics.availability.${settings.value?.availability ?? "UNCONFIGURED"}`),
);

onMounted(() => void load());
onBeforeUnmount(dispose);
</script>

<template>
  <section id="model-diagnostics" class="flex scroll-mt-6 flex-col gap-4">
    <div>
      <h2 class="text-base font-semibold text-foreground">{{ t("settingsPage.modelDiagnostics.title") }}</h2>
      <p class="mt-1 text-sm text-muted-foreground">{{ t("settingsPage.modelDiagnostics.description") }}</p>
    </div>

    <div v-if="loading" class="flex items-center justify-center py-10">
      <Loader2 class="size-5 animate-spin" />
    </div>
    <div v-else class="border-y border-border py-4">
      <div class="flex flex-col gap-4 sm:flex-row sm:items-end sm:justify-between">
        <div class="min-w-0 flex-1">
          <div class="mb-2 flex flex-wrap items-center gap-2">
            <label class="text-sm font-medium" for="diagnostic-consumer-key">
              {{ t("settingsPage.modelDiagnostics.consumerKey") }}
            </label>
            <Badge variant="secondary">{{ availabilityLabel }}</Badge>
          </div>
          <Select v-if="canWrite" v-model="selected" :disabled="saving || loading">
            <SelectTrigger id="diagnostic-consumer-key" class="w-full sm:max-w-xl">
              <SelectValue :placeholder="t('settingsPage.modelDiagnostics.selectPlaceholder')" />
            </SelectTrigger>
            <SelectContent>
              <SelectItem :value="NONE">{{ t("settingsPage.modelDiagnostics.unconfigured") }}</SelectItem>
              <SelectItem
                v-for="option in apiKeys"
                :key="option.key.id"
                :value="String(option.key.id)"
                :disabled="!selectable(option)"
              >
                {{ optionLabel(option) }}
              </SelectItem>
            </SelectContent>
          </Select>
          <p v-if="!canWrite" class="text-sm">{{ settings?.default_api_key ? keyLabel(settings.default_api_key) : t("settingsPage.modelDiagnostics.unconfigured") }}</p>
          <p v-if="!canWrite" class="mt-2 text-xs text-muted-foreground">{{ t("settingsPage.modelDiagnostics.readOnly") }}</p>
          <p v-if="settings?.default_api_key && settings.availability !== 'AVAILABLE'" class="mt-2 text-xs text-muted-foreground">
            {{ t("settingsPage.modelDiagnostics.selectedUnavailable", { key: keyLabel(settings.default_api_key) }) }}
          </p>
          <p v-if="settings?.availability === 'MISSING'" class="mt-2 text-xs text-muted-foreground">
            {{ t("settingsPage.modelDiagnostics.missing") }}
          </p>
          <p v-if="error" class="mt-2 text-sm text-destructive" role="alert">{{ error }}</p>
        </div>
        <div class="flex shrink-0 gap-2">
          <Button v-if="!canWrite || stateError === 'loadFailed' || stateError === 'savedReadbackFailed'" variant="outline" :disabled="saving" @click="load()">{{ t("common.refresh") }}</Button>
          <Button v-if="canWrite && conflict" variant="outline" @click="load(selected)">
            {{ t("settingsPage.modelDiagnostics.reload") }}
          </Button>
          <Button v-if="canWrite" :disabled="!dirty || saving || loading || stateError === 'loadFailed' || stateError === 'savedReadbackFailed'" @click="save">
            <Loader2 v-if="saving" class="size-4 animate-spin" />
            {{ t("common.save") }}
          </Button>
        </div>
      </div>
    </div>
  </section>
</template>
