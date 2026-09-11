<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { onBeforeRouteLeave } from "vue-router";
import {
  CircleCheck,
  Download,
  FileCheck2,
  FileUp,
  Loader2,
  PackageOpen,
  RefreshCcw,
  ShieldCheck,
  TriangleAlert,
  Upload,
} from "lucide-vue-next";

import PageHeader from "@/components/PageHeader.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Card,
  CardContent,
  CardDescription,
  CardFooter,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";
import { Checkbox } from "@/components/ui/checkbox";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { useAppI18n, type AppI18nKey } from "@/i18n";
import { formatTimestamp } from "@/utils/datetime";
import { savePortableConfigPackage } from "@/services/portableConfigDownload";
import { PORTABLE_CONFIG_ERROR_CODES } from "@/services/portableConfig";
import type {
  PortableConfigActivationState,
  PortableConfigCompatibilityKind,
  PortableConfigExportDownload,
  PortableConfigInspectModule,
  PortableConfigSafeModuleSummary,
} from "@/services/types/portableConfig";
import { usePortableConfigStore } from "@/store/portableConfigStore";

const { t, locale } = useAppI18n();
const store = usePortableConfigStore();

type ExportSummary = Pick<
  PortableConfigExportDownload,
  | "exported_keys"
  | "skipped_disabled_keys"
  | "skipped_deleted_keys"
  | "skipped_expired_keys"
  | "skipped_invalid_credential_keys"
>;

const exportPassphrase = ref("");
const exportPassphraseConfirmation = ref("");
const exportSummary = ref<ExportSummary | null>(null);
const exportFeedback = ref<"success" | null>(null);
const exportBrowserSaveFailed = ref(false);
const statusLoading = ref(false);
const importPassphraseConfirmation = ref("");

const activationKeys: Record<PortableConfigActivationState, AppI18nKey> = {
  NO_IMPORT: "portableConfigPage.status.activation.NO_IMPORT",
  ACTIVE: "portableConfigPage.status.activation.ACTIVE",
  RESTART_REQUIRED: "portableConfigPage.status.activation.RESTART_REQUIRED",
};

const eligibilityKeys: Record<"CLEAN" | "NON_EMPTY", AppI18nKey> = {
  CLEAN: "portableConfigPage.status.eligibility.CLEAN",
  NON_EMPTY: "portableConfigPage.status.eligibility.NON_EMPTY",
};

const errorKeys: Partial<Record<number, AppI18nKey>> = {
  [PORTABLE_CONFIG_ERROR_CODES.PACKAGE_TOO_LARGE]:
    "portableConfigPage.errors.packageTooLarge",
  [PORTABLE_CONFIG_ERROR_CODES.INVALID_MAGIC]:
    "portableConfigPage.errors.invalidMagic",
  [PORTABLE_CONFIG_ERROR_CODES.INVALID_METADATA]:
    "portableConfigPage.errors.invalidMetadata",
  [PORTABLE_CONFIG_ERROR_CODES.UNSUPPORTED_VERSION]:
    "portableConfigPage.errors.unsupportedVersion",
  [PORTABLE_CONFIG_ERROR_CODES.UNSUPPORTED_CRYPTO]:
    "portableConfigPage.errors.unsupportedCrypto",
  [PORTABLE_CONFIG_ERROR_CODES.INVALID_LENGTH]:
    "portableConfigPage.errors.invalidLength",
  [PORTABLE_CONFIG_ERROR_CODES.DIGEST_MISMATCH]:
    "portableConfigPage.errors.digestMismatch",
  [PORTABLE_CONFIG_ERROR_CODES.CRYPTO_BUSY]:
    "portableConfigPage.errors.cryptoBusy",
  [PORTABLE_CONFIG_ERROR_CODES.NOTHING_TO_EXPORT]:
    "portableConfigPage.errors.nothingToExport",
  [PORTABLE_CONFIG_ERROR_CODES.AUTHENTICATION_FAILED]:
    "portableConfigPage.errors.authenticationFailed",
  [PORTABLE_CONFIG_ERROR_CODES.MANIFEST_INVALID]:
    "portableConfigPage.errors.manifestInvalid",
  [PORTABLE_CONFIG_ERROR_CODES.DEPENDENCY_INVALID]:
    "portableConfigPage.errors.dependencyInvalid",
  [PORTABLE_CONFIG_ERROR_CODES.DOMAIN_INVALID]:
    "portableConfigPage.errors.domainInvalid",
  [PORTABLE_CONFIG_ERROR_CODES.TARGET_NOT_EMPTY]:
    "portableConfigPage.errors.targetNotEmpty",
  [PORTABLE_CONFIG_ERROR_CODES.PREVIEW_MISMATCH]:
    "portableConfigPage.errors.previewMismatch",
  [PORTABLE_CONFIG_ERROR_CODES.TARGET_CHANGED]:
    "portableConfigPage.errors.targetChanged",
  [PORTABLE_CONFIG_ERROR_CODES.APPLY_CONFLICT]:
    "portableConfigPage.errors.applyConflict",
  [PORTABLE_CONFIG_ERROR_CODES.OPERATION_UNAVAILABLE]:
    "portableConfigPage.errors.operationUnavailable",
  [PORTABLE_CONFIG_ERROR_CODES.RESTART_REQUIRED]:
    "portableConfigPage.errors.restartRequired",
  [PORTABLE_CONFIG_ERROR_CODES.SECRET_UNAVAILABLE]:
    "portableConfigPage.errors.secretUnavailable",
  [PORTABLE_CONFIG_ERROR_CODES.INVALID_REQUEST]:
    "portableConfigPage.errors.invalidRequest",
  [PORTABLE_CONFIG_ERROR_CODES.SEMANTIC_UNSUPPORTED]:
    "portableConfigPage.errors.semanticUnsupported",
};

const moduleKeys: Record<PortableConfigInspectModule["module"], AppI18nKey> = {
  PROVIDER_CONNECTIVITY: "portableConfigPage.modules.PROVIDER_CONNECTIVITY",
  PHYSICAL_MODEL: "portableConfigPage.modules.PHYSICAL_MODEL",
  LOGICAL_MODEL: "portableConfigPage.modules.LOGICAL_MODEL",
  REQUEST_PATCH: "portableConfigPage.modules.REQUEST_PATCH",
  COST_CONFIGURATION: "portableConfigPage.modules.COST_CONFIGURATION",
  DOWNSTREAM_API_KEY: "portableConfigPage.modules.DOWNSTREAM_API_KEY",
};

const previewCountDefinitions: Array<{
  key: keyof PortableConfigSafeModuleSummary;
  label: AppI18nKey;
}> = [
  { key: "providers", label: "portableConfigPage.counts.providers" },
  { key: "sources", label: "portableConfigPage.counts.sources" },
  {
    key: "provider_credentials",
    label: "portableConfigPage.counts.provider_credentials",
  },
  {
    key: "physical_models",
    label: "portableConfigPage.counts.physical_models",
  },
  {
    key: "source_bindings",
    label: "portableConfigPage.counts.source_bindings",
  },
  { key: "logical_models", label: "portableConfigPage.counts.logical_models" },
  { key: "patch_variants", label: "portableConfigPage.counts.patch_variants" },
  { key: "patch_rules", label: "portableConfigPage.counts.patch_rules" },
  { key: "rate_cards", label: "portableConfigPage.counts.rate_cards" },
  { key: "rate_versions", label: "portableConfigPage.counts.rate_versions" },
  { key: "price_bands", label: "portableConfigPage.counts.price_bands" },
  { key: "price_items", label: "portableConfigPage.counts.price_items" },
  { key: "time_windows", label: "portableConfigPage.counts.time_windows" },
  {
    key: "model_rate_card_bindings",
    label: "portableConfigPage.counts.model_rate_card_bindings",
  },
  {
    key: "pricing_adjustments",
    label: "portableConfigPage.counts.pricing_adjustments",
  },
  { key: "api_keys", label: "portableConfigPage.counts.api_keys" },
];

