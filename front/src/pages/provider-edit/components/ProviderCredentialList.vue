<template>
  <section class="space-y-4 rounded-xl border border-gray-200/80 bg-white p-4 sm:p-5">
    <SectionHeader
      :title="$t('providerEditPage.sectionApiKeys')"
      :help="$t('providerEditPage.credentials.providerOwnership')"
      :help-label="$t('providerEditPage.sectionApiKeys')"
    >
      <template #meta>
        <p class="mt-1 text-xs text-gray-500">
          {{ editingData.provider_credentials.length }} {{ $t("providerEditPage.credentials.items") }}
        </p>
      </template>
      <template #actions>
        <div class="flex w-full flex-col gap-2 sm:w-auto sm:flex-row">
          <Button variant="outline" size="sm" :disabled="diagnosticsBusy || !editingData.id" @click="emit('checkAll')">
            <Activity class="mr-1.5 h-4 w-4" />
            {{ $t("providerEditPage.diagnostics.checkAllCredentials") }}
          </Button>
          <Button size="sm" :disabled="!editingData.id" @click="openCreateDialog">
            <Plus class="mr-1.5 h-4 w-4" />
            {{ $t("providerEditPage.buttonAddApiKey") }}
          </Button>
        </div>
      </template>
    </SectionHeader>

    <div
      v-if="editingData.provider_credentials.length === 0"
      class="flex flex-col items-center justify-center rounded-xl border border-dashed border-gray-200 py-10"
    >
      <KeyRound class="mb-2 h-9 w-9 stroke-1 text-gray-400" />
      <span class="text-sm font-medium text-gray-500">
        {{ $t("providerEditPage.alert.noApiKeys") }}
      </span>
    </div>

    <template v-else>
      <div class="hidden overflow-hidden rounded-xl border border-gray-200/80 md:block">
        <Table scroll container-class="h-auto max-h-[32rem]">
          <TableHeader sticky>
            <TableRow class="border-b border-gray-200/80 bg-gray-50/80 hover:bg-gray-50/80">
              <TableHead class="text-[11px] font-medium uppercase tracking-wider text-gray-500">
                {{ $t("providerEditPage.tableHeaderApiKey") }}
              </TableHead>
              <TableHead class="text-[11px] font-medium uppercase tracking-wider text-gray-500">
                {{ $t("providerEditPage.tableHeaderDescription") }}
              </TableHead>
              <TableHead class="text-[11px] font-medium uppercase tracking-wider text-gray-500">
                {{ $t("providerEditPage.credentials.status") }}
              </TableHead>
              <TableHead class="text-right text-[11px] font-medium uppercase tracking-wider text-gray-500">
                {{ $t("common.actions") }}
              </TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            <TableRow
              v-for="keyItem in editingData.provider_credentials"
              :key="keyItem.id"
              :data-provider-credential-id="keyItem.id"
              class="border-b border-gray-100 transition-colors hover:bg-gray-50/70"
            >
              <TableCell>
                <code class="rounded-md border border-gray-200/80 bg-gray-50 px-2 py-1 font-mono text-xs text-gray-800">
                  {{ keyMask(keyItem) }}
                </code>
              </TableCell>
              <TableCell class="max-w-[20rem]">
                <p class="break-words text-sm text-gray-800">
                  {{ keyItem.description || $t("common.notAvailable") }}
                </p>
                <p
                  v-if="keyItem.checkMessage"
                  class="mt-1 break-words text-xs"
                  :class="keyItem.checkStatus === 'error' ? 'text-red-600' : 'font-mono text-gray-500'"
                >
                  {{ keyItem.checkMessage }}
                </p>
              </TableCell>
              <TableCell>
                <Badge
                  :class="keyItem.is_enabled ? 'border-emerald-200 bg-emerald-50 text-emerald-700' : 'border-gray-200 bg-gray-100 text-gray-500'"
                  class="gap-1.5 font-medium"
                >
                  <span
                    class="h-1.5 w-1.5 shrink-0 rounded-full"
                    :class="keyItem.is_enabled ? 'bg-emerald-500' : 'bg-gray-400'"
                  />
                  {{
                    $t(
                      keyItem.is_enabled
                        ? "providerEditPage.credentials.enabled"
                        : "providerEditPage.credentials.disabled",
                    )
                  }}
                </Badge>
              </TableCell>
              <TableCell class="text-right">
                <div class="flex items-center justify-end gap-1">
                  <DiagnosticStatusButton
                    :state="diagnosticStates[keyItem.id]?.status ?? 'unchecked'"
                    :details="diagnosticStates[keyItem.id]"
                    :disabled="busyKeyId === keyItem.id"
                    :label="$t('providerEditPage.diagnostics.credentialQuickLabel', { name: keyMask(keyItem) })"
                    @run="emit('checkSingle', keyItem.id)"
                  />
                  <Button
                    variant="ghost"
                    size="sm"
                    class="h-8 px-2.5 text-xs text-gray-700 hover:text-gray-950"
                    :disabled="busyKeyId === keyItem.id"
                    @click="openRevealDialog(keyItem)"
                  >
                    <Eye class="mr-1 h-3.5 w-3.5" />
                    {{ $t("providerEditPage.credentials.reveal") }}
                  </Button>
                  <Button variant="ghost" size="sm" class="h-8 px-2.5 text-xs text-gray-700 hover:text-gray-950" @click="openMetadataDialog(keyItem)">
                    <Pencil class="mr-1 h-3.5 w-3.5" />
                    {{ $t("common.edit") }}
                  </Button>
                  <DropdownMenu>
                    <DropdownMenuTrigger as-child>
                      <Button variant="ghost" size="icon-sm" class="h-8 w-8 text-gray-500 hover:text-gray-900" :aria-label="$t('common.more')">
                        <MoreHorizontal class="h-4 w-4" />
                      </Button>
                    </DropdownMenuTrigger>
                    <DropdownMenuContent align="end">
                      <DropdownMenuItem :disabled="busyKeyId === keyItem.id" @select="handleToggle(keyItem)">
                        <Power class="h-4 w-4" />
                        {{
                          $t(
                            keyItem.is_enabled
                              ? "providerEditPage.credentials.disable"
                              : "providerEditPage.credentials.enable",
                          )
                        }}
                      </DropdownMenuItem>
                      <DropdownMenuSeparator />
                      <DropdownMenuItem
                        variant="destructive"
                        :disabled="busyKeyId === keyItem.id"
                        @select="handleDelete(keyItem)"
                      >
                        <Trash2 class="h-4 w-4" />
                        {{ $t("common.delete") }}
                      </DropdownMenuItem>
                    </DropdownMenuContent>
                  </DropdownMenu>
                </div>
              </TableCell>
            </TableRow>
          </TableBody>
        </Table>
      </div>

      <div class="grid grid-cols-1 gap-3 md:hidden">
        <MobileCrudCard
          v-for="keyItem in editingData.provider_credentials"
          :key="keyItem.id"
          :data-provider-credential-id="keyItem.id"
          :title="keyMask(keyItem)"
          :description="keyItem.description"
        >
          <template #header>
            <Badge
              :class="keyItem.is_enabled ? 'border-emerald-200 bg-emerald-50 text-emerald-700' : 'border-gray-200 bg-gray-100 text-gray-500'"
              class="gap-1.5 font-medium"
            >
              <span
                class="h-1.5 w-1.5 shrink-0 rounded-full"
                :class="keyItem.is_enabled ? 'bg-emerald-500' : 'bg-gray-400'"
              />
              {{
                $t(
                  keyItem.is_enabled
                    ? "providerEditPage.credentials.enabled"
                    : "providerEditPage.credentials.disabled",
                )
              }}
            </Badge>
          </template>
          <div class="space-y-2 text-xs text-gray-500">
            <p
              v-if="keyItem.checkMessage"
              class="break-words"
              :class="keyItem.checkStatus === 'error' ? 'text-red-600' : 'font-mono text-gray-500'"
            >
              {{ keyItem.checkMessage }}
            </p>
          </div>
          <template #actions>
            <div class="grid grid-cols-2 gap-2">
              <DiagnosticStatusButton
                :state="diagnosticStates[keyItem.id]?.status ?? 'unchecked'"
                :details="diagnosticStates[keyItem.id]"
                :disabled="busyKeyId === keyItem.id"
                :label="$t('providerEditPage.diagnostics.credentialQuickLabel', { name: keyMask(keyItem) })"
                @run="emit('checkSingle', keyItem.id)"
              />
              <Button
                variant="ghost"
                size="sm"
                :disabled="busyKeyId === keyItem.id"
                @click="openRevealDialog(keyItem)"
              >
                <Eye class="mr-1.5 h-4 w-4" />
                {{ $t("providerEditPage.credentials.reveal") }}
              </Button>
              <Button variant="ghost" size="sm" @click="openMetadataDialog(keyItem)">
                <Pencil class="mr-1.5 h-4 w-4" />
                {{ $t("common.edit") }}
              </Button>
              <DropdownMenu>
                <DropdownMenuTrigger as-child>
                  <Button variant="outline" size="sm" class="w-full" :aria-label="$t('common.more')">
                    <MoreHorizontal class="mr-1.5 h-4 w-4" />
                    {{ $t("common.more") }}
                  </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="end">
                  <DropdownMenuItem :disabled="busyKeyId === keyItem.id" @select="handleToggle(keyItem)">
                    <Power class="h-4 w-4" />
                    {{
                      $t(
                        keyItem.is_enabled
                          ? "providerEditPage.credentials.disable"
                          : "providerEditPage.credentials.enable",
                      )
                    }}
                  </DropdownMenuItem>
                  <DropdownMenuSeparator />
                  <DropdownMenuItem
                    variant="destructive"
                    :disabled="busyKeyId === keyItem.id"
                    @select="handleDelete(keyItem)"
                  >
                    <Trash2 class="h-4 w-4" />
                    {{ $t("common.delete") }}
                  </DropdownMenuItem>
                </DropdownMenuContent>
              </DropdownMenu>
            </div>
          </template>
        </MobileCrudCard>
      </div>
    </template>

    <Dialog :open="secretDialogOpen" @update:open="handleSecretDialogOpen">
      <DialogContent class="sm:max-w-xl">
        <DialogHeader>
          <DialogTitle>
            {{
              $t("providerEditPage.credentials.createTitle")
            }}
          </DialogTitle>
          <DialogDescription>
            {{ $t("providerEditPage.credentials.secretLocalOnly") }}
          </DialogDescription>
        </DialogHeader>
        <div class="space-y-4">
          <div class="space-y-1.5">
            <Label>{{ $t("providerEditPage.tableHeaderApiKey") }}</Label>
            <Input
              v-model="secretInput"
              type="password"
              class="font-mono"
              :placeholder="$t('providerEditPage.placeholderApiKey')"
            />
          </div>
          <div class="space-y-1.5">
            <Label>{{ $t("providerEditPage.tableHeaderDescription") }}</Label>
            <Input v-model="createDescription" :placeholder="$t('providerEditPage.placeholderDescription')" />
          </div>
        </div>
        <DialogFooter class="gap-2 sm:gap-0">
          <Button variant="ghost" @click="closeSecretDialog">{{ $t("common.cancel") }}</Button>
          <Button :disabled="isBusy" @click="handleSecretSubmit">
            <Loader2 v-if="isBusy" class="mr-1.5 h-4 w-4 animate-spin" />
            {{
              $t("providerEditPage.credentials.create")
            }}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>

    <Dialog :open="metadataDialogOpen" @update:open="handleMetadataDialogOpen">
      <DialogContent class="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>{{ $t("providerEditPage.credentials.editTitle") }}</DialogTitle>
        </DialogHeader>
        <div class="space-y-4">
          <div class="space-y-1.5">
            <Label>{{ $t("providerEditPage.tableHeaderDescription") }}</Label>
            <Input v-model="metadataDescription" :placeholder="$t('providerEditPage.placeholderDescription')" />
          </div>
          <Label class="flex items-center justify-between rounded-lg border border-gray-200 p-3 text-sm text-gray-700">
            {{ $t("providerEditPage.credentials.enabled") }}
            <Switch v-model="metadataEnabled" />
          </Label>
        </div>
        <DialogFooter>
          <Button variant="ghost" @click="closeMetadataDialog">{{ $t("common.cancel") }}</Button>
          <Button :disabled="isBusy" @click="handleMetadataSubmit">{{ $t("common.save") }}</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>

    <Dialog
      :open="revealTargetKey !== null || revealedSecret !== null"
      @update:open="handleRevealDialogOpen"
    >
      <DialogContent class="sm:max-w-xl">
        <DialogHeader>
          <DialogTitle>{{ $t("providerEditPage.credentials.revealTitle") }}</DialogTitle>
          <DialogDescription>
            {{
              revealedSecret
                ? $t("providerEditPage.credentials.secretLocalOnly")
                : $t("providerEditPage.credentials.revealConfirm")
            }}
          </DialogDescription>
        </DialogHeader>
        <Textarea
          v-if="revealedSecret"
          readonly
          class="min-h-32 resize-none bg-gray-50 font-mono text-sm"
          :model-value="revealedSecret.api_key"
        />
        <DialogFooter>
          <template v-if="revealTargetKey && !revealedSecret">
            <Button
              variant="ghost"
              :disabled="isRevealBusy"
              @click="clearReveal"
            >
              {{ $t("common.cancel") }}
            </Button>
            <Button
              :disabled="isRevealBusy"
              @click="handleReveal"
            >
              <Loader2 v-if="isRevealBusy" class="mr-1.5 h-4 w-4 animate-spin" />
              {{ $t("providerEditPage.credentials.reveal") }}
            </Button>
          </template>
          <Button v-else @click="clearReveal">{{ $t("common.close") }}</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  </section>
