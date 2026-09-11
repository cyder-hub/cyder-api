<script setup lang="ts">
import { computed, onBeforeUnmount, ref } from "vue";
import { useI18n } from "vue-i18n";
import { Download, FileUp, Loader2 } from "lucide-vue-next";

import { Badge } from "@/components/ui/badge";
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
import { PORTABLE_CONFIG_ERROR_CODES } from "@/services/portableConfig";
import { savePortableConfigPackage } from "@/services/portableConfigDownload";
import { usePortableConfigStore } from "@/store/portableConfigStore";
import { formatTimestamp } from "@/utils/datetime";

type ImportStep = "passphrase" | "metadata" | "preview";

const { t, locale } = useI18n();
const store = usePortableConfigStore();
const exportOpen = ref(false);
const importOpen = ref(false);
const importStep = ref<ImportStep>("passphrase");
const exportPassphrase = ref("");
const exportConfirmation = ref("");
const fileInput = ref<{ $el?: HTMLInputElement } | null>(null);

const normalize = (value: string) => value.normalize("NFC");
const validPassphrase = (value: string) => {
  const length = Array.from(normalize(value)).length;
  return length >= 15 && length <= 128;
};
const canExport = computed(
  () =>
    validPassphrase(exportPassphrase.value) &&
    normalize(exportPassphrase.value) === normalize(exportConfirmation.value) &&
    !store.isBusy,
);
const canInspect = computed(() => validPassphrase(store.passphrase) && !store.isBusy);

const errorMessage = computed(() => {
  switch (store.lastError?.code) {
    case PORTABLE_CONFIG_ERROR_CODES.AUTHENTICATION_FAILED:
      return t("portableConfigPage.errors.authenticationFailed");
    case PORTABLE_CONFIG_ERROR_CODES.TARGET_NOT_EMPTY:
      return t("portableConfigPage.errors.targetNotEmpty");
    case PORTABLE_CONFIG_ERROR_CODES.SEMANTIC_UNSUPPORTED:
      return t("portableConfigPage.errors.semanticUnsupported");
    case PORTABLE_CONFIG_ERROR_CODES.RESTART_REQUIRED:
      return t("portableConfigPage.errors.restartRequired");
    default:
      return store.lastError ? t("portableConfigPage.errors.unknown") : "";
  }
});

const previewItems = computed(() => {
  const modules = store.preview?.modules;
  if (!modules) return [];
  return [
    [t("portableConfigPage.counts.providers"), modules.providers],
    [t("portableConfigPage.counts.sources"), modules.sources],
    [t("portableConfigPage.counts.physical_models"), modules.physical_models],
    [t("portableConfigPage.counts.logical_models"), modules.logical_models],
    [t("portableConfigPage.counts.rate_cards"), modules.rate_cards],
    [t("portableConfigPage.counts.api_keys"), modules.api_keys],
  ].filter(([, value]) => Number(value) > 0);
});

const importBusyLabel = computed(() => {
  if (store.phase === "inspecting") return t("portableConfigPage.import.inspecting");
  if (store.phase === "previewing") return t("portableConfigPage.import.previewing");
  if (store.phase === "applying") return t("portableConfigPage.import.applying");
  return "";
});

function resetExport() {
  exportPassphrase.value = "";
  exportConfirmation.value = "";
}

function resetImport() {
  store.cancel();
  importStep.value = "passphrase";
  const element = fileInput.value?.$el;
  if (element) element.value = "";
}

function chooseFile() {
  fileInput.value?.$el?.click();
}

function onFileSelected(event: Event) {
  const input = event.currentTarget as HTMLInputElement;
  const file = input.files?.item(0) ?? null;
  if (!file) return;
  store.setFile(file);
  importStep.value = "passphrase";
  importOpen.value = true;
}

async function exportPackage() {
  if (!canExport.value) return;
  try {
    const download = await store.exportConfig(normalize(exportPassphrase.value));
    savePortableConfigPackage(download);
    exportOpen.value = false;
    resetExport();
  } catch {
    resetExport();
  }
}

async function inspectPackage() {
  if (!canInspect.value) return;
  try {
    await store.inspectFile();
    importStep.value = "metadata";
  } catch {
    // Safe error projection is shown below.
  }
}

async function previewPackage() {
  try {
    await store.previewImport();
    store.setApplyAcknowledged(true);
    importStep.value = "preview";
  } catch {
    // Safe error projection is shown below.
  }
}

async function applyPackage() {
  try {
    await store.applyImport();
    importOpen.value = false;
  } catch {
    // Safe error projection is shown below.
  }
}

onBeforeUnmount(() => store.resetForAuthChange());
</script>