const compatibilityFieldKeys: Record<string, AppI18nKey> = {
  provider_connectivity: "portableConfigPage.compatibility.provider_connectivity",
  physical_model: "portableConfigPage.compatibility.physical_model",
  logical_model: "portableConfigPage.compatibility.logical_model",
  request_patch: "portableConfigPage.compatibility.request_patch",
  cost_configuration: "portableConfigPage.compatibility.cost_configuration",
  "downstream_api_key.credential":
    "portableConfigPage.compatibility.downstream_api_key.credential",
  "downstream_api_key.governance":
    "portableConfigPage.compatibility.downstream_api_key.governance",
  database_identity: "portableConfigPage.compatibility.database_identity",
};

const compatibilityKindKeys: Record<PortableConfigCompatibilityKind, AppI18nKey> = {
  PRESERVED: "portableConfigPage.compatibility.PRESERVED",
  MAPPED: "portableConfigPage.compatibility.MAPPED",
  RESET_WITH_WARNING: "portableConfigPage.compatibility.RESET_WITH_WARNING",
  BLOCKED: "portableConfigPage.compatibility.BLOCKED",
};

const steps: Array<{ label: AppI18nKey; key: "inspect" | "preview" | "apply" | "restart" }> = [
  { key: "inspect", label: "portableConfigPage.steps.inspect" },
  { key: "preview", label: "portableConfigPage.steps.preview" },
  { key: "apply", label: "portableConfigPage.steps.apply" },
  { key: "restart", label: "portableConfigPage.steps.restart" },
];

function translateKey(key: AppI18nKey): string {
  return t(key, {} as never);
}

function formatCount(value: number | null | undefined): string {
  return value == null ? "—" : new Intl.NumberFormat(locale.value).format(value);
}

function formatBytes(value: number): string {
  if (value < 1024) return `${formatCount(value)} B`;
  return `${(value / 1024).toFixed(1)} KiB`;
}

function formatDate(value: number | null | undefined): string {
  return formatTimestamp(value, locale.value) || translateKey("common.notAvailable");
}

function normalizedPassphraseLength(value: string): number {
  return Array.from(value.normalize("NFC")).length;
}

function isValidPassphrase(value: string): boolean {
  const length = normalizedPassphraseLength(value);
  return length >= 15 && length <= 128;
}

function passphraseLengthKey(value: string): AppI18nKey {
  return normalizedPassphraseLength(value) > 128
    ? "portableConfigPage.errors.passphraseTooLong"
    : "portableConfigPage.errors.passphraseTooShort";
}

function normalizedPassphrase(value: string): string {
  return value.normalize("NFC");
}

const exportPassphraseValid = computed(() => isValidPassphrase(exportPassphrase.value));
const exportPassphrasesMatch = computed(
  () =>
    exportPassphrase.value.length > 0 &&
    normalizedPassphrase(exportPassphrase.value) ===
      normalizedPassphrase(exportPassphraseConfirmation.value),
);
const exportFormError = computed(() => {
  if (exportBrowserSaveFailed.value) {
    return translateKey("portableConfigPage.errors.browserSaveFailed");
  }
  if (exportPassphrase.value && !exportPassphraseValid.value) {
    return translateKey(passphraseLengthKey(exportPassphrase.value));
  }
  if (exportPassphraseConfirmation.value && !exportPassphrasesMatch.value) {
    return translateKey("portableConfigPage.export.mismatch");
  }
  return null;
});
const canExport = computed(
  () =>
    exportPassphraseValid.value &&
    exportPassphrasesMatch.value &&
    !store.isBusy &&
    !store.restartRequired,
);

const importPassphraseValid = computed(() => isValidPassphrase(store.passphrase));
const importPassphrasesMatch = computed(
  () =>
    store.passphrase.length > 0 &&
    normalizedPassphrase(store.passphrase) ===
      normalizedPassphrase(importPassphraseConfirmation.value),
);
const importPassphraseError = computed(() => {
  if (store.passphrase && !importPassphraseValid.value) {
    return translateKey(passphraseLengthKey(store.passphrase));
  }
  if (
    importPassphraseConfirmation.value &&
    !importPassphrasesMatch.value
  ) {
    return translateKey("portableConfigPage.import.mismatch");
  }
  return null;
});
const canPreview = computed(
  () =>
    store.canPreview &&
    importPassphraseValid.value &&
    importPassphrasesMatch.value,
);

const activationLabel = computed(() =>
  translateKey(
    activationKeys[store.status?.activation_state ?? "NO_IMPORT"],
  ),
);
const activationClass = computed(() => {
  const state = store.status?.activation_state ?? "NO_IMPORT";
  if (state === "RESTART_REQUIRED") {
    return "border-amber-200 bg-amber-50 text-amber-800";
  }
  if (state === "ACTIVE") {
    return "border-emerald-200 bg-emerald-50 text-emerald-800";
  }
  return "border-gray-200 bg-gray-50 text-gray-700";
});
const eligibilityLabel = computed(() => {
  const eligibility = store.status?.configuration_target_eligibility;
  return eligibility ? translateKey(eligibilityKeys[eligibility]) : null;
});

const operationErrorMessage = computed(() => {
  const code = store.lastError?.code;
  if (code == null) return null;
  const key = errorKeys[code] ?? "portableConfigPage.errors.unknown";
  return translateKey(key);
});

const targetDetails = computed(() => {
  const details = store.lastError?.details;
  if (!details) return [];
  return [
    {
      label: translateKey("portableConfigPage.target.providerConnectivity"),
      value: details.provider_connectivity,
    },
    {
      label: translateKey("portableConfigPage.target.physicalModel"),
      value: details.physical_model,
    },
    {
      label: translateKey("portableConfigPage.target.logicalModel"),
      value: details.logical_model,
    },
    {
      label: translateKey("portableConfigPage.target.requestPatch"),
      value: details.request_patch,
    },
    {
      label: translateKey("portableConfigPage.target.costConfiguration"),
      value: details.cost_configuration,
    },
  ];
});

function inspectCountEntries(module: PortableConfigInspectModule) {
  switch (module.module) {
    case "PROVIDER_CONNECTIVITY":
      return [
        {
          label: translateKey("portableConfigPage.counts.providers"),
          value: module.providers,
        },
        {
          label: translateKey("portableConfigPage.counts.sources"),
          value: module.sources,
        },
        {
          label: translateKey("portableConfigPage.counts.provider_credentials"),
          value: module.provider_credentials,
        },
      ];
    case "PHYSICAL_MODEL":
      return [
        {
          label: translateKey("portableConfigPage.counts.physical_models"),
          value: module.physical_models,
        },
        {
          label: translateKey("portableConfigPage.counts.source_bindings"),
          value: module.source_bindings ?? module.source_selections,
        },
      ];
    case "LOGICAL_MODEL":
      return [
        {
          label: translateKey("portableConfigPage.counts.logical_models"),
          value: module.logical_models,
        },
      ];
    case "REQUEST_PATCH":
      return [
        {
          label: translateKey("portableConfigPage.counts.patch_variants"),
          value: module.patch_variants,
        },
        {
          label: translateKey("portableConfigPage.counts.patch_rules"),
          value: module.patch_rules,
        },
      ];
    case "COST_CONFIGURATION":
      return [
        {
          label: translateKey("portableConfigPage.counts.rate_cards"),
          value: module.rate_cards,
        },
        {
          label: translateKey("portableConfigPage.counts.rate_versions"),
          value: module.rate_versions,
        },
        {
          label: translateKey("portableConfigPage.counts.price_bands"),
          value: module.price_bands,
        },
        {
          label: translateKey("portableConfigPage.counts.price_items"),
          value: module.price_items,
        },
        {
          label: translateKey("portableConfigPage.counts.time_windows"),
          value: module.time_windows,
        },
        {
          label: translateKey("portableConfigPage.counts.model_rate_card_bindings"),
          value: module.model_rate_card_bindings ?? module.model_bindings,
        },
        {
          label: translateKey("portableConfigPage.counts.pricing_adjustments"),
          value: module.pricing_adjustments ?? module.promotions,
        },
      ];
    case "DOWNSTREAM_API_KEY":
      return [
        {
          label: translateKey("portableConfigPage.counts.api_keys"),
          value: module.api_keys,
        },
      ];
  }
}