</template>

<script setup lang="ts">
import { onBeforeUnmount, ref, watch } from "vue";
import { useI18n } from "vue-i18n";

import MobileCrudCard from "@/components/MobileCrudCard.vue";
import SectionHeader from "@/components/SectionHeader.vue";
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
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { Textarea } from "@/components/ui/textarea";
import * as providerService from "@/services/providers";
import {
  isManagerReauthCancelled,
  runWithSecretGovernanceReauth,
} from "@/services/managerReauth";
import { toastController } from "@/services/uiFeedback";
import { useAuthStore } from "@/store/authStore";
import { useProviderBalanceStore } from "@/store/providerBalanceStore";
import {
  Activity,
  Eye,
  KeyRound,
  Loader2,
  MoreHorizontal,
  Pencil,
  Plus,
  Power,
  Trash2,
} from "lucide-vue-next";

import { applyProviderCredentialSummary, createProviderCredentialRequestScope, isProviderCredentialRevisionConflict, mapProviderCredentialSummary, providerCommittedReceipt } from "../composables/providerEditState";
import { useProviderCredentialSecretState } from "../composables/useProviderCredentialSecretState";
import type { EditingProviderData, LocalProviderCredentialItem, QuickDiagnosticDisplay } from "../types";
import DiagnosticStatusButton from "./DiagnosticStatusButton.vue";

