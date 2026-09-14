<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import { Download, FileUp, Loader2, ShieldCheck, TriangleAlert } from "lucide-vue-next";

import { Accordion, AccordionContent, AccordionItem, AccordionTrigger } from "@/components/ui/accordion";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { PORTABLE_CONFIG_ERROR_CODES } from "@/services/portableConfig";
import { savePortableConfigPackage } from "@/services/portableConfigDownload";
import type {
  PortableConfigActivationState,
  PortableConfigCompatibilityKind,
  PortableConfigExportDownload,
} from "@/services/types/portableConfig";
import { usePortableConfigStore } from "@/store/portableConfigStore";
import { formatTimestamp } from "@/utils/datetime";

type ImportStep = "inspect" | "review";

const { t, locale } = useI18n();
const store = usePortableConfigStore();
const exportOpen = ref(false);
const importOpen = ref(false);
const importStep = ref<ImportStep>("inspect");
const exportPassphrase = ref("");
const exportConfirmation = ref("");
const importConfirmation = ref("");
const statusLoading = ref(false);
const fileInput = ref<{ $el?: HTMLInputElement } | null>(null);
const exportSummary = ref<Pick<
  PortableConfigExportDownload,
  | "exported_keys"
  | "skipped_disabled_keys"
  | "skipped_deleted_keys"
  | "skipped_expired_keys"
  | "skipped_invalid_credential_keys"
> | null>(null);
let viewSequence = 0;

const normalize = (value: string) => value.normalize("NFC");
const validPassphrase = (value: string) => {
  const length = Array.from(normalize(value)).length;
  return length >= 15 && length <= 128;
};
const canExport = computed(() =>
  validPassphrase(exportPassphrase.value) &&
  normalize(exportPassphrase.value) === normalize(exportConfirmation.value) &&
  !store.isBusy && !store.restartRequired,
);
const canPreview = computed(() =>
  store.canPreview && validPassphrase(store.passphrase) &&
  normalize(store.passphrase) === normalize(importConfirmation.value),
);

const errorKeys: Record<number, string> = {
  [PORTABLE_CONFIG_ERROR_CODES.PACKAGE_TOO_LARGE]: "portableConfigPage.errors.packageTooLarge",
  [PORTABLE_CONFIG_ERROR_CODES.INVALID_MAGIC]: "portableConfigPage.errors.invalidMagic",
  [PORTABLE_CONFIG_ERROR_CODES.INVALID_METADATA]: "portableConfigPage.errors.invalidMetadata",
  [PORTABLE_CONFIG_ERROR_CODES.UNSUPPORTED_VERSION]: "portableConfigPage.errors.unsupportedVersion",
  [PORTABLE_CONFIG_ERROR_CODES.UNSUPPORTED_CRYPTO]: "portableConfigPage.errors.unsupportedCrypto",
  [PORTABLE_CONFIG_ERROR_CODES.INVALID_LENGTH]: "portableConfigPage.errors.invalidLength",
  [PORTABLE_CONFIG_ERROR_CODES.DIGEST_MISMATCH]: "portableConfigPage.errors.digestMismatch",
  [PORTABLE_CONFIG_ERROR_CODES.CRYPTO_BUSY]: "portableConfigPage.errors.cryptoBusy",
  [PORTABLE_CONFIG_ERROR_CODES.NOTHING_TO_EXPORT]: "portableConfigPage.errors.nothingToExport",
  [PORTABLE_CONFIG_ERROR_CODES.AUTHENTICATION_FAILED]: "portableConfigPage.errors.authenticationFailed",
  [PORTABLE_CONFIG_ERROR_CODES.MANIFEST_INVALID]: "portableConfigPage.errors.manifestInvalid",
  [PORTABLE_CONFIG_ERROR_CODES.DEPENDENCY_INVALID]: "portableConfigPage.errors.dependencyInvalid",
  [PORTABLE_CONFIG_ERROR_CODES.DOMAIN_INVALID]: "portableConfigPage.errors.domainInvalid",
  [PORTABLE_CONFIG_ERROR_CODES.TARGET_NOT_EMPTY]: "portableConfigPage.errors.targetNotEmpty",
  [PORTABLE_CONFIG_ERROR_CODES.PREVIEW_MISMATCH]: "portableConfigPage.errors.previewMismatch",
  [PORTABLE_CONFIG_ERROR_CODES.TARGET_CHANGED]: "portableConfigPage.errors.targetChanged",
  [PORTABLE_CONFIG_ERROR_CODES.APPLY_CONFLICT]: "portableConfigPage.errors.applyConflict",
  [PORTABLE_CONFIG_ERROR_CODES.OPERATION_UNAVAILABLE]: "portableConfigPage.errors.operationUnavailable",
  [PORTABLE_CONFIG_ERROR_CODES.RESTART_REQUIRED]: "portableConfigPage.errors.restartRequired",
  [PORTABLE_CONFIG_ERROR_CODES.SECRET_UNAVAILABLE]: "portableConfigPage.errors.secretUnavailable",
  [PORTABLE_CONFIG_ERROR_CODES.INVALID_REQUEST]: "portableConfigPage.errors.invalidRequest",
  [PORTABLE_CONFIG_ERROR_CODES.SEMANTIC_UNSUPPORTED]: "portableConfigPage.errors.semanticUnsupported",
};
const errorMessage = computed(() => {
  const error = store.lastError;
  if (!error) return "";
  return t(error.code === null ? "portableConfigPage.errors.unknown" :
    errorKeys[error.code] ?? "portableConfigPage.errors.unknown");
});

