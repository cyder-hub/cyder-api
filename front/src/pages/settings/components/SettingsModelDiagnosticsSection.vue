<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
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
import type { ModelDiagnosticSettings } from "@/services/types";
import type { UserKeyOption } from "@/services/types/users";
import { toastController } from "@/services/uiFeedback";

const NONE = "NONE";
const { t } = useI18n();
const settings = ref<ModelDiagnosticSettings | null>(null);
const apiKeys = ref<UserKeyOption[]>([]);
const selected = ref(NONE);
const loading = ref(true);
const saving = ref(false);
const error = ref<string | null>(null);
const conflict = ref(false);
let controller: AbortController | null = null;

const isExpired = (key: UserKeyOption["key"]) => key.expires_at != null && key.expires_at <= Date.now();
const selectable = (option: UserKeyOption) => option.owner.is_enabled && option.key.is_enabled && !isExpired(option.key);
const keyLabel = (key: { name: string; key_prefix: string; key_last4: string }) =>
  `${key.name} · ${key.key_prefix}••••${key.key_last4}`;
const optionLabel = (option: UserKeyOption) =>
  `${option.owner.nickname || option.owner.username} / ${keyLabel(option.key)}`;
const dirty = computed(() => {
  if (!settings.value) return false;
  return selected.value !== String(settings.value.default_api_key_id ?? NONE);
});
const availabilityLabel = computed(() =>
  t(`settingsPage.modelDiagnostics.availability.${settings.value?.availability ?? "UNCONFIGURED"}`),
);

function serverMessage(cause: unknown): string | null {
  if (typeof cause !== "object" || cause === null || !("response" in cause)) return null;
  const response = (cause as { response?: { data?: { msg?: unknown } } }).response;
  return typeof response?.data?.msg === "string" ? response.data.msg : null;
}

function isRevisionConflict(cause: unknown): boolean {
  if (typeof cause !== "object" || cause === null || !("response" in cause)) return false;
  const response = (cause as {
    response?: { status?: number; data?: { code?: unknown; symbol?: unknown } };
  }).response;
  return response?.status === 409
    && response.data?.code === 1223
    && response.data.symbol === "MODEL_DIAGNOSTIC_SETTINGS_REVISION_CONFLICT";
}

async function load(preserveSelection?: string) {
  controller?.abort();
  controller = new AbortController();
  loading.value = true;
  error.value = null;
  try {
    const [current, keys] = await Promise.all([
      getModelDiagnosticSettings(controller.signal),
      listUserKeyOptions(controller.signal),
    ]);
    settings.value = current;
    apiKeys.value = keys;
    const intended = preserveSelection && (
      preserveSelection === NONE || keys.some((option) => String(option.key.id) === preserveSelection)
    ) ? preserveSelection : String(current.default_api_key_id ?? NONE);
    selected.value = intended;
  } catch (cause) {
    if (controller.signal.aborted) return;
    error.value = serverMessage(cause) ?? t("settingsPage.modelDiagnostics.loadFailed");
  } finally {
    if (!controller.signal.aborted) loading.value = false;
  }
}

async function save() {
  if (!settings.value || !dirty.value || saving.value) return;
  const intended = selected.value;
  saving.value = true;
  error.value = null;
  conflict.value = false;
  controller?.abort();
  controller = new AbortController();
  try {
    const updated = await updateModelDiagnosticSettings({
      expected_revision: settings.value.revision,
      default_api_key_id: intended === NONE ? null : Number(intended),
    }, controller.signal);
    settings.value = updated;
    selected.value = String(updated.default_api_key_id ?? NONE);
    toastController.success(t("settingsPage.modelDiagnostics.saved"));
  } catch (cause) {
    if (controller.signal.aborted) return;
    if (isRevisionConflict(cause)) {
      conflict.value = true;
      await load(intended);
      conflict.value = true;
      error.value = t("settingsPage.modelDiagnostics.conflict");
    } else {
      error.value = serverMessage(cause) ?? t("settingsPage.modelDiagnostics.saveFailed");
    }
  } finally {
    if (!controller?.signal.aborted) saving.value = false;
  }
}

onMounted(() => void load());
onBeforeUnmount(() => controller?.abort());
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
          <Select v-model="selected">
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
          <p v-if="settings?.default_api_key && settings.availability !== 'AVAILABLE'" class="mt-2 text-xs text-muted-foreground">
            {{ t("settingsPage.modelDiagnostics.selectedUnavailable", { key: keyLabel(settings.default_api_key) }) }}
          </p>
          <p v-if="settings?.availability === 'MISSING'" class="mt-2 text-xs text-muted-foreground">
            {{ t("settingsPage.modelDiagnostics.missing") }}
          </p>
          <p v-if="error" class="mt-2 text-sm text-destructive" role="alert">{{ error }}</p>
        </div>
        <div class="flex shrink-0 gap-2">
          <Button v-if="conflict" variant="outline" @click="load(selected)">
            {{ t("settingsPage.modelDiagnostics.reload") }}
          </Button>
          <Button :disabled="!dirty || saving" @click="save">
            <Loader2 v-if="saving" class="size-4 animate-spin" />
            {{ t("common.save") }}
          </Button>
        </div>
      </div>
    </div>
  </section>
</template>