const { t: $t } = useI18n();
import { currentAccountGeneration, onAccountScopeChange } from "@/services/accountScope";
const authStore = useAuthStore();
const providerBalanceStore = useProviderBalanceStore();
const editingData = defineModel<EditingProviderData>("editingData", { required: true });
defineProps<{
  diagnosticStates: Record<number, QuickDiagnosticDisplay | undefined>;
  diagnosticsBusy?: boolean;
}>();
const emit = defineEmits<{
  (event: "checkSingle", credentialId: number): void;
  (event: "checkAll"): void;
}>();

const requestScope = createProviderCredentialRequestScope(() => editingData.value.id, currentAccountGeneration);
const secretDialogOpen = ref(false);
const secretState = useProviderCredentialSecretState();
const secretInput = secretState.draftSecret;
const revealedSecret = secretState.revealedSecret;
const createDescription = ref("");
const metadataDialogOpen = ref(false);
const metadataKeyId = ref<number | null>(null);
const metadataExpectedRevision = ref<number | null>(null);
const metadataDescription = ref("");
const metadataEnabled = ref(true);
const isBusy = ref(false);
const busyKeyId = ref<number | null>(null);
const revealTargetKey = ref<LocalProviderCredentialItem | null>(null);
const isRevealBusy = ref(false);

