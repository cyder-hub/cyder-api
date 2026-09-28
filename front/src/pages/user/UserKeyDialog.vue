<script setup lang="ts">
import { ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { Textarea } from "@/components/ui/textarea";
import { issueUserKey, updateUserKey } from "@/services/users";
import { isManagerReauthCancelled } from "@/services/managerReauth";
import { toastController } from "@/services/uiFeedback";
import { normalizeError } from "@/utils/error";
import { useProviderStore } from "@/store/providerStore";
import { useModelStore } from "@/store/modelStore";
import { useLogicalModelStore } from "@/store/logicalModelStore";
import type { ApiKeyAction, ApiKeyAclRulePayload, ApiKeyAclRuleScope } from "@/services/types/apiKeys";
import type { UserKeyDetail, UserKeyIssued } from "@/services/types/users";

const props = defineProps<{ open: boolean; userId: number; detail: UserKeyDetail | null }>();
const emit = defineEmits<{ "update:open": [value: boolean]; saved: [issued: UserKeyIssued | null] }>();
const { t } = useI18n();
const providerStore = useProviderStore();
const modelStore = useModelStore();
const logicalStore = useLogicalModelStore();
const targetsLoaded = ref(false);
const saving = ref(false);
const name = ref("");
const description = ref("");
const defaultAction = ref<ApiKeyAction>("ALLOW");
const enabled = ref(true);
const expiresAt = ref("");
type RuleDraft = { effect: ApiKeyAction; target_kind: ApiKeyAclRuleScope; targetId: string; is_enabled: boolean; note: string };
const rules = ref<RuleDraft[]>([]);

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
  defaultAction.value = current?.key.default_action ?? "ALLOW";
  enabled.value = current?.key.is_enabled ?? true;
  expiresAt.value = localInput(current?.key.expires_at ?? null);
  rules.value = (current?.acl_rules ?? []).map((rule) => ({
    effect: rule.effect, target_kind: rule.target_kind,
    targetId: String(rule.provider_id ?? rule.model_id ?? rule.logical_model_id ?? ""),
    is_enabled: rule.is_enabled, note: rule.note ?? "",
  }));
  if (rules.value.length) void loadTargets();
}, { immediate: true });
async function loadTargets() {
  if (targetsLoaded.value) return;
  try {
    await Promise.all([providerStore.fetchProviders(), modelStore.fetchModels(), logicalStore.fetchList()]);
    targetsLoaded.value = true;
  } catch (cause) {
    toastController.error(normalizeError(cause, t("userPage.targetsUnavailable")).message);
  }
}
function addRule() { rules.value.push({ effect: "ALLOW", target_kind: "PROVIDER", targetId: "", is_enabled: true, note: "" }); void loadTargets(); }
function changeScope(rule: RuleDraft, value: ApiKeyAclRuleScope) { rule.target_kind = value; rule.targetId = ""; }
function targetOptions(rule: RuleDraft): { id: number; label: string }[] {
  if (rule.target_kind === "PROVIDER") return providerStore.providers.map((item) => ({ id: item.id, label: item.name }));
  if (rule.target_kind === "MODEL") return modelStore.models.map((item) => ({ id: item.id, label: `${item.provider_name} / ${item.public_name}` }));
  return logicalStore.items.map((item) => ({ id: item.id, label: item.public_name }));
}
function hasCurrentTarget(rule: RuleDraft) { return targetOptions(rule).some((item) => String(item.id) === rule.targetId); }
function payloadRules(): ApiKeyAclRulePayload[] {
  return rules.value.map((rule, index) => {
    if (!/^[1-9]\d*$/.test(rule.targetId) || !Number.isSafeInteger(Number(rule.targetId))) throw new Error(t("userPage.invalidAclTarget"));
    const id = Number(rule.targetId);
    return { rule_order: index + 1, effect: rule.effect, target_kind: rule.target_kind,
      provider_id: rule.target_kind === "PROVIDER" ? id : null,
      model_id: rule.target_kind === "MODEL" ? id : null,
      logical_model_id: rule.target_kind === "LOGICAL_MODEL" ? id : null,
      is_enabled: rule.is_enabled, note: rule.note.trim() || null };
  });
}
async function submit() {
  if (!name.value.trim()) { toastController.error(t("userPage.invalidKeyName")); return; }
  if (description.value.length > 500) { toastController.error(t("userPage.descriptionTooLong")); return; }
  const expiry = expiresAt.value ? new Date(expiresAt.value).getTime() : null;
  if (expiry !== null && (!Number.isFinite(expiry) || expiry < 0)) { toastController.error(t("userPage.invalidExpiry")); return; }
  let acl: ApiKeyAclRulePayload[];
  try { acl = payloadRules(); } catch { toastController.error(t("userPage.invalidAclTarget")); return; }
  const body = { name: name.value, description: description.value || null, default_action: defaultAction.value, is_enabled: enabled.value, expires_at: expiry, acl_rules: acl };
  saving.value = true;
  try {
    if (props.detail) {
      await updateUserKey(props.userId, props.detail.key.id, { ...body, expected_revision: props.detail.key.revision });
      emit("saved", null);
    } else {
      emit("saved", await issueUserKey(props.userId, body));
    }
    emit("update:open", false);
    toastController.success(t(enabled.value ? "userPage.keyEnabledSaved" : "userPage.keyDisabledSaved"));
  } catch (cause) {
    if (!isManagerReauthCancelled(cause)) toastController.error(normalizeError(cause, t("common.unknownError")).message);
  } finally { saving.value = false; }
}
</script>