const activationKeys: Record<PortableConfigActivationState, string> = {
  NO_IMPORT: "portableConfigPage.status.activation.NO_IMPORT",
  ACTIVE: "portableConfigPage.status.activation.ACTIVE",
  RESTART_REQUIRED: "portableConfigPage.status.activation.RESTART_REQUIRED",
};
const compatibilityKindKeys: Record<PortableConfigCompatibilityKind, string> = {
  PRESERVED: "portableConfigPage.compatibility.PRESERVED",
  MAPPED: "portableConfigPage.compatibility.MAPPED",
  RESET_WITH_WARNING: "portableConfigPage.compatibility.RESET_WITH_WARNING",
  BLOCKED: "portableConfigPage.compatibility.BLOCKED",
};
const compatibilityFieldKeys: Record<string, string> = {
  provider_connectivity: "portableConfigPage.compatibility.provider_connectivity",
  physical_model: "portableConfigPage.compatibility.physical_model",
  logical_model: "portableConfigPage.compatibility.logical_model",
  request_patch: "portableConfigPage.compatibility.request_patch",
  cost_configuration: "portableConfigPage.compatibility.cost_configuration",
  "downstream_api_key.credential": "portableConfigPage.compatibility.downstream_api_key.credential",
  "downstream_api_key.governance": "portableConfigPage.compatibility.downstream_api_key.governance",
  database_identity: "portableConfigPage.compatibility.database_identity",
};

const statusLabel = computed(() => t(activationKeys[store.status?.activation_state ?? "NO_IMPORT"]));
const eligibilityLabel = computed(() => {
  const eligibility = store.status?.configuration_target_eligibility;
  return eligibility ? t(`portableConfigPage.status.eligibility.${eligibility}`) : "";
});
const receipt = computed(() => store.lastApply?.last_import ?? store.status?.last_import ?? null);
const exportSummaryItems = computed(() => {
  const summary = exportSummary.value;
  if (!summary) return [];
  return [
    ["portableConfigPage.export.keys", summary.exported_keys],
    ["portableConfigPage.export.skippedDisabled", summary.skipped_disabled_keys],
    ["portableConfigPage.export.skippedDeleted", summary.skipped_deleted_keys],
    ["portableConfigPage.export.skippedExpired", summary.skipped_expired_keys],
    ["portableConfigPage.export.skippedInvalidCredential", summary.skipped_invalid_credential_keys],
  ].filter((item): item is [string, number] => item[1] !== null);
});