const keyMask = (key: LocalProviderCredentialItem) =>
  key.key_mask;

const clearSecretState = () => {
  secretState.clearDialog();
  createDescription.value = "";
  secretDialogOpen.value = false;
};

const openCreateDialog = () => {
  clearSecretState();
  secretState.openCreate();
  secretDialogOpen.value = true;
};

const closeSecretDialog = () => clearSecretState();
const handleSecretDialogOpen = (open: boolean) => {
  if (!open) closeSecretDialog();
};

const clearReveal = () => {
  revealTargetKey.value = null;
  secretState.setRevealed(null);
};
const handleRevealDialogOpen = (open: boolean) => {
  if (!open && !isRevealBusy.value) clearReveal();
};

const validateSecret = (): boolean => {
  if (!secretInput.value.trim()) {
    toastController.warn($t("providerEditPage.alert.apiKeyRequired"));
    return false;
  }
  return true;
};

const refreshProviderKeys = async (current: () => boolean) => {
  const providerId = editingData.value.id;
  if (!providerId || !current()) return;
  const summaries = await providerService.getProviderCredentials(providerId);
  if (!current()) return;
  editingData.value.provider_credentials = summaries
    .map(mapProviderCredentialSummary)
    .filter((key): key is LocalProviderCredentialItem => key !== null);
};