const inspectionModules = computed(() =>
  (store.inspection?.modules ?? []).map((module) => ({
    label: translateKey(moduleKeys[module.module]),
    schemaVersion: module.schema_version,
    counts: inspectCountEntries(module),
  })),
);

const previewCounts = computed(() => {
  const modules = store.preview?.modules;
  if (!modules) return [];
  return previewCountDefinitions.map((definition) => ({
    label: translateKey(definition.label),
    value: modules[definition.key],
  }));
});

const receipt = computed(
  () => store.lastApply?.last_import ?? store.status?.last_import ?? null,
);
const receiptOutcome = computed(() => store.lastApply?.outcome ?? null);
const receiptCounts = computed(() => {
  const modules = receipt.value?.modules;
  if (!modules) return [];
  return previewCountDefinitions.map((definition) => ({
    label: translateKey(definition.label),
    value: modules[definition.key],
  }));
});

function compatibilityFieldLabel(fieldCategory: string): string {
  return translateKey(
    compatibilityFieldKeys[fieldCategory] ??
      "portableConfigPage.compatibility.unknown",
  );
}

function compatibilityKindLabel(kind: PortableConfigCompatibilityKind): string {
  return translateKey(compatibilityKindKeys[kind]);
}

function isStepDone(step: "inspect" | "preview" | "apply" | "restart"): boolean {
  if (step === "inspect") return store.inspection !== null;
  if (step === "preview") return store.preview !== null;
  if (step === "apply") return store.lastApply !== null;
  return store.status?.activation_state === "ACTIVE";
}

function handleFileChange(event: Event): void {
  const input = event.currentTarget as HTMLInputElement;
  store.setFile(input.files?.item(0) ?? null);
  importPassphraseConfirmation.value = "";
}

function handleImportPassphrase(value: string | number): void {
  store.setPassphrase(String(value));
  importPassphraseConfirmation.value = "";
}

function handleApplyAcknowledgement(value: boolean | "indeterminate"): void {
  store.setApplyAcknowledged(value === true);
}

async function handleInspect(): Promise<void> {
  try {
    await store.inspectFile();
  } catch {
    // The store keeps only the safe, mapped error projection for the page.
  }
}

async function handlePreview(): Promise<void> {
  try {
    await store.previewImport();
  } catch {
    // The store keeps only the safe, mapped error projection for the page.
  }
}

async function handleApply(): Promise<void> {
  try {
    await store.applyImport();
  } catch {
    // The store keeps only the safe, mapped error projection for the page.
  }
}

async function refreshStatus(): Promise<void> {
  if (statusLoading.value) return;
  statusLoading.value = true;
  try {
    await store.loadStatus();
  } catch {
    // The store exposes a safe error code; raw response text is not rendered.
  } finally {
    statusLoading.value = false;
  }
}

async function handleExport(): Promise<void> {
  if (!canExport.value) return;
  exportFeedback.value = null;
  exportBrowserSaveFailed.value = false;
  let download: PortableConfigExportDownload;
  try {
    download = await store.exportConfig(exportPassphrase.value);
  } catch {
    // The store keeps only the safe, mapped error projection for the page.
    exportPassphrase.value = "";
    exportPassphraseConfirmation.value = "";
    return;
  }
  try {
    savePortableConfigPackage(download);
    exportSummary.value = {
      exported_keys: download.exported_keys,
      skipped_disabled_keys: download.skipped_disabled_keys,
      skipped_deleted_keys: download.skipped_deleted_keys,
      skipped_expired_keys: download.skipped_expired_keys,
      skipped_invalid_credential_keys: download.skipped_invalid_credential_keys,
    };
    exportFeedback.value = "success";
  } catch {
    exportBrowserSaveFailed.value = true;
  } finally {
    exportPassphrase.value = "";
    exportPassphraseConfirmation.value = "";
  }
}

function clearImport(): void {
  store.cancel();
  importPassphraseConfirmation.value = "";
  resetFileInput();
}

function resetFileInput(): void {
  const input = document.getElementById("portable-config-file") as HTMLInputElement | null;
  if (input) input.value = "";
}

function clearPageState(): void {
  store.resetForAuthChange();
  exportPassphrase.value = "";
  exportPassphraseConfirmation.value = "";
  exportSummary.value = null;
  exportFeedback.value = null;
  exportBrowserSaveFailed.value = false;
  importPassphraseConfirmation.value = "";
  resetFileInput();
}

onMounted(() => {
  void refreshStatus();
});

onBeforeRouteLeave(() => {
  clearPageState();
});

onBeforeUnmount(() => {
  clearPageState();
});
</script>