const previewModules = computed(() => {
  const modules = store.preview?.modules;
  if (!modules) return [];
  return [
    { key: "PROVIDER_CONNECTIVITY", primary: modules.providers, secondary: [
      ["portableConfigPage.counts.sources", modules.sources],
      ["portableConfigPage.counts.provider_credentials", modules.provider_credentials],
    ] },
    { key: "PHYSICAL_MODEL", primary: modules.physical_models, secondary: [
      ["portableConfigPage.counts.source_bindings", modules.source_bindings],
    ] },
    { key: "LOGICAL_MODEL", primary: modules.logical_models, secondary: [] },
    { key: "REQUEST_PATCH", primary: modules.patch_variants, secondary: [
      ["portableConfigPage.counts.patch_rules", modules.patch_rules],
    ] },
    { key: "COST_CONFIGURATION", primary: modules.rate_cards, secondary: [
      ["portableConfigPage.counts.rate_versions", modules.rate_versions],
      ["portableConfigPage.counts.model_rate_card_bindings", modules.model_rate_card_bindings],
      ["portableConfigPage.counts.pricing_adjustments", modules.pricing_adjustments],
    ] },
    { key: "DOWNSTREAM_API_KEY", primary: modules.api_keys, secondary: [] },
  ];
});
const dependencySummary = computed(() => {
  const details = store.preview?.details;
  if (!details) return [];
  return [
    ["portableConfigPage.counts.source_bindings", details.physical_models.reduce((sum, item) => sum + item.source_binding_count, 0)],
    ["portableConfigPage.counts.logical_models", details.logical_models.length],
    ["portableConfigPage.counts.patch_rules", details.patch_variants.reduce((sum, item) => sum + item.rule_count, 0)],
    ["portableConfigPage.counts.model_rate_card_bindings", details.model_rate_card_bindings.length],
  ];
});
const targetDetails = computed(() => {
  const details = store.lastError?.details;
  if (!details) return [];
  return [
    ["portableConfigPage.target.providerConnectivity", details.provider_connectivity],
    ["portableConfigPage.target.physicalModel", details.physical_model],
    ["portableConfigPage.target.logicalModel", details.logical_model],
    ["portableConfigPage.target.requestPatch", details.request_patch],
    ["portableConfigPage.target.costConfiguration", details.cost_configuration],
  ];
});
const busyLabel = computed(() => {
  if (store.phase === "inspecting") return t("portableConfigPage.import.inspecting");
  if (store.phase === "previewing") return t("portableConfigPage.import.previewing");
  if (store.phase === "applying") return t("portableConfigPage.import.applying");
  if (store.phase === "exporting") return t("portableConfigPage.export.working");
  return "";
});

function formatCount(value: number): string {
  return new Intl.NumberFormat(locale.value).format(value);
}
function resetFileInput() {
  const element = fileInput.value?.$el;
  if (element) element.value = "";
}
function clearExport() {
  viewSequence += 1;
  store.cancel();
  exportPassphrase.value = "";
  exportConfirmation.value = "";
}
function clearImport() {
  viewSequence += 1;
  store.cancel();
  importStep.value = "inspect";
  importConfirmation.value = "";
  resetFileInput();
}
function clearSensitiveState() {
  viewSequence += 1;
  store.resetForAuthChange();
  exportPassphrase.value = "";
  exportConfirmation.value = "";
  importConfirmation.value = "";
  exportSummary.value = null;
  resetFileInput();
}
function chooseFile() {
  fileInput.value?.$el?.click();
}
function onFileSelected(event: Event) {
  const input = event.currentTarget as HTMLInputElement;
  const file = input.files?.item(0) ?? null;
  if (!file) return;
  viewSequence += 1;
  store.setFile(file);
  importConfirmation.value = "";
  importStep.value = "inspect";
  importOpen.value = true;
}
function onImportPassphrase(value: string | number) {
  store.setPassphrase(String(value));
  importConfirmation.value = "";
}
function onConfirmationChange(value: string | number) {
  importConfirmation.value = String(value);
  store.setApplyAcknowledged(false);
}
function onAcknowledgement(value: boolean | "indeterminate") {
  store.setApplyAcknowledged(value === true);
}
function onExportOpenChange(open: boolean) {
  exportOpen.value = open;
  if (!open) clearExport();
}
function onImportOpenChange(open: boolean) {
  importOpen.value = open;
  if (!open) clearImport();
}