const invalidateProviderBalance = () => {
  const providerId = editingData.value.id;
  if (providerId) providerBalanceStore.invalidateProvider(providerId);
};

const recoverAfterMutationFailure = async (error: unknown, current: () => boolean) => {
  if (!current()) return;
  invalidateProviderBalance();
  const refreshed = await refreshProviderKeys(current).then(() => true, () => false);
  if (!current()) return;
  if (isProviderCredentialRevisionConflict(error)) {
    toastController.warn($t(refreshed ? "providerEditPage.credentials.revisionConflict" : "providerEditPage.credentials.conflictReadFailed"));
    return;
  }
  const committed = providerCommittedReceipt(error);
  if (committed?.resource_kind === "provider_credential") {
    closeSecretDialog();
    toastController.warn($t(refreshed
      ? "providerEditPage.alert.committedSyncFailed"
      : "providerEditPage.alert.committedReadFailed"));
    return;
  }
  toastController.error(
    $t("providerEditPage.credentials.mutationFailed", {
      error: (error as Error).message || $t("common.unknownError"),
    }),
  );
};

const handleSecretSubmit = async () => {
  const providerId = editingData.value.id;
  if (!providerId || !validateSecret() || isBusy.value || busyKeyId.value !== null) return;
  const current = requestScope.capture();
  isBusy.value = true;
  try {
    const result = await providerService.createProviderCredential(providerId, {
        api_key: secretInput.value,
        description: createDescription.value.trim() || null,
      });
    if (!current()) return;
    applyProviderCredentialSummary(editingData.value, result, true);
    invalidateProviderBalance();
    toastController.success($t("providerEditPage.credentials.mutationSuccess"));
    closeSecretDialog();
  } catch (error) {
    await recoverAfterMutationFailure(error, current);
  } finally {
    if (current()) { secretInput.value = ""; isBusy.value = false; }
  }
};

const performReveal = async (key: LocalProviderCredentialItem) => {
  const providerId = editingData.value.id;
  if (!providerId || !key || isRevealBusy.value) return;
  const current = requestScope.capture();
  isRevealBusy.value = true;
  busyKeyId.value = key.id;
  try {
    const result = await runWithSecretGovernanceReauth((ticket) =>
      providerService.revealProviderCredential(providerId, key.id, ticket));
    if (!current() || revealTargetKey.value?.id !== key.id) return;
    secretState.setRevealed(result);
    revealTargetKey.value = null;
  } catch (error) {
    if (!current() || isManagerReauthCancelled(error)) return;
    toastController.error($t("providerEditPage.credentials.revealFailed", {
      error: (error as Error).message || $t("common.unknownError"),
    }));
  } finally {
    if (current()) { isRevealBusy.value = false; busyKeyId.value = null; }
  }
};