<template>
  <section id="portable-config" class="flex scroll-mt-6 flex-col gap-4">
    <h2 class="text-base font-semibold text-foreground">{{ t("settingsPage.portable.title") }}</h2>
    <div class="flex justify-end border-y border-border py-4">
      <div class="flex gap-2">
        <Button variant="outline" @click="exportOpen = true">
          <Download />
          {{ t("settingsPage.portable.export") }}
        </Button>
        <Button @click="chooseFile">
          <FileUp />
          {{ t("settingsPage.portable.import") }}
        </Button>
        <Input
          id="portable-config-file"
          ref="fileInput"
          class="sr-only"
          type="file"
          accept=".cyderpc,application/vnd.cyder.portable-config"
          @change="onFileSelected"
        />
      </div>
    </div>

    <Dialog v-model:open="exportOpen" @update:open="(open) => !open && resetExport()">
      <DialogContent>
        <DialogHeader>
          <DialogTitle>{{ t("portableConfigPage.export.title") }}</DialogTitle>
          <DialogDescription class="sr-only">{{ t("portableConfigPage.export.description") }}</DialogDescription>
        </DialogHeader>
        <div class="flex flex-col gap-4">
          <div class="flex flex-col gap-1.5">
            <Label for="export-passphrase">{{ t("portableConfigPage.export.passphrase") }}</Label>
            <Input id="export-passphrase" v-model="exportPassphrase" type="password" autocomplete="new-password" />
          </div>
          <div class="flex flex-col gap-1.5">
            <Label for="export-passphrase-confirmation">{{ t("portableConfigPage.export.confirm") }}</Label>
            <Input id="export-passphrase-confirmation" v-model="exportConfirmation" type="password" autocomplete="new-password" />
          </div>
          <p v-if="exportConfirmation && normalize(exportPassphrase) !== normalize(exportConfirmation)" class="text-sm text-destructive">
            {{ t("portableConfigPage.export.mismatch") }}
          </p>
          <p v-if="errorMessage" class="text-sm text-destructive">{{ errorMessage }}</p>
        </div>
        <DialogFooter>
          <Button variant="ghost" @click="exportOpen = false">{{ t("common.cancel") }}</Button>
          <Button :disabled="!canExport" @click="exportPackage">
            <Loader2 v-if="store.phase === 'exporting'" class="animate-spin" />
            {{ t("portableConfigPage.export.submit") }}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>

    <Dialog v-model:open="importOpen" @update:open="(open) => !open && resetImport()">
      <DialogContent class="max-w-2xl">
        <DialogHeader>
          <DialogTitle>{{ t("portableConfigPage.import.title") }}</DialogTitle>
          <DialogDescription class="sr-only">{{ t("portableConfigPage.import.description") }}</DialogDescription>
        </DialogHeader>

        <div v-if="importStep === 'passphrase'" class="flex flex-col gap-3">
          <div class="flex flex-col gap-1.5">
            <Label for="import-passphrase">{{ t("portableConfigPage.import.passphrase") }}</Label>
            <Input
              id="import-passphrase"
              :model-value="store.passphrase"
              type="password"
              autocomplete="current-password"
              @update:model-value="store.setPassphrase(String($event))"
            />
          </div>
        </div>

        <div v-else-if="importStep === 'metadata' && store.inspection" class="flex flex-col gap-3">
          <dl class="grid grid-cols-2 gap-x-6 gap-y-3 text-sm">
            <div>
              <dt class="text-muted-foreground">{{ t("portableConfigPage.inspect.exportedAt") }}</dt>
              <dd class="mt-1 font-medium">{{ formatTimestamp(store.inspection.exported_at, locale) }}</dd>
            </div>
            <div>
              <dt class="text-muted-foreground">{{ t("portableConfigPage.inspect.fileSize") }}</dt>
              <dd class="mt-1 font-medium">{{ new Intl.NumberFormat(locale).format(store.inspection.file_size) }} B</dd>
            </div>
          </dl>
          <div class="flex flex-wrap gap-2">
            <Badge v-for="module in store.inspection.modules" :key="module.module" variant="outline">
              {{ t(`portableConfigPage.modules.${module.module}`) }}
            </Badge>
          </div>
        </div>

        <div v-else-if="store.preview" class="flex flex-col gap-3">
          <Badge class="w-fit" :variant="store.preview.state === 'READY_TO_APPLY' ? 'secondary' : 'destructive'">
            {{ store.preview.state }}
          </Badge>
          <dl v-if="previewItems.length" class="grid grid-cols-2 gap-x-6 gap-y-3 text-sm sm:grid-cols-3">
            <div v-for="item in previewItems" :key="String(item[0])">
              <dt class="text-muted-foreground">{{ item[0] }}</dt>
              <dd class="mt-1 font-medium">{{ item[1] }}</dd>
            </div>
          </dl>
        </div>

        <p v-if="errorMessage" class="text-sm text-destructive">{{ errorMessage }}</p>
        <p v-if="store.isBusy" class="flex items-center gap-2 text-sm text-muted-foreground">
          <Loader2 class="animate-spin" />
          {{ importBusyLabel }}
        </p>

        <DialogFooter>
          <Button variant="ghost" @click="importOpen = false">{{ t("common.cancel") }}</Button>
          <Button v-if="importStep === 'passphrase'" :disabled="!canInspect" @click="inspectPackage">
            {{ t("common.confirm") }}
          </Button>
          <Button v-else-if="importStep === 'metadata'" :disabled="store.isBusy" @click="previewPackage">
            {{ t("common.confirm") }}
          </Button>
          <Button v-else :disabled="!store.canApply" @click="applyPackage">
            {{ t("portableConfigPage.import.apply") }}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  </section>
</template>