async function loadStatus() {
  if (statusLoading.value) return;
  statusLoading.value = true;
  try {
    await store.loadStatus();
  } catch {
    // The store retains only the bounded Manager error projection.
  } finally {
    statusLoading.value = false;
  }
}
async function exportPackage() {
  if (!canExport.value) return;
  const sequence = viewSequence;
  try {
    const download = await store.exportConfig(normalize(exportPassphrase.value));
    if (sequence !== viewSequence || !exportOpen.value) return;
    savePortableConfigPackage(download);
    exportSummary.value = {
      exported_keys: download.exported_keys,
      skipped_disabled_keys: download.skipped_disabled_keys,
      skipped_deleted_keys: download.skipped_deleted_keys,
      skipped_expired_keys: download.skipped_expired_keys,
      skipped_invalid_credential_keys: download.skipped_invalid_credential_keys,
    };
    exportOpen.value = false;
    clearExport();
  } catch {
    exportPassphrase.value = "";
    exportConfirmation.value = "";
    await nextTick();
    if (sequence === viewSequence && exportOpen.value) {
      document.getElementById("portable-config-export-passphrase")?.focus();
    }
  }
}
async function inspectPackage() {
  const sequence = viewSequence;
  try {
    await store.inspectFile();
    if (sequence === viewSequence && importOpen.value) importStep.value = "review";
  } catch {
    // The safe localized error is rendered in the dialog.
    await nextTick();
    if (sequence === viewSequence && importOpen.value) {
      document.getElementById("portable-config-import-passphrase")?.focus();
    }
  }
}
async function previewPackage() {
  if (!canPreview.value) return;
  const sequence = viewSequence;
  try {
    await store.previewImport();
    if (sequence !== viewSequence || !importOpen.value) return;
    // Apply confirmation deliberately remains false for every fresh Preview.
  } catch {
    // The safe localized error is rendered in the dialog.
  }
}
async function applyPackage() {
  const sequence = viewSequence;
  try {
    await store.applyImport();
    if (sequence !== viewSequence || !importOpen.value) return;
    importOpen.value = false;
    clearImport();
  } catch {
    // Stale/mismatched plans are cleared by the store and must be Previewed again.
    await nextTick();
    if (sequence === viewSequence && importOpen.value) {
      document.getElementById("portable-config-preview")?.focus();
    }
  }
}

onMounted(() => void loadStatus());
onBeforeUnmount(clearSensitiveState);
</script>