<template>
  <Dialog :open="open" @update:open="emit('update:open', $event)"><DialogContent :layer="detail ? 'nested' : 'base'" class="sm:max-w-2xl"><DialogHeader><DialogTitle>{{ t(detail ? "userPage.editKey" : "userPage.issueKey") }}</DialogTitle></DialogHeader>
    <form id="user-key-form" class="space-y-4" @submit.prevent="submit">
      <div><Label for="user-key-name">{{ t("userPage.keyName") }}</Label><Input id="user-key-name" v-model="name" required maxlength="120" class="mt-1" /></div>
      <div><Label for="user-key-description">{{ t("userPage.keyDescription") }}</Label><Textarea id="user-key-description" v-model="description" maxlength="500" class="mt-1" /></div>
      <div class="grid gap-4 sm:grid-cols-2">
        <div><Label for="user-key-default">{{ t("userPage.defaultAction") }}</Label><Select v-model="defaultAction"><SelectTrigger id="user-key-default" class="mt-1 w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="ALLOW">{{ t("userPage.allow") }}</SelectItem><SelectItem value="DENY">{{ t("userPage.deny") }}</SelectItem></SelectContent></Select></div>
        <div><Label for="user-key-expiry">{{ t("userPage.expiresAt") }}</Label><Input id="user-key-expiry" v-model="expiresAt" type="datetime-local" class="mt-1" /></div>
      </div>
      <div class="flex items-center justify-between"><Label for="user-key-enabled">{{ t("userPage.enabled") }}</Label><Switch id="user-key-enabled" v-model="enabled" /></div>
      <section class="space-y-3 border-t border-gray-200 pt-4"><div class="flex items-center justify-between"><h3 class="text-sm font-medium">{{ t("userPage.acl") }}</h3><Button type="button" variant="outline" size="sm" @click="addRule">{{ t("userPage.addRule") }}</Button></div>
        <p class="text-xs text-gray-500">{{ t("userPage.aclHelp") }}</p>
        <div v-for="(rule, index) in rules" :key="index" class="grid gap-2 rounded-lg border border-gray-200 p-3 sm:grid-cols-[7rem_10rem_1fr_auto]">
          <Select v-model="rule.effect"><SelectTrigger :aria-label="t('userPage.ruleEffect')"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="ALLOW">{{ t("userPage.allow") }}</SelectItem><SelectItem value="DENY">{{ t("userPage.deny") }}</SelectItem></SelectContent></Select>
          <Select :model-value="rule.target_kind" @update:model-value="changeScope(rule, $event as ApiKeyAclRuleScope)"><SelectTrigger :aria-label="t('userPage.ruleTarget')"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="PROVIDER">{{ t("userPage.provider") }}</SelectItem><SelectItem value="MODEL">{{ t("userPage.model") }}</SelectItem><SelectItem value="LOGICAL_MODEL">{{ t("userPage.logicalModel") }}</SelectItem></SelectContent></Select>
          <Select v-model="rule.targetId"><SelectTrigger :aria-label="t('userPage.chooseTarget')"><SelectValue :placeholder="t('userPage.chooseTarget')" /></SelectTrigger><SelectContent><SelectItem v-for="target in targetOptions(rule)" :key="target.id" :value="String(target.id)">{{ target.label }}</SelectItem><SelectItem v-if="rule.targetId && !hasCurrentTarget(rule)" :value="rule.targetId">{{ t("userPage.unavailableTarget", { id: rule.targetId }) }}</SelectItem></SelectContent></Select>
          <Button type="button" variant="outline" size="sm" @click="rules.splice(index, 1)">{{ t("userPage.removeRule") }}</Button>
          <div class="sm:col-span-4 flex items-center gap-2"><Switch :id="`user-rule-${index}`" v-model="rule.is_enabled" /><Label :for="`user-rule-${index}`">{{ t("userPage.ruleEnabled") }}</Label><Input v-model="rule.note" class="ml-2" :aria-label="t('userPage.ruleNote')" :placeholder="t('userPage.ruleNote')" /></div>
        </div>
      </section>
    </form>
    <DialogFooter><Button variant="outline" :disabled="saving" @click="emit('update:open', false)">{{ t("common.cancel") }}</Button><Button type="submit" form="user-key-form" :disabled="saving">{{ t("userPage.save") }}</Button></DialogFooter>
  </DialogContent></Dialog>
</template>
