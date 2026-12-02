<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted } from "vue";
import { useI18n } from "vue-i18n";
import { Loader2 } from "lucide-vue-next";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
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
const keyLabel = (key: { name: string; key_mask: string }) =>
  `${key.name} (${key.key_mask})`;
const optionLabel = (option: UserKeyOption) =>
  `${option.owner.nickname || option.owner.username} / ${keyLabel(option.key)}`;
const availabilityLabel = computed(() =>
  t(`settingsPage.modelDiagnostics.availability.${settings.value?.availability ?? "UNCONFIGURED"}`),
);
const availabilityBadgeClass = computed(() => {
  const value = settings.value?.availability ?? "UNCONFIGURED";
  if (value === "AVAILABLE") return "border-emerald-200 bg-emerald-50 text-emerald-700";
  if (value === "UNCONFIGURED") return "border-gray-200 bg-gray-100 text-gray-600";
  return "border-amber-200 bg-amber-50 text-amber-800";
});
const availabilityDotClass = computed(() => {
  const value = settings.value?.availability ?? "UNCONFIGURED";
  if (value === "AVAILABLE") return "bg-emerald-500";
  if (value === "UNCONFIGURED") return "bg-gray-400";
  return "bg-amber-500";
});

onMounted(() => void load());
onBeforeUnmount(dispose);
</script>

<template>
  <section id="model-diagnostics" class="flex scroll-mt-6 flex-col gap-4 rounded-xl border border-gray-200/80 bg-white p-5 sm:p-6">
    <div class="flex flex-wrap items-start justify-between gap-2">
      <div>
        <h2 class="text-sm font-semibold text-gray-900">{{ t("settingsPage.modelDiagnostics.title") }}</h2>
        <p class="mt-1 text-xs leading-5 text-gray-500">{{ t("settingsPage.modelDiagnostics.description") }}</p>
      </div>
      <Badge variant="outline" :class="['shrink-0 gap-1.5 font-medium', availabilityBadgeClass]">
        <span class="h-1.5 w-1.5 shrink-0 rounded-full" :class="availabilityDotClass" />
        {{ availabilityLabel }}
      </Badge>
    </div>

    <div v-if="loading" class="space-y-2 border-t border-gray-100 pt-4">
      <Skeleton class="h-4 w-36" />
      <Skeleton class="h-9 w-full max-w-xl" />
    </div>
    <div v-else class="border-t border-gray-100 pt-4">
      <div class="flex flex-col gap-3 sm:flex-row sm:items-end sm:justify-between">
        <div class="min-w-0 flex-1">
          <label class="mb-1.5 block text-xs font-medium text-gray-700" for="diagnostic-consumer-key">
            {{ t("settingsPage.modelDiagnostics.consumerKey") }}
          </label>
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
          <p v-if="!canWrite" class="font-mono text-sm text-gray-900">{{ settings?.default_api_key ? keyLabel(settings.default_api_key) : t("settingsPage.modelDiagnostics.unconfigured") }}</p>
          <p v-if="!canWrite" class="mt-1.5 text-xs text-gray-500">{{ t("settingsPage.modelDiagnostics.readOnly") }}</p>
          <p v-if="settings?.default_api_key && settings.availability !== 'AVAILABLE'" class="mt-2 rounded-lg border border-amber-200 bg-amber-50 px-3 py-2 text-xs text-amber-900">
            {{ t("settingsPage.modelDiagnostics.selectedUnavailable", { key: keyLabel(settings.default_api_key) }) }}
          </p>
          <p v-if="settings?.availability === 'MISSING'" class="mt-2 text-xs text-amber-800">
            {{ t("settingsPage.modelDiagnostics.missing") }}
          </p>
          <p v-if="error" class="mt-2 rounded-lg border border-red-200 bg-red-50 px-3 py-2 text-xs text-red-700" role="alert">{{ error }}</p>
        </div>
        <div class="flex shrink-0 gap-2">
          <Button v-if="!canWrite || stateError === 'loadFailed' || stateError === 'savedReadbackFailed'" variant="outline" size="sm" :disabled="saving" @click="load()">{{ t("common.refresh") }}</Button>
          <Button v-if="canWrite && conflict" variant="outline" size="sm" @click="load(selected)">
            {{ t("settingsPage.modelDiagnostics.reload") }}
          </Button>
          <Button v-if="canWrite" size="sm" :disabled="!dirty || saving || loading || stateError === 'loadFailed' || stateError === 'savedReadbackFailed'" @click="save">
            <Loader2 v-if="saving" class="size-3.5 animate-spin" />
            {{ t("common.save") }}
          </Button>
        </div>
      </div>
    </div>
  </section>
</template>