<template>
  <section id="portable-config" class="flex scroll-mt-6 flex-col gap-4" data-testid="portable-config-settings">
    <div class="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
      <div>
        <h2 class="text-base font-semibold text-foreground">{{ t("settingsPage.portable.title") }}</h2>
        <p class="mt-1 text-sm text-muted-foreground">{{ t("portableConfigPage.notBackup") }}</p>
      </div>
      <div class="flex flex-col gap-2 sm:flex-row">
        <Button variant="outline" :disabled="store.restartRequired" @click="exportOpen = true">
          <Download class="h-4 w-4" />{{ t("settingsPage.portable.export") }}
        </Button>
        <Button :disabled="store.restartRequired" @click="chooseFile">
          <FileUp class="h-4 w-4" />{{ t("settingsPage.portable.import") }}
        </Button>
        <Input id="portable-config-file" ref="fileInput" class="hidden" type="file"
          accept=".cyderpc,application/vnd.cyder.portable-config" @change="onFileSelected" />
      </div>
    </div>

    <div class="border-y border-border py-4" aria-live="polite">
      <div v-if="statusLoading && !store.status" class="flex items-center gap-2 text-sm text-muted-foreground" role="status">
        <Loader2 class="h-4 w-4 animate-spin" />{{ t("portableConfigPage.status.loading") }}
      </div>
      <div v-else-if="!store.status" class="flex flex-col gap-2 sm:flex-row sm:items-center sm:justify-between">
        <p class="text-sm text-muted-foreground">{{ t("portableConfigPage.status.unavailable") }}</p>
        <Button variant="outline" size="sm" @click="loadStatus">{{ t("common.retry") }}</Button>
      </div>
      <div v-else class="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
        <div class="flex flex-wrap items-center gap-2">
          <Badge variant="secondary">{{ statusLabel }}</Badge>
          <Badge variant="outline">{{ eligibilityLabel }}</Badge>
        </div>
        <p class="text-xs text-muted-foreground">
          {{ receipt ? t("portableConfigPage.status.lastImportAt", { date: formatTimestamp(receipt.applied_at, locale) }) : t("portableConfigPage.status.noImport") }}
        </p>
      </div>
    </div>

    <div v-if="store.restartRequired" class="flex items-start gap-3 border-b border-amber-200 pb-4 text-amber-900" role="status" data-testid="portable-restart-required">
      <TriangleAlert class="mt-0.5 h-5 w-5 shrink-0" />
      <div>
        <p class="text-sm font-semibold">{{ t("portableConfigPage.restart.title") }}</p>
        <p class="mt-1 text-sm leading-6">{{ t("portableConfigPage.restart.nextStep") }}</p>
        <p class="mt-1 text-xs">{{ t("portableConfigPage.restart.noAction") }}</p>
        <div v-if="receipt" class="mt-3 flex flex-wrap gap-x-4 gap-y-1 text-xs">
          <span>{{ t("portableConfigPage.receipt.inserted", { count: formatCount(receipt.inserted.api_keys) }) }}</span>
          <span>{{ t("portableConfigPage.receipt.skippedExisting", { count: formatCount(receipt.inserted.skipped_existing) }) }}</span>
          <span>{{ t("portableConfigPage.receipt.skippedExpired", { count: formatCount(receipt.inserted.skipped_expired) }) }}</span>
        </div>
      </div>
    </div>

    <div v-if="exportSummary" class="border-b border-border pb-4 text-sm" role="status" data-testid="portable-export-summary">
      <p class="font-medium">{{ t("portableConfigPage.export.success") }}</p>
      <div class="mt-2 flex flex-wrap gap-x-4 gap-y-1 text-xs text-muted-foreground">
        <span v-for="item in exportSummaryItems" :key="item[0]">{{ t(item[0], { count: formatCount(item[1]) }) }}</span>
      </div>
    </div>

    <Dialog :open="exportOpen" @update:open="onExportOpenChange">
      <DialogContent>
        <DialogHeader>
          <DialogTitle>{{ t("portableConfigPage.export.title") }}</DialogTitle>
          <DialogDescription>{{ t("portableConfigPage.export.description") }}</DialogDescription>
        </DialogHeader>
        <div class="flex flex-col gap-4">
          <div class="flex flex-col gap-1.5">
            <Label for="portable-config-export-passphrase">{{ t("portableConfigPage.export.passphrase") }}</Label>
            <Input id="portable-config-export-passphrase" v-model="exportPassphrase" type="password" autocomplete="new-password" />
          </div>
          <div class="flex flex-col gap-1.5">
            <Label for="portable-config-export-confirm">{{ t("portableConfigPage.export.confirm") }}</Label>
            <Input id="portable-config-export-confirm" v-model="exportConfirmation" type="password" autocomplete="new-password" />
          </div>
          <p v-if="exportConfirmation && normalize(exportPassphrase) !== normalize(exportConfirmation)" class="text-sm text-destructive" role="alert">
            {{ t("portableConfigPage.export.mismatch") }}
          </p>
          <p v-if="errorMessage" class="text-sm text-destructive" role="alert">{{ errorMessage }}</p>
        </div>
        <DialogFooter>
          <Button variant="ghost" @click="onExportOpenChange(false)">{{ t("common.cancel") }}</Button>
          <Button :disabled="!canExport" @click="exportPackage">
            <Loader2 v-if="store.phase === 'exporting'" class="h-4 w-4 animate-spin" />
            {{ store.phase === "exporting" ? busyLabel : t("portableConfigPage.export.submit") }}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>

    <Dialog :open="importOpen" @update:open="onImportOpenChange">
      <DialogContent class="max-w-3xl" data-testid="portable-import-dialog">
        <DialogHeader>
          <DialogTitle>{{ t("portableConfigPage.import.title") }}</DialogTitle>
          <DialogDescription>{{ t("portableConfigPage.import.description") }}</DialogDescription>
        </DialogHeader>

        <div v-if="importStep === 'inspect'" class="flex flex-col gap-3">
          <div class="flex items-start gap-3 border-y border-border py-4">
            <TriangleAlert class="mt-0.5 h-5 w-5 shrink-0 text-amber-700" />
            <div>
              <p class="text-sm font-medium">{{ t("portableConfigPage.inspect.warningTitle") }}</p>
              <p class="mt-1 text-sm leading-6 text-muted-foreground">{{ t("portableConfigPage.inspect.warningDescription") }}</p>
            </div>
          </div>
        </div>

        <div v-else-if="store.inspection" class="flex flex-col gap-4">
          <div class="border-b border-border pb-4">
            <div class="flex flex-wrap items-center gap-2">
              <Badge variant="outline">{{ t("portableConfigPage.inspect.warningTitle") }}</Badge>
              <span class="text-xs text-muted-foreground">{{ t("portableConfigPage.inspect.verified") }}</span>
            </div>
            <dl class="mt-3 grid grid-cols-1 gap-3 text-sm sm:grid-cols-3">
              <div>
                <dt class="text-muted-foreground">{{ t("portableConfigPage.inspect.schema") }}</dt>
                <dd class="mt-1 font-medium">Container V{{ store.inspection.versions.container }} / Resource V{{ store.inspection.versions.resource_schema }}</dd>
              </div>
              <div>
                <dt class="text-muted-foreground">{{ t("portableConfigPage.inspect.exportedAt") }}</dt>
                <dd class="mt-1 font-medium">{{ formatTimestamp(store.inspection.exported_at, locale) }}</dd>
              </div>
              <div>
                <dt class="text-muted-foreground">{{ t("portableConfigPage.inspect.fileSize") }}</dt>
                <dd class="mt-1 font-medium">{{ formatCount(store.inspection.file_size) }} B</dd>
              </div>
            </dl>
            <div class="mt-3 flex flex-wrap gap-2">
              <Badge v-for="module in store.inspection.modules" :key="module.module" variant="outline">
                {{ t(`portableConfigPage.modules.${module.module}`) }}
              </Badge>
            </div>
          </div>

          <template v-if="!store.preview">
            <div class="grid grid-cols-1 gap-3 sm:grid-cols-2">
              <div class="flex flex-col gap-1.5">
                <Label for="portable-config-import-passphrase">{{ t("portableConfigPage.import.passphrase") }}</Label>
                <Input id="portable-config-import-passphrase" :model-value="store.passphrase" type="password"
                  autocomplete="current-password" :disabled="store.isBusy" @update:model-value="onImportPassphrase" />
              </div>
              <div class="flex flex-col gap-1.5">
                <Label for="portable-config-import-confirm">{{ t("portableConfigPage.import.confirmPassphrase") }}</Label>
                <Input id="portable-config-import-confirm" :model-value="importConfirmation" type="password"
                  autocomplete="current-password" :disabled="store.isBusy" @update:model-value="onConfirmationChange" />
              </div>
            </div>
            <p class="text-xs text-muted-foreground">{{ t("portableConfigPage.import.passphraseLength") }}</p>
          </template>

          <template v-else>
            <div class="flex items-center justify-between gap-3">
              <h3 class="text-sm font-semibold">{{ t("portableConfigPage.preview.modulesTitle") }}</h3>
              <Badge variant="secondary">{{ t("portableConfigPage.preview.ready") }}</Badge>
            </div>
            <dl class="grid grid-cols-1 divide-y divide-border border-y border-border sm:grid-cols-2 sm:divide-x sm:divide-y-0 lg:grid-cols-3">
              <div v-for="module in previewModules" :key="module.key" class="px-3 py-3">
                <dt class="text-xs text-muted-foreground">{{ t(`portableConfigPage.modules.${module.key}`) }}</dt>
                <dd class="mt-1 text-lg font-semibold">{{ formatCount(module.primary) }}</dd>
                <p v-for="detail in module.secondary" :key="String(detail[0])" class="mt-1 text-xs text-muted-foreground">
                  {{ t(String(detail[0])) }}: {{ formatCount(Number(detail[1])) }}
                </p>
              </div>
            </dl>

            <div class="grid grid-cols-2 gap-x-4 gap-y-3 text-sm sm:grid-cols-5">
              <div v-for="item in [
                ['willImportLabel', store.preview.key_plan.will_import],
                ['skippedExistingLabel', store.preview.key_plan.skipped_existing],
                ['skippedExpiredLabel', store.preview.key_plan.skipped_expired],
                ['plaintextLabel', store.preview.key_plan.plaintext_credentials],
                ['verifierOnlyLabel', store.preview.key_plan.verifier_only_credentials],
              ]" :key="String(item[0])">
                <p class="text-xs text-muted-foreground">{{ t(`portableConfigPage.preview.${item[0]}`) }}</p>
                <p class="mt-1 font-semibold">{{ formatCount(Number(item[1])) }}</p>
              </div>
            </div>

            <div class="border-y border-amber-200 py-3 text-sm text-amber-950">
              <p class="font-semibold">{{ t("portableConfigPage.preview.resetTitle") }}</p>
              <ul class="mt-2 space-y-1.5 leading-6">
                <li>{{ t("portableConfigPage.preview.resetGovernance") }}</li>
                <li>{{ t("portableConfigPage.preview.zeroCredit") }}</li>
                <li>{{ t("portableConfigPage.preview.noReveal") }}</li>
              </ul>
            </div>

            <Accordion type="single" collapsible class="border-b border-border">
              <AccordionItem value="dependencies">
                <AccordionTrigger>{{ t("portableConfigPage.preview.detailsTitle") }}</AccordionTrigger>
                <AccordionContent>
                  <p class="text-sm leading-6 text-muted-foreground">{{ t("portableConfigPage.preview.dependencies") }}</p>
                  <dl class="mt-3 grid grid-cols-2 gap-3 sm:grid-cols-4">
                    <div v-for="detail in dependencySummary" :key="String(detail[0])">
                      <dt class="text-xs text-muted-foreground">{{ t(String(detail[0])) }}</dt>
                      <dd class="mt-1 font-semibold">{{ formatCount(Number(detail[1])) }}</dd>
                    </div>
                  </dl>
                  <div v-if="store.preview.dispositions.length" class="mt-4 flex flex-wrap gap-2">
                    <Badge v-for="disposition in store.preview.dispositions" :key="`${disposition.field_category}-${disposition.disposition}`" variant="outline">
                      {{ t(compatibilityFieldKeys[disposition.field_category] ?? "portableConfigPage.compatibility.unknown") }} · {{ t(compatibilityKindKeys[disposition.disposition]) }}
                    </Badge>
                  </div>
                </AccordionContent>
              </AccordionItem>
            </Accordion>

            <div class="flex items-start gap-3 rounded-lg border border-border p-3.5">
              <Checkbox id="portable-config-apply-confirmation" :model-value="store.applyAcknowledged"
                :disabled="store.isBusy" class="mt-0.5" @update:model-value="onAcknowledgement" />
              <div>
                <Label for="portable-config-apply-confirmation" class="cursor-pointer text-sm leading-6">
                  {{ t("portableConfigPage.import.confirmation") }}
                </Label>
                <p class="mt-1 text-xs leading-5 text-muted-foreground">{{ t("portableConfigPage.import.confirmationDescription") }}</p>
              </div>
            </div>
          </template>
        </div>

        <div v-if="errorMessage" class="text-sm text-destructive" role="alert" aria-live="assertive">
          <p class="font-medium">{{ errorMessage }}</p>
          <dl v-if="targetDetails.length" class="mt-2 grid grid-cols-2 gap-2 sm:grid-cols-5">
            <div v-for="detail in targetDetails" :key="String(detail[0])">
              <dt class="text-xs">{{ t(String(detail[0])) }}</dt>
              <dd class="font-semibold">{{ formatCount(Number(detail[1])) }}</dd>
            </div>
          </dl>
        </div>
        <p v-if="store.isBusy" class="flex items-center gap-2 text-sm text-muted-foreground" role="status">
          <Loader2 class="h-4 w-4 animate-spin" />{{ busyLabel }}
        </p>

        <DialogFooter>
          <Button variant="ghost" @click="onImportOpenChange(false)">{{ t("common.cancel") }}</Button>
          <Button v-if="importStep === 'inspect'" :disabled="store.isBusy" @click="inspectPackage">
            {{ t("portableConfigPage.import.inspect") }}
          </Button>
          <Button id="portable-config-preview" v-else-if="!store.preview" :disabled="!canPreview" @click="previewPackage">
            {{ t("portableConfigPage.import.preview") }}
          </Button>
          <Button v-else :disabled="!store.canApply" @click="applyPackage">
            <ShieldCheck class="h-4 w-4" />{{ t("portableConfigPage.import.apply") }}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  </section>
</template>
