<script setup lang="ts">
import { ref, watch, onUnmounted } from "vue";
import { useI18n } from "vue-i18n";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import { Textarea } from "@/components/ui/textarea";
import { issueUserKey, updateUserKey } from "@/services/users";
import { isManagerReauthCancelled } from "@/services/managerReauth";
import { toastController } from "@/services/uiFeedback";
import { normalizeError } from "@/utils/error";
import type { UserKeyDetail, UserKeyIssued } from "@/services/types/users";
import { committedUserChildReceipt, type UserChildCommittedReceipt } from "./userState";
import { currentAccountGeneration, onAccountScopeChange } from "@/services/accountScope";

const props = defineProps<{ open: boolean; userId: number; detail: UserKeyDetail | null }>();
const emit = defineEmits<{ "update:open": [value: boolean]; saved: [issued: UserKeyIssued | null]; committed: [receipt: UserChildCommittedReceipt, secretChanged: boolean] }>();
const { t } = useI18n();
const saving = ref(false);
let disposed = false;
const stopScope = onAccountScopeChange(() => { name.value = ""; description.value = ""; expiresAt.value = ""; emit("update:open", false); });
onUnmounted(() => { disposed = true; stopScope(); });
const name = ref("");
const description = ref("");
const enabled = ref(true);
const expiresAt = ref("");

function localInput(ms: number | null): string {
  if (ms === null) return "";
  const date = new Date(ms);
  return new Date(ms - date.getTimezoneOffset() * 60_000).toISOString().slice(0, 16);
}
watch(() => [props.open, props.detail] as const, () => {
  if (!props.open) return;
  const current = props.detail;
  name.value = current?.key.name ?? "";
  description.value = current?.key.description ?? "";
  enabled.value = current?.key.is_enabled ?? true;
  expiresAt.value = localInput(current?.key.expires_at ?? null);
}, { immediate: true });

async function submit() {
  if (!name.value.trim()) { toastController.error(t("userPage.invalidKeyName")); return; }
  if (description.value.length > 500) { toastController.error(t("userPage.descriptionTooLong")); return; }
  const expiry = expiresAt.value ? new Date(expiresAt.value).getTime() : null;
  if (expiry !== null && (!Number.isFinite(expiry) || expiry < 0)) { toastController.error(t("userPage.invalidExpiry")); return; }
  const body = { name: name.value, description: description.value || null, is_enabled: enabled.value, expires_at: expiry };
  const ownerId = props.userId;
  const detail = props.detail;
  const generation = currentAccountGeneration();
  const isCurrent = () => !disposed && generation === currentAccountGeneration() && ownerId === props.userId && props.open && detail?.key.id === props.detail?.key.id;
  saving.value = true;
  try {
    if (detail) {
      await updateUserKey(ownerId, detail.key.id, { ...body, expected_revision: detail.key.revision });
      if (!isCurrent()) return;
      emit("saved", null);
    } else {
      const issued = await issueUserKey(ownerId, body);
      if (!isCurrent() || issued.key.user_id !== ownerId) return;
      emit("saved", issued);
    }
    emit("update:open", false);
    toastController.success(t(enabled.value ? "userPage.keyEnabledSaved" : "userPage.keyDisabledSaved"));
  } catch (cause) {
    if (!isCurrent()) return;
    const saved = committedUserChildReceipt(cause);
    if (saved?.type === "USER_KEY" && saved.userId === ownerId && (!detail || saved.id === detail.key.id)) {
      name.value = ""; description.value = ""; expiresAt.value = "";
      emit("committed", saved, !detail); emit("update:open", false);
      return;
    }
    if (!isManagerReauthCancelled(cause)) toastController.error(normalizeError(cause, t("common.unknownError")).message);
  } finally { saving.value = false; }
}
</script>

<template>
  <Dialog :open="open" @update:open="emit('update:open', $event)"><DialogContent :layer="detail ? 'nested' : 'base'" class="sm:max-w-lg"><DialogHeader><DialogTitle>{{ t(detail ? "userPage.editKey" : "userPage.issueKey") }}</DialogTitle></DialogHeader>
    <form id="user-key-form" class="space-y-4" @submit.prevent="submit">
      <div><Label for="user-key-name">{{ t("userPage.keyName") }}</Label><Input id="user-key-name" v-model="name" required maxlength="120" class="mt-1" /></div>
      <div><Label for="user-key-description">{{ t("userPage.keyDescription") }}</Label><Textarea id="user-key-description" v-model="description" maxlength="500" class="mt-1" /></div>
      <div><Label for="user-key-expiry">{{ t("userPage.expiresAt") }}</Label><Input id="user-key-expiry" v-model="expiresAt" type="datetime-local" class="mt-1" /></div>
      <div class="flex items-center justify-between"><Label for="user-key-enabled">{{ t("userPage.enabled") }}</Label><Switch id="user-key-enabled" v-model="enabled" /></div>
    </form>
    <DialogFooter><Button variant="outline" :disabled="saving" @click="emit('update:open', false)">{{ t("common.cancel") }}</Button><Button type="submit" form="user-key-form" :disabled="saving">{{ t("userPage.save") }}</Button></DialogFooter>
  </DialogContent></Dialog>
</template>
