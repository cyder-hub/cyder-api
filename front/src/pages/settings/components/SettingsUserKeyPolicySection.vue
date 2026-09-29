<script setup lang="ts">
import { onMounted, ref } from "vue";
import { useAppI18n } from "@/i18n";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { getUserKeyPolicy, updateUserKeyPolicy } from "@/services/userKeyPolicy";
import type { UserKeyPolicy } from "@/services/types/userGroups";
import { confirm, toastController } from "@/services/uiFeedback";
import { isRevisionConflict, parseKeyLimit } from "@/pages/user-group/groupState";

const { t } = useAppI18n();
const policy = ref<UserKeyPolicy | null>(null);
const draft = ref("");
const loading = ref(true);
const busy = ref(false);
const error = ref(false);
const invalid = ref(false);

async function load(): Promise<void> {
  loading.value = true;
  error.value = false;
  try {
    policy.value = await getUserKeyPolicy();
    draft.value = String(policy.value.max_keys_per_user);
    invalid.value = false;
  } catch { error.value = true; }
  finally { loading.value = false; }
}

async function save(): Promise<void> {
  if (!policy.value || busy.value) return;
  const limit = parseKeyLimit(draft.value);
  invalid.value = limit === null;
  if (limit === null || limit === policy.value.max_keys_per_user) return;
  const accepted = await confirm({ title: t("userKeyPolicy.confirm"),
    description: t("userKeyPolicy.impact"), confirmText: t("userKeyPolicy.save") });
  if (!accepted) return;
  busy.value = true;
  try {
    policy.value = await updateUserKeyPolicy(policy.value.revision, limit);
    draft.value = String(policy.value.max_keys_per_user);
    toastController.success(t("userKeyPolicy.saved"));
  } catch (cause) {
    if (isRevisionConflict(cause)) { await load(); toastController.warn(t("userKeyPolicy.conflict")); }
    else toastController.error(t("userKeyPolicy.saveFailed"));
  } finally { busy.value = false; }
}
onMounted(() => { void load(); });
</script>

<template>
  <section id="user-key-policy" class="space-y-4 border-t border-gray-100 pt-6">
    <div><h2 class="text-base font-semibold text-gray-900">{{ t("userKeyPolicy.title") }}</h2><p class="mt-1 text-sm text-gray-500">{{ t("userKeyPolicy.impact") }}</p></div>
    <p v-if="loading" class="text-sm text-gray-500">{{ t("common.loading") }}</p>
    <div v-else-if="error" class="flex items-center gap-2 text-sm text-red-700"><span>{{ t("userKeyPolicy.loadFailed") }}</span><Button variant="outline" size="sm" @click="load">{{ t("common.retry") }}</Button></div>
    <div v-else-if="policy" class="space-y-3">
      <p class="text-xs text-gray-500">{{ t("userKeyPolicy.current", { count: policy.max_keys_per_user }) }} · {{ t("userKeyPolicy.default", { count: 5 }) }}</p>
      <div class="flex flex-col gap-3 sm:flex-row sm:items-end"><div class="w-full max-w-xs space-y-2"><Label for="user-key-limit">{{ t("userKeyPolicy.limit") }}</Label><Input id="user-key-limit" v-model="draft" type="number" min="1" max="2147483647" step="1" inputmode="numeric" class="w-full" /></div><Button :disabled="busy" @click="save">{{ t("userKeyPolicy.save") }}</Button></div>
      <p v-if="invalid" role="alert" class="text-sm text-red-700">{{ t("userKeyPolicy.invalid") }}</p>
    </div>
  </section>
</template>