const openRevealDialog = (key: LocalProviderCredentialItem) => {
  clearReveal();
  revealTargetKey.value = key;
};

const handleReveal = async () => {
  const key = revealTargetKey.value;
  if (key) await performReveal(key);
};

const openMetadataDialog = (key: LocalProviderCredentialItem) => {
  if (isBusy.value || busyKeyId.value !== null) return;
  metadataKeyId.value = key.id;
  metadataExpectedRevision.value = key.revision;
  metadataDescription.value = key.description ?? "";
  metadataEnabled.value = key.is_enabled;
  metadataDialogOpen.value = true;
};

const closeMetadataDialog = () => {
  metadataDialogOpen.value = false;
  metadataDescription.value = "";
  metadataKeyId.value = null;
  metadataExpectedRevision.value = null;
};
const handleMetadataDialogOpen = (open: boolean) => {
  if (!open) closeMetadataDialog();
};

const updateMetadata = async (keyId: number, description: string | null, enabled: boolean, expectedRevision: number) => {
  const providerId = editingData.value.id;
  if (!providerId || busyKeyId.value !== null) return;
  const current = requestScope.capture();
  busyKeyId.value = keyId;
  try {
    const result = await providerService.updateProviderCredential(providerId, keyId, {
      expected_revision: expectedRevision,
      description,
      is_enabled: enabled,
    });
    if (!current()) return;
    applyProviderCredentialSummary(editingData.value, result);
    invalidateProviderBalance();
    toastController.success($t("providerEditPage.credentials.mutationSuccess"));
  } catch (error) {
    await recoverAfterMutationFailure(error, current);
  } finally {
    if (current()) busyKeyId.value = null;
  }
};

const handleMetadataSubmit = async () => {
  if (metadataKeyId.value === null || metadataExpectedRevision.value === null || isBusy.value) return;
  const current = requestScope.capture();
  isBusy.value = true;
  await updateMetadata(
    metadataKeyId.value,
    metadataDescription.value.trim() || null,
    metadataEnabled.value,
    metadataExpectedRevision.value,
  );
  if (!current()) return;
  isBusy.value = false;
  closeMetadataDialog();
};

const handleToggle = async (key: LocalProviderCredentialItem) => {
  await updateMetadata(key.id, key.description, !key.is_enabled, key.revision);
};

const handleDelete = async (key: LocalProviderCredentialItem) => {
  const providerId = editingData.value.id;
  if (!providerId || busyKeyId.value !== null || isBusy.value) return;
  const current = requestScope.capture();
  busyKeyId.value = key.id;
  try {
    await providerService.deleteProviderCredential(providerId, key.id, key.revision);
    if (!current()) return;
    editingData.value.provider_credentials = editingData.value.provider_credentials.filter(
      (item) => item.id !== key.id,
    );
    invalidateProviderBalance();
    toastController.success($t("providerEditPage.alert.apiKeyDeleteSuccess"));
  } catch (error) {
    await recoverAfterMutationFailure(error, current);
  } finally {
    if (current()) busyKeyId.value = null;
  }
};

watch(
  () => editingData.value.id,
  () => {
    requestScope.invalidate();
    busyKeyId.value = null; isBusy.value = false; isRevealBusy.value = false;
    closeMetadataDialog();
    clearReveal();
    secretState.providerChanged();
    clearSecretState();
  },
  { flush: "sync" },
);
watch(
  () => authStore.lifecycle,
  (lifecycle) => {
    if (lifecycle === "anonymous") {
      clearReveal();
      secretState.logout();
      clearSecretState();
    }
  },
);
const stopScope = onAccountScopeChange(() => { requestScope.invalidate(); closeMetadataDialog(); clearReveal(); clearSecretState(); });
onBeforeUnmount(() => {
  stopScope(); requestScope.invalidate();
  clearReveal();
  secretState.leaveRoute();
  clearSecretState();
});
</script>