<template>
  <div class="app-page overflow-x-hidden">
    <div class="app-page-shell space-y-5 sm:space-y-6">
      <PageHeader :title="t('portableConfigPage.title')">
        <template #meta>
          <p class="mt-1 max-w-3xl text-sm leading-6 text-gray-500">
            {{ t("portableConfigPage.description") }}
          </p>
        </template>
        <template #actions>
          <Button
            variant="outline"
            class="w-full sm:w-auto"
            :disabled="statusLoading"
            @click="refreshStatus"
          >
            <RefreshCcw class="h-4 w-4" :class="{ 'animate-spin': statusLoading }" />
            {{ t("common.refresh") }}
          </Button>
        </template>
      </PageHeader>

      <div class="grid gap-3 rounded-xl border border-amber-200 bg-amber-50 px-4 py-4 text-sm text-amber-900 sm:grid-cols-[auto_1fr] sm:items-start sm:px-5">
        <TriangleAlert class="mt-0.5 h-5 w-5 text-amber-700" aria-hidden="true" />
        <p class="leading-6">{{ t("portableConfigPage.notBackup") }}</p>
      </div>

      <section class="grid gap-4 lg:grid-cols-[minmax(0,1.1fr)_minmax(18rem,0.9fr)]">
        <Card>
          <CardHeader>
            <div class="flex items-start gap-3">
              <div class="flex h-9 w-9 shrink-0 items-center justify-center rounded-md border border-gray-200 bg-gray-50 text-gray-700">
                <PackageOpen class="h-4 w-4" aria-hidden="true" />
              </div>
              <div class="min-w-0">
                <CardTitle>{{ t("portableConfigPage.scope.title") }}</CardTitle>
                <CardDescription class="mt-2">
                  {{ t("portableConfigPage.scope.includedDescription") }}
                </CardDescription>
              </div>
            </div>
          </CardHeader>
          <CardContent class="grid gap-4 sm:grid-cols-2">
            <div class="rounded-lg border border-emerald-200 bg-emerald-50/60 p-4">
              <h2 class="text-sm font-semibold text-emerald-900">
                {{ t("portableConfigPage.scope.included") }}
              </h2>
              <p class="mt-2 text-sm leading-6 text-emerald-900/80">
                {{ t("portableConfigPage.scope.includedDescription") }}
              </p>
            </div>
            <div class="rounded-lg border border-gray-200 bg-gray-50 p-4">
              <h2 class="text-sm font-semibold text-gray-900">
                {{ t("portableConfigPage.scope.excluded") }}
              </h2>
              <p class="mt-2 text-sm leading-6 text-gray-600">
                {{ t("portableConfigPage.scope.excludedDescription") }}
              </p>
            </div>
          </CardContent>
        </Card>

        <Card>
          <CardHeader>
            <CardTitle>{{ t("portableConfigPage.scope.keyRule") }}</CardTitle>
            <CardDescription>{{ t("portableConfigPage.scope.keyRuleDescription") }}</CardDescription>
          </CardHeader>
          <CardContent class="space-y-3">
            <div class="rounded-lg border border-blue-200 bg-blue-50/60 p-4 text-sm leading-6 text-blue-900">
              {{ t("portableConfigPage.scope.resetRule") }}
            </div>
            <p class="text-xs leading-5 text-gray-500">
              {{ t("portableConfigPage.scope.excludedDescription") }}
            </p>
          </CardContent>
        </Card>
      </section>

      <Card>
        <CardHeader>
          <div class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
            <div>
              <CardTitle>{{ t("portableConfigPage.status.title") }}</CardTitle>
              <CardDescription class="mt-2">
                {{ statusLoading && !store.status ? t("portableConfigPage.status.loading") : t("portableConfigPage.import.description") }}
              </CardDescription>
            </div>
            <div class="flex flex-wrap items-center gap-2">
              <Badge variant="outline" :class="activationClass">
                {{ activationLabel }}
              </Badge>
              <Badge v-if="eligibilityLabel" variant="outline" class="border-gray-200 bg-gray-50 text-gray-700">
                {{ eligibilityLabel }}
              </Badge>
            </div>
          </div>
        </CardHeader>
        <CardContent>
          <div v-if="statusLoading && !store.status" class="flex items-center gap-2 text-sm text-gray-500" role="status" aria-live="polite">
            <Loader2 class="h-4 w-4 animate-spin" aria-hidden="true" />
            {{ t("portableConfigPage.status.loading") }}
          </div>
          <div v-else-if="!store.status && store.lastError" class="text-sm text-gray-600">
            {{ t("portableConfigPage.status.unavailable") }}
          </div>
          <div v-else class="grid gap-3 sm:grid-cols-2">
            <div class="rounded-lg border border-gray-100 bg-gray-50 p-3">
              <p class="text-xs font-medium uppercase tracking-wide text-gray-500">
                {{ t("portableConfigPage.status.lastImport") }}
              </p>
              <p class="mt-1 text-sm font-medium text-gray-900">
                {{ receipt ? t("portableConfigPage.status.lastImport") : t("portableConfigPage.status.noImport") }}
              </p>
              <p v-if="receipt" class="mt-1 text-xs text-gray-500">
                {{ t("portableConfigPage.status.lastImportAt", { date: formatDate(receipt.applied_at) }) }}
              </p>
            </div>
            <div class="rounded-lg border border-gray-100 bg-gray-50 p-3">
              <p class="text-xs font-medium uppercase tracking-wide text-gray-500">
                {{ t("portableConfigPage.preview.target") }}
              </p>
              <p class="mt-1 text-sm font-medium text-gray-900">
                {{ eligibilityLabel || t("common.notAvailable") }}
              </p>
              <p class="mt-1 text-xs leading-5 text-gray-500">
                {{ t("portableConfigPage.import.description") }}
              </p>
            </div>
          </div>
        </CardContent>
      </Card>

      <div v-if="operationErrorMessage && !store.restartRequired" class="rounded-xl border border-red-200 bg-red-50 px-4 py-3 text-sm text-red-800" role="alert" aria-live="assertive">
        <p class="font-medium">{{ operationErrorMessage }}</p>
        <div v-if="targetDetails.length" class="mt-3 grid gap-2 sm:grid-cols-2 lg:grid-cols-5">
          <div v-for="detail in targetDetails" :key="detail.label" class="rounded-md border border-red-100 bg-white/70 px-3 py-2">
            <p class="text-xs text-red-700/80">{{ detail.label }}</p>
            <p class="mt-1 font-semibold text-red-900">{{ formatCount(detail.value) }}</p>
          </div>
        </div>
      </div>

      <section v-if="store.restartRequired" class="rounded-xl border border-amber-300 bg-amber-50 px-4 py-5 sm:px-6" aria-live="polite">
        <div class="flex items-start gap-3">
          <TriangleAlert class="mt-0.5 h-5 w-5 shrink-0 text-amber-700" aria-hidden="true" />
          <div class="min-w-0">
            <div class="flex flex-wrap items-center gap-2">
              <h2 class="text-base font-semibold text-amber-950">
                {{ t("portableConfigPage.restart.title") }}
              </h2>
              <Badge variant="outline" class="border-amber-300 bg-white/60 text-amber-800">
                {{ t("portableConfigPage.status.activation.RESTART_REQUIRED") }}
              </Badge>
            </div>
            <p class="mt-2 max-w-3xl text-sm leading-6 text-amber-900/85">
              {{ t("portableConfigPage.restart.description") }}
            </p>
            <p class="mt-3 text-sm font-medium text-amber-950">
              {{ t("portableConfigPage.restart.nextStep") }}
            </p>
            <p class="mt-1 text-xs text-amber-800/80">
              {{ t("portableConfigPage.restart.noAction") }}
            </p>
          </div>
        </div>
      </section>

      <template v-else>
        <section class="grid gap-4 lg:grid-cols-2">
          <Card>
            <CardHeader>
              <div class="flex items-start gap-3">
                <div class="flex h-9 w-9 shrink-0 items-center justify-center rounded-md border border-gray-200 bg-gray-50 text-gray-700">
                  <Download class="h-4 w-4" aria-hidden="true" />
                </div>
                <div class="min-w-0">
                  <CardTitle>{{ t("portableConfigPage.export.title") }}</CardTitle>
                  <CardDescription class="mt-2">{{ t("portableConfigPage.export.description") }}</CardDescription>
                </div>
              </div>
            </CardHeader>
            <CardContent class="space-y-4">
              <div class="grid gap-3">
                <div>
                  <Label for="portable-config-export-passphrase" class="mb-1.5 block text-sm font-medium text-gray-800">
                    {{ t("portableConfigPage.export.passphrase") }}
                  </Label>
                  <Input
                    id="portable-config-export-passphrase"
                    v-model="exportPassphrase"
                    type="password"
                    autocomplete="new-password"
                    :placeholder="t('portableConfigPage.export.passphrasePlaceholder')"
                    :aria-invalid="Boolean(exportPassphrase && !exportPassphraseValid)"
                    aria-describedby="portable-config-export-passphrase-hint"
                  />
                  <p id="portable-config-export-passphrase-hint" class="mt-1.5 text-xs text-gray-500">
                    {{ t("portableConfigPage.export.passphraseLength") }}
                  </p>
                </div>
                <div>
                  <Label for="portable-config-export-confirm" class="mb-1.5 block text-sm font-medium text-gray-800">
                    {{ t("portableConfigPage.export.confirm") }}
                  </Label>
                  <Input
                    id="portable-config-export-confirm"
                    v-model="exportPassphraseConfirmation"
                    type="password"
                    autocomplete="new-password"
                    :placeholder="t('portableConfigPage.export.confirmPlaceholder')"
                    :aria-invalid="Boolean(exportPassphraseConfirmation && !exportPassphrasesMatch)"
                  />
                </div>
              </div>
              <p v-if="exportFormError" class="text-sm text-red-700" role="alert">
                {{ exportFormError }}
              </p>
              <p v-if="exportFeedback === 'success'" class="flex items-center gap-2 text-sm text-emerald-700" role="status" aria-live="polite">
                <CircleCheck class="h-4 w-4" aria-hidden="true" />
                {{ t("portableConfigPage.export.success") }}
              </p>
              <div v-if="exportSummary" class="grid gap-2 rounded-lg border border-emerald-200 bg-emerald-50/60 p-3 text-sm text-emerald-900 sm:grid-cols-2">
                <p>{{ t("portableConfigPage.export.keys", { count: formatCount(exportSummary.exported_keys) }) }}</p>
                <p>{{ t("portableConfigPage.export.skippedDisabled", { count: formatCount(exportSummary.skipped_disabled_keys) }) }}</p>
                <p>{{ t("portableConfigPage.export.skippedDeleted", { count: formatCount(exportSummary.skipped_deleted_keys) }) }}</p>
                <p>{{ t("portableConfigPage.export.skippedExpired", { count: formatCount(exportSummary.skipped_expired_keys) }) }}</p>
                <p class="sm:col-span-2">{{ t("portableConfigPage.export.skippedInvalidCredential", { count: formatCount(exportSummary.skipped_invalid_credential_keys) }) }}</p>
              </div>
            </CardContent>
            <CardFooter class="border-t border-gray-100 pt-4">
              <Button class="w-full sm:w-auto" :disabled="!canExport" @click="handleExport">
                <Loader2 v-if="store.phase === 'exporting'" class="h-4 w-4 animate-spin" aria-hidden="true" />
                <Download v-else class="h-4 w-4" aria-hidden="true" />
                {{ store.phase === "exporting" ? t("portableConfigPage.export.working") : t("portableConfigPage.export.submit") }}
              </Button>
            </CardFooter>
          </Card>

          <Card>
            <CardHeader>
              <div class="flex items-start gap-3">
                <div class="flex h-9 w-9 shrink-0 items-center justify-center rounded-md border border-gray-200 bg-gray-50 text-gray-700">
                  <Upload class="h-4 w-4" aria-hidden="true" />
                </div>
                <div class="min-w-0">
                  <CardTitle>{{ t("portableConfigPage.import.title") }}</CardTitle>
                  <CardDescription class="mt-2">{{ t("portableConfigPage.import.description") }}</CardDescription>
                </div>
              </div>
            </CardHeader>
            <CardContent class="space-y-4">
              <ol class="grid gap-2 sm:grid-cols-4" :aria-label="t('portableConfigPage.import.stepsLabel')">
                <li v-for="step in steps" :key="step.key" class="flex items-center gap-2 rounded-md border px-3 py-2 text-xs" :class="isStepDone(step.key) ? 'border-emerald-200 bg-emerald-50 text-emerald-800' : 'border-gray-200 bg-gray-50 text-gray-600'">
                  <CircleCheck v-if="isStepDone(step.key)" class="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
                  <span v-else class="h-3.5 w-3.5 shrink-0 rounded-full border border-current" aria-hidden="true" />
                  <span class="font-medium">{{ translateKey(step.label) }}</span>
                </li>
              </ol>

              <div>
                <div class="flex flex-col gap-2 sm:flex-row sm:items-center">
                  <Input
                    id="portable-config-file"
                    class="peer sr-only"
                    type="file"
                    accept=".cyderpc,application/vnd.cyder.portable-config"
                    :disabled="store.isBusy"
                    @change="handleFileChange"
                  />
                  <Label for="portable-config-file" class="inline-flex min-h-10 w-full cursor-pointer touch-manipulation items-center justify-center gap-2 rounded-md border bg-white px-4 py-2.5 text-sm font-medium text-gray-800 shadow-sm transition hover:bg-gray-50 focus-within:ring-2 focus-within:ring-gray-400 peer-focus-visible:border-gray-900 peer-focus-visible:ring-2 peer-focus-visible:ring-gray-400 sm:w-auto">
                    <FileUp class="h-4 w-4" aria-hidden="true" />
                    {{ t("portableConfigPage.import.chooseFile") }}
                  </Label>
                  <span class="text-sm text-gray-600" aria-live="polite">
                    {{ store.file ? t("portableConfigPage.import.selectedFile") : t("portableConfigPage.import.noFile") }}
                  </span>
                </div>
                <p class="mt-2 text-xs leading-5 text-gray-500">
                  {{ t("portableConfigPage.import.chooseFileHint") }}
                </p>
              </div>

              <div>
                <Label for="portable-config-import-passphrase" class="mb-1.5 block text-sm font-medium text-gray-800">
                  {{ t("portableConfigPage.import.passphrase") }}
                </Label>
                <Input
                  id="portable-config-import-passphrase"
                  :model-value="store.passphrase"
                  type="password"
                  autocomplete="off"
                  :placeholder="t('portableConfigPage.import.passphrasePlaceholder')"
                  :disabled="!store.file || store.isBusy"
                  :aria-invalid="Boolean(importPassphraseError)"
                  aria-describedby="portable-config-import-passphrase-hint"
                  @update:model-value="handleImportPassphrase"
                />
                <p id="portable-config-import-passphrase-hint" class="mt-1.5 text-xs text-gray-500">
                  {{ t("portableConfigPage.import.passphraseLength") }}
                </p>
                <p v-if="importPassphraseError" class="mt-1.5 text-sm text-red-700" role="alert">
                  {{ importPassphraseError }}
                </p>
              </div>

              <div>
                <Label for="portable-config-import-confirm" class="mb-1.5 block text-sm font-medium text-gray-800">
                  {{ t("portableConfigPage.import.confirmPassphrase") }}
                </Label>
                <Input
                  id="portable-config-import-confirm"
                  v-model="importPassphraseConfirmation"
                  type="password"
                  autocomplete="off"
                  :placeholder="t('portableConfigPage.import.confirmPassphrasePlaceholder')"
                  :disabled="!store.file || store.isBusy"
                  :aria-invalid="Boolean(importPassphraseConfirmation && !importPassphrasesMatch)"
                />
              </div>

              <div class="flex flex-col gap-2 sm:flex-row sm:flex-wrap">
                <Button
                  variant="outline"
                  class="w-full sm:w-auto"
                  :disabled="!store.file || store.isBusy"
                  @click="handleInspect"
                >
                  <Loader2 v-if="store.phase === 'inspecting'" class="h-4 w-4 animate-spin" aria-hidden="true" />
                  <FileCheck2 v-else class="h-4 w-4" aria-hidden="true" />
                  {{ store.phase === "inspecting" ? t("portableConfigPage.import.inspecting") : t("portableConfigPage.import.inspect") }}
                </Button>
                <Button
                  variant="outline"
                  class="w-full sm:w-auto"
                  :disabled="!canPreview"
                  @click="handlePreview"
                >
                  <Loader2 v-if="store.phase === 'previewing'" class="h-4 w-4 animate-spin" aria-hidden="true" />
                  <ShieldCheck v-else class="h-4 w-4" aria-hidden="true" />
                  {{ store.phase === "previewing" ? t("portableConfigPage.import.previewing") : t("portableConfigPage.import.preview") }}
                </Button>
                <Button variant="ghost" class="w-full sm:w-auto" :disabled="store.isBusy && store.phase === 'applying'" @click="clearImport">
                  {{ t("portableConfigPage.import.cancel") }}
                </Button>
              </div>

              <div v-if="store.preview" class="rounded-lg border border-gray-200 bg-gray-50 p-3 text-xs leading-5 text-gray-600">
                {{ t("portableConfigPage.import.confirmationDescription") }}
              </div>
            </CardContent>
          </Card>
        </section>

        <section v-if="store.inspection" class="grid gap-4 lg:grid-cols-[minmax(0,0.85fr)_minmax(0,1.15fr)]">
          <Card>
            <CardHeader>
              <div class="flex items-start gap-3">
                <TriangleAlert class="mt-0.5 h-5 w-5 shrink-0 text-amber-600" aria-hidden="true" />
                <div class="min-w-0">
                  <CardTitle>{{ t("portableConfigPage.inspect.warningTitle") }}</CardTitle>
                  <CardDescription class="mt-2">{{ t("portableConfigPage.inspect.warningDescription") }}</CardDescription>
                </div>
              </div>
            </CardHeader>
            <CardContent class="space-y-3">
              <Badge variant="outline" class="border-amber-300 bg-amber-50 text-amber-800">
                UNTRUSTED_METADATA
              </Badge>
              <p class="flex items-start gap-2 text-sm leading-6 text-emerald-700">
                <CircleCheck class="mt-1 h-4 w-4 shrink-0" aria-hidden="true" />
                {{ t("portableConfigPage.inspect.verified") }}
              </p>
              <dl class="grid gap-3 text-sm sm:grid-cols-2">
                <div>
                  <dt class="text-xs text-gray-500">{{ t("portableConfigPage.inspect.fileSize") }}</dt>
                  <dd class="mt-1 font-medium text-gray-900">{{ formatBytes(store.inspection.file_size) }}</dd>
                </div>
                <div>
                  <dt class="text-xs text-gray-500">{{ t("portableConfigPage.inspect.ciphertext") }}</dt>
                  <dd class="mt-1 font-medium text-gray-900">{{ formatBytes(store.inspection.ciphertext_len) }}</dd>
                </div>
                <div>
                  <dt class="text-xs text-gray-500">{{ t("portableConfigPage.inspect.modules") }}</dt>
                  <dd class="mt-1 font-medium text-gray-900">{{ formatCount(store.inspection.modules.length) }}</dd>
                </div>
                <div>
                  <dt class="text-xs text-gray-500">{{ t("portableConfigPage.inspect.schema") }}</dt>
                  <dd class="mt-1 font-medium text-gray-900">{{ store.inspection.versions.resource_schema }}</dd>
                </div>
              </dl>
              <p class="text-xs text-gray-500">
                {{ t("portableConfigPage.inspect.exportedAt", { date: formatDate(store.inspection.exported_at) }) }}
              </p>
            </CardContent>
          </Card>

          <Card>
            <CardHeader>
              <CardTitle>{{ t("portableConfigPage.inspect.modules") }}</CardTitle>
              <CardDescription>{{ t("portableConfigPage.scope.includedDescription") }}</CardDescription>
            </CardHeader>
            <CardContent>
              <div v-if="inspectionModules.length" class="divide-y divide-gray-100 rounded-lg border border-gray-200">
                <div v-for="module in inspectionModules" :key="module.label" class="p-4">
                  <div class="flex flex-wrap items-center justify-between gap-2">
                    <h3 class="text-sm font-semibold text-gray-900">{{ module.label }}</h3>
                    <Badge variant="outline" class="border-gray-200 bg-gray-50 text-gray-600">
                      {{ module.schemaVersion }}
                    </Badge>
                  </div>
                  <dl class="mt-3 grid gap-2 sm:grid-cols-2">
                    <div v-for="count in module.counts" :key="count.label" class="flex items-center justify-between gap-3 text-sm">
                      <dt class="text-gray-500">{{ count.label }}</dt>
                      <dd class="font-medium text-gray-900">{{ formatCount(count.value) }}</dd>
                    </div>
                  </dl>
                </div>
              </div>
              <p v-else class="text-sm text-gray-500">{{ t("portableConfigPage.inspect.modules") }}</p>
            </CardContent>
          </Card>
        </section>

        <section v-if="store.preview" class="space-y-4">
          <Card>
            <CardHeader>
              <div class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
                <div>
                  <CardTitle>{{ t("portableConfigPage.preview.title") }}</CardTitle>
                  <CardDescription class="mt-2">{{ t("portableConfigPage.preview.dependencies") }}</CardDescription>
                </div>
                <Badge variant="outline" class="border-emerald-200 bg-emerald-50 text-emerald-800">
                  {{ t("portableConfigPage.preview.ready") }}
                </Badge>
              </div>
            </CardHeader>
            <CardContent class="space-y-4">
              <div class="flex flex-wrap items-center gap-2">
                <Badge variant="outline" class="border-gray-200 bg-gray-50 text-gray-700">
                  {{ translateKey(eligibilityKeys[store.preview.configuration_target_eligibility]) }}
                </Badge>
                <span class="text-sm text-gray-600">{{ t("portableConfigPage.preview.target") }}</span>
              </div>
              <div>
                <h3 class="text-sm font-semibold text-gray-900">{{ t("portableConfigPage.preview.modulesTitle") }}</h3>
                <dl class="mt-3 grid gap-2 sm:grid-cols-2 lg:grid-cols-4">
                  <div v-for="count in previewCounts" :key="count.label" class="rounded-lg border border-gray-100 bg-gray-50 px-3 py-2.5">
                    <dt class="text-xs leading-5 text-gray-500">{{ count.label }}</dt>
                    <dd class="mt-1 text-base font-semibold text-gray-900">{{ formatCount(count.value) }}</dd>
                  </div>
                </dl>
              </div>
            </CardContent>
          </Card>

          <Card>
            <CardHeader>
              <CardTitle>{{ t("portableConfigPage.preview.detailsTitle") }}</CardTitle>
              <CardDescription>{{ t("portableConfigPage.preview.detailsDescription") }}</CardDescription>
            </CardHeader>
            <CardContent class="space-y-5">
              <div v-if="store.preview.details.providers.length">
                <h3 class="text-sm font-semibold text-gray-900">{{ t("portableConfigPage.preview.providersTitle") }}</h3>
                <div class="mt-3 space-y-3">
                  <div v-for="provider in store.preview.details.providers" :key="provider.provider_key" class="rounded-lg border border-gray-200 p-3">
                    <div class="flex flex-wrap items-center gap-2">
                      <span class="font-medium text-gray-900">{{ provider.name }}</span>
                      <span class="text-xs text-gray-500">{{ provider.provider_key }}</span>
                      <Badge variant="outline" class="border-gray-200 bg-gray-50 text-gray-700">
                        {{ provider.is_enabled ? t("portableConfigPage.preview.enabled") : t("portableConfigPage.preview.disabled") }}
                      </Badge>
                      <span class="text-xs text-gray-500">{{ provider.credential_selection_mode }}</span>
                    </div>
                    <div class="mt-3 grid gap-3 lg:grid-cols-2">
                      <div>
                        <p class="text-xs font-medium uppercase tracking-wide text-gray-500">{{ t("portableConfigPage.preview.sourcesTitle") }}</p>
                        <div class="mt-2 space-y-2">
                          <div v-for="(source, sourceIndex) in provider.sources" :key="sourceIndex" class="rounded-md bg-gray-50 px-3 py-2 text-xs text-gray-600">
                            <div class="flex flex-wrap items-center gap-2">
                              <span class="font-medium text-gray-900">{{ source.profile_type }}</span>
                              <span>{{ source.is_enabled ? t("portableConfigPage.preview.enabled") : t("portableConfigPage.preview.disabled") }}</span>
                              <span v-if="source.is_default">{{ t("portableConfigPage.preview.default") }}</span>
                            </div>
                            <p class="mt-1">
                              {{ t("portableConfigPage.preview.sourceDependencies", {
                                physical: formatCount(source.physical_model_dependencies),
                                patches: formatCount(source.patch_variant_dependencies),
                              }) }}
                            </p>
                          </div>
                        </div>
                      </div>
                      <div>
                        <p class="text-xs font-medium uppercase tracking-wide text-gray-500">{{ t("portableConfigPage.preview.credentialsTitle") }}</p>
                        <div class="mt-2 space-y-2">
                          <div v-for="(credential, credentialIndex) in provider.credentials" :key="credentialIndex" class="rounded-md bg-gray-50 px-3 py-2 text-xs text-gray-600">
                            <div class="flex flex-wrap items-center gap-2">
                              <span class="font-medium text-gray-900">{{ credential.description || t("common.notAvailable") }}</span>
                              <span>{{ credential.is_enabled ? t("portableConfigPage.preview.enabled") : t("portableConfigPage.preview.disabled") }}</span>
                            </div>
                            <code class="mt-1 block break-all text-gray-700">{{ credential.key_prefix }}***{{ credential.key_last4 }}</code>
                          </div>
                        </div>
                      </div>
                    </div>
                  </div>
                </div>
              </div>

              <div v-if="store.preview.details.physical_models.length">
                <h3 class="text-sm font-semibold text-gray-900">{{ t("portableConfigPage.preview.modelsTitle") }}</h3>
                <div class="mt-3 grid gap-2 sm:grid-cols-2">
                  <div v-for="model in store.preview.details.physical_models" :key="model.public_name" class="rounded-lg border border-gray-100 bg-gray-50 px-3 py-2.5">
                    <div class="flex flex-wrap items-center gap-2">
                      <span class="font-medium text-gray-900">{{ model.public_name }}</span>
                      <Badge variant="outline" class="border-gray-200 bg-white text-gray-700">{{ model.is_enabled ? t("portableConfigPage.preview.enabled") : t("portableConfigPage.preview.disabled") }}</Badge>
                    </div>
                    <p class="mt-1 text-xs text-gray-500">
                      {{ model.provider_key }} · {{ model.model_kind }} · {{ model.billing_mode }}
                    </p>
                    <p class="mt-1 text-xs text-gray-500">
                      {{ t("portableConfigPage.preview.modelDependencies", {
                        selections: formatCount(model.source_binding_count),
                        defaults: formatCount(model.default_source_binding_count),
                      }) }}
                    </p>
                  </div>
                </div>
              </div>

              <div v-if="store.preview.details.logical_models.length">
                <h3 class="text-sm font-semibold text-gray-900">{{ t("portableConfigPage.preview.logicalModelsTitle") }}</h3>
                <div class="mt-3 grid gap-2 sm:grid-cols-2">
                  <div v-for="model in store.preview.details.logical_models" :key="model.public_name" class="rounded-lg border border-gray-100 bg-gray-50 px-3 py-2.5">
                    <div class="flex flex-wrap items-center gap-2">
                      <span class="font-medium text-gray-900">{{ model.public_name }}</span>
                      <Badge variant="outline" class="border-gray-200 bg-white text-gray-700">{{ model.is_enabled ? t("portableConfigPage.preview.enabled") : t("portableConfigPage.preview.disabled") }}</Badge>
                    </div>
                    <p class="mt-1 text-xs text-gray-500">{{ t("portableConfigPage.preview.targetModel", { target: model.target_model_public_name }) }}</p>
                  </div>
                </div>
              </div>

              <div v-if="store.preview.details.patch_variants.length">
                <h3 class="text-sm font-semibold text-gray-900">{{ t("portableConfigPage.preview.patchTitle") }}</h3>
                <div class="mt-3 grid gap-2 sm:grid-cols-2">
                  <div v-for="(variant, variantIndex) in store.preview.details.patch_variants" :key="variantIndex" class="rounded-lg border border-gray-100 bg-gray-50 px-3 py-2.5">
                    <div class="flex flex-wrap items-center gap-2">
                      <span class="font-medium text-gray-900">{{ variant.suffix || t("common.notAvailable") }}</span>
                      <Badge variant="outline" class="border-gray-200 bg-white text-gray-700">{{ variant.is_enabled ? t("portableConfigPage.preview.enabled") : t("portableConfigPage.preview.disabled") }}</Badge>
                    </div>
                    <p class="mt-1 text-xs text-gray-500">
                      {{ variant.source_profile_type }} · {{ variant.model_public_name || t("common.notAvailable") }} · {{ t("portableConfigPage.preview.ruleCount", { count: formatCount(variant.rule_count) }) }}
                    </p>
                  </div>
                </div>
              </div>

              <div v-if="store.preview.details.rate_cards.length || store.preview.details.model_rate_card_bindings.length">
                <h3 class="text-sm font-semibold text-gray-900">{{ t("portableConfigPage.preview.costTitle") }}</h3>
                <div class="mt-3 grid gap-2 lg:grid-cols-2">
                  <div v-for="card in store.preview.details.rate_cards" :key="card.name_key" class="rounded-lg border border-gray-100 bg-gray-50 px-3 py-2.5">
                    <div class="flex flex-wrap items-center gap-2">
                      <span class="font-medium text-gray-900">{{ card.name }}</span>
                      <Badge variant="outline" class="border-gray-200 bg-white text-gray-700">{{ card.archived ? "ARCHIVED" : "ACTIVE" }}</Badge>
                      <span class="text-xs text-gray-500">{{ card.currency_code }}</span>
                    </div>
                    <p class="mt-1 text-xs text-gray-500">
                      {{ t("portableConfigPage.preview.versionCount", { count: formatCount(card.versions.length) }) }}
                    </p>
                    <div v-for="version in card.versions" :key="version.version_no" class="mt-2 flex flex-wrap gap-x-3 gap-y-1 text-xs text-gray-500">
                      <span>v{{ version.version_no }} · {{ formatDate(version.effective_from) }}</span>
                      <span>{{ t("portableConfigPage.preview.rateParts", {
                        bands: formatCount(version.price_band_count),
                        items: formatCount(version.price_item_count),
                        windows: formatCount(version.time_window_count),
                      }) }}</span>
                    </div>
                  </div>
                  <div v-if="store.preview.details.model_rate_card_bindings.length" class="rounded-lg border border-gray-100 bg-gray-50 px-3 py-2.5">
                    <p class="text-xs font-medium uppercase tracking-wide text-gray-500">{{ t("portableConfigPage.preview.bindingsTitle") }}</p>
                    <div class="mt-2 space-y-1 text-xs text-gray-600">
                      <p v-for="binding in store.preview.details.model_rate_card_bindings" :key="binding.model_public_name + binding.rate_card_name">
                        {{ binding.model_public_name }} → {{ binding.rate_card_name }}
                      </p>
                    </div>
                  </div>
                </div>
              </div>

              <div v-if="store.preview.details.pricing_adjustments.length">
                <h3 class="text-sm font-semibold text-gray-900">{{ t("portableConfigPage.preview.pricingAdjustmentsTitle") }}</h3>
                <div class="mt-3 grid gap-2 sm:grid-cols-2">
                  <div v-for="adjustment in store.preview.details.pricing_adjustments" :key="adjustment.name + adjustment.target" class="rounded-lg border border-gray-100 bg-gray-50 px-3 py-2.5">
                    <div class="flex flex-wrap items-center gap-2">
                      <span class="font-medium text-gray-900">{{ adjustment.name }}</span>
                      <Badge variant="outline" class="border-gray-200 bg-white text-gray-700">{{ adjustment.status }}</Badge>
                    </div>
                    <p class="mt-1 text-xs text-gray-500">{{ adjustment.target }} · {{ adjustment.factor_ppm }} ppm</p>
                  </div>
                </div>
              </div>

              <div v-if="store.preview.details.downstream_api_keys.length">
                <h3 class="text-sm font-semibold text-gray-900">{{ t("portableConfigPage.preview.downstreamKeysTitle") }}</h3>
                <div class="mt-3 grid gap-2 sm:grid-cols-2">
                  <div v-for="key in store.preview.details.downstream_api_keys" :key="key.name" class="rounded-lg border border-gray-100 bg-gray-50 px-3 py-2.5">
                    <div class="flex flex-wrap items-center gap-2">
                      <span class="font-medium text-gray-900">{{ key.name }}</span>
                      <span class="text-xs text-gray-500">{{ key.account_currency }}</span>
                    </div>
                    <p class="mt-1 break-all font-mono text-xs text-gray-600">{{ key.credential_mask }}</p>
                    <p class="mt-1 text-xs text-gray-500">{{ key.credential_capability }} · {{ formatDate(key.expires_at) }}</p>
                  </div>
                </div>
              </div>
            </CardContent>
          </Card>

          <div class="grid gap-4 lg:grid-cols-2">
            <Card>
              <CardHeader>
                <CardTitle>{{ t("portableConfigPage.preview.keysTitle") }}</CardTitle>
                <CardDescription>{{ t("portableConfigPage.scope.keyRuleDescription") }}</CardDescription>
              </CardHeader>
              <CardContent>
                <dl class="grid gap-3 sm:grid-cols-2">
                  <div class="rounded-lg border border-emerald-200 bg-emerald-50/60 p-3">
                  <dt class="text-xs text-emerald-800">{{ t("portableConfigPage.preview.willImportLabel") }}</dt>
                    <dd class="mt-1 text-lg font-semibold text-emerald-900">{{ formatCount(store.preview.key_plan.will_import) }}</dd>
                  </div>
                  <div class="rounded-lg border border-gray-200 bg-gray-50 p-3">
                    <dt class="text-xs text-gray-600">{{ t("portableConfigPage.preview.skippedExistingLabel") }}</dt>
                    <dd class="mt-1 text-lg font-semibold text-gray-900">{{ formatCount(store.preview.key_plan.skipped_existing) }}</dd>
                  </div>
                  <div class="rounded-lg border border-gray-200 bg-gray-50 p-3">
                    <dt class="text-xs text-gray-600">{{ t("portableConfigPage.preview.skippedExpiredLabel") }}</dt>
                    <dd class="mt-1 text-lg font-semibold text-gray-900">{{ formatCount(store.preview.key_plan.skipped_expired) }}</dd>
                  </div>
                  <div class="rounded-lg border border-gray-200 bg-gray-50 p-3">
                    <dt class="text-xs text-gray-600">{{ t("portableConfigPage.preview.plaintextLabel") }}</dt>
                    <dd class="mt-1 text-lg font-semibold text-gray-900">{{ formatCount(store.preview.key_plan.plaintext_credentials) }}</dd>
                  </div>
                  <div class="rounded-lg border border-gray-200 bg-gray-50 p-3 sm:col-span-2">
                    <dt class="text-xs text-gray-600">{{ t("portableConfigPage.preview.verifierOnlyLabel") }}</dt>
                    <dd class="mt-1 text-lg font-semibold text-gray-900">{{ formatCount(store.preview.key_plan.verifier_only_credentials) }}</dd>
                  </div>
                </dl>
              </CardContent>
            </Card>

            <Card>
              <CardHeader>
                <CardTitle>{{ t("portableConfigPage.preview.resetTitle") }}</CardTitle>
                <CardDescription>{{ t("portableConfigPage.scope.resetRule") }}</CardDescription>
              </CardHeader>
              <CardContent>
                <ul class="space-y-3 text-sm leading-6 text-gray-700">
                  <li class="flex items-start gap-2">
                    <ShieldCheck class="mt-1 h-4 w-4 shrink-0 text-blue-600" aria-hidden="true" />
                    <span>{{ t("portableConfigPage.preview.resetGovernance") }}</span>
                  </li>
                  <li class="flex items-start gap-2">
                    <ShieldCheck class="mt-1 h-4 w-4 shrink-0 text-blue-600" aria-hidden="true" />
                    <span>{{ t("portableConfigPage.preview.zeroCredit") }}</span>
                  </li>
                  <li class="flex items-start gap-2">
                    <ShieldCheck class="mt-1 h-4 w-4 shrink-0 text-blue-600" aria-hidden="true" />
                    <span>{{ t("portableConfigPage.preview.noReveal") }}</span>
                  </li>
                </ul>
              </CardContent>
            </Card>
          </div>

          <Card>
            <CardHeader>
              <CardTitle>{{ t("portableConfigPage.preview.dispositionsTitle") }}</CardTitle>
              <CardDescription>{{ t("portableConfigPage.compatibility.dispositionDescription") }}</CardDescription>
            </CardHeader>
            <CardContent>
              <div v-if="store.preview.dispositions.length" class="space-y-2">
                <div v-for="disposition in store.preview.dispositions" :key="`${disposition.field_category}-${disposition.disposition}`" class="flex flex-col gap-2 rounded-lg border border-gray-200 bg-gray-50 px-3 py-3 sm:flex-row sm:items-center sm:justify-between">
                  <div class="min-w-0">
                    <p class="text-sm font-medium text-gray-900">{{ compatibilityFieldLabel(disposition.field_category) }}</p>
                    <p class="mt-1 text-xs text-gray-500">{{ t("portableConfigPage.compatibility.dispositionDescription") }}</p>
                  </div>
                  <Badge variant="outline" class="shrink-0 border-gray-300 bg-white text-gray-700">
                    {{ compatibilityKindLabel(disposition.disposition) }}
                  </Badge>
                </div>
              </div>
              <p v-else class="text-sm text-gray-500">{{ t("portableConfigPage.preview.none") }}</p>
            </CardContent>
          </Card>

          <Card>
            <CardContent class="flex flex-col gap-4 px-6 py-5 sm:flex-row sm:items-start">
              <Checkbox
                id="portable-config-apply-confirmation"
                :model-value="store.applyAcknowledged"
                :disabled="store.isBusy"
                class="mt-1"
                @update:model-value="handleApplyAcknowledgement"
              />
              <div class="min-w-0 flex-1">
                <Label for="portable-config-apply-confirmation" class="cursor-pointer text-sm font-medium leading-6 text-gray-900">
                  {{ t("portableConfigPage.import.confirmation") }}
                </Label>
                <p class="mt-1 text-xs leading-5 text-gray-500">
                  {{ t("portableConfigPage.import.confirmationDescription") }}
                </p>
                <Button
                  class="mt-4 w-full sm:w-auto"
                  :disabled="!store.canApply"
                  @click="handleApply"
                >
                  <Loader2 v-if="store.phase === 'applying'" class="h-4 w-4 animate-spin" aria-hidden="true" />
                  <ShieldCheck v-else class="h-4 w-4" aria-hidden="true" />
                  {{ store.phase === "applying" ? t("portableConfigPage.import.applying") : t("portableConfigPage.import.apply") }}
                </Button>
              </div>
            </CardContent>
          </Card>
        </section>
      </template>

      <section v-if="receipt" class="rounded-xl border border-gray-200 bg-white">
        <div class="border-b border-gray-100 px-4 py-4 sm:px-6">
          <div class="flex flex-col gap-2 sm:flex-row sm:items-start sm:justify-between">
            <div>
              <h2 class="text-base font-semibold text-gray-900">{{ t("portableConfigPage.receipt.title") }}</h2>
              <p class="mt-1 text-sm text-gray-500">
                {{ t("portableConfigPage.receipt.appliedAt", { date: formatDate(receipt.applied_at) }) }}
              </p>
            </div>
            <Badge v-if="receiptOutcome" variant="outline" class="border-gray-200 bg-gray-50 text-gray-700">
              {{ t("portableConfigPage.receipt.outcome", { outcome: receiptOutcome }) }}
            </Badge>
          </div>
        </div>
        <div class="space-y-4 px-4 py-4 sm:px-6">
          <div>
            <h3 class="text-sm font-medium text-gray-900">{{ t("portableConfigPage.receipt.resourcesTitle") }}</h3>
            <dl class="mt-3 grid gap-2 sm:grid-cols-2 lg:grid-cols-4">
              <div v-for="count in receiptCounts" :key="count.label" class="rounded-lg border border-gray-100 bg-gray-50 px-3 py-2.5">
                <dt class="text-xs leading-5 text-gray-500">{{ count.label }}</dt>
                <dd class="mt-1 text-base font-semibold text-gray-900">{{ formatCount(count.value) }}</dd>
              </div>
            </dl>
          </div>
          <div class="grid gap-2 text-sm text-gray-600 sm:grid-cols-3">
            <p>{{ t("portableConfigPage.receipt.inserted", { count: formatCount(receipt.inserted.api_keys) }) }}</p>
            <p>{{ t("portableConfigPage.receipt.skippedExisting", { count: formatCount(receipt.inserted.skipped_existing) }) }}</p>
            <p>{{ t("portableConfigPage.receipt.skippedExpired", { count: formatCount(receipt.inserted.skipped_expired) }) }}</p>
          </div>
        </div>
      </section>
    </div>
  </div>
</template>
