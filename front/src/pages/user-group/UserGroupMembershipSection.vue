<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { useMediaQuery } from "@vueuse/core";
import { useAppI18n } from "@/i18n";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { Drawer, DrawerContent, DrawerFooter, DrawerHeader, DrawerTitle } from "@/components/ui/drawer";
import { getUserGroupMembership, listAllUserGroups, replaceUserGroupMembership } from "@/services/userGroups";
import type { UserGroupMembership, UserGroupState } from "@/services/types/userGroups";
import { confirm, toastController } from "@/services/uiFeedback";
import { isRevisionConflict, selectedGroupIds } from "./groupState";

const props = defineProps<{ userId: number }>();
const { t } = useAppI18n();
const isDesktop = useMediaQuery("(min-width: 768px)");
const membership = ref<UserGroupMembership | null>(null);
const groups = ref<UserGroupState[]>([]);
const selected = ref<number[]>([]);
const open = ref(false);
const busy = ref(false);
const loading = ref(true);
const error = ref(false);
let controller: AbortController | null = null;
const entries = computed(() => {
  const known = new Set(groups.value.map((group) => group.id));
  return [
    ...groups.value.map((group) => ({ id: group.id, name: group.name, enabled: group.is_enabled, missing: false })),
    ...(membership.value?.group_ids ?? []).filter((id) => !known.has(id))
      .map((id) => ({ id, name: t("userGroups.unavailableGroup", { id }), enabled: false, missing: true })),
  ];
});
const memberNames = computed(() => entries.value.filter((entry) => membership.value?.group_ids.includes(entry.id)));

async function load(): Promise<void> {
  controller?.abort();
  const current = new AbortController();
  controller = current;
  loading.value = true;
  error.value = false;
  try {
    const [next, nextGroups] = await Promise.all([
      getUserGroupMembership(props.userId, current.signal), listAllUserGroups(current.signal),
    ]);
    if (current.signal.aborted || next.user_id !== props.userId) return;
    membership.value = next;
    groups.value = nextGroups;
  } catch { if (!current.signal.aborted) error.value = true; }
  finally { if (!current.signal.aborted) loading.value = false; }
}
function startEdit(): void {
  selected.value = [...(membership.value?.group_ids ?? [])];
  open.value = true;
}
function toggle(id: number, value: boolean | "indeterminate"): void {
  selected.value = selectedGroupIds(selected.value, id, value === true);
}
async function save(): Promise<void> {
  if (!membership.value || busy.value) return;
  if (entries.value.some((entry) => entry.missing && selected.value.includes(entry.id))) {
    toastController.error(t("userGroups.removeUnavailableMembership"));
    return;
  }
  const accepted = await confirm({ title: t("userGroups.membershipConfirm"),
    description: t("userGroups.membershipImpact"), confirmText: t("userGroups.saveMembership") });
  if (!accepted) return;
  busy.value = true;
  try {
    membership.value = await replaceUserGroupMembership(props.userId, membership.value.access_revision, selected.value);
    open.value = false;
    toastController.success(t("userGroups.membershipSaved"));
  } catch (cause) {
    if (isRevisionConflict(cause)) {
      open.value = false;
      await load();
      toastController.warn(t("userGroups.conflict"));
    } else toastController.error(t("userGroups.membershipFailed"));
  } finally { busy.value = false; }
}
watch(() => props.userId, () => { membership.value = null; groups.value = []; open.value = false; void load(); });
onMounted(() => { void load(); });
onBeforeUnmount(() => { controller?.abort(); });
</script>

<template>
  <section class="space-y-3 rounded-xl border border-gray-200 p-4 sm:p-5">
    <div class="flex flex-wrap items-center justify-between gap-3"><div><h2 class="text-base font-semibold text-gray-900">{{ t("userGroups.membershipTitle") }}</h2><p class="mt-1 text-xs text-gray-500">{{ t("userGroups.membershipHelp") }}</p></div><Button variant="outline" :disabled="loading || error" @click="startEdit">{{ t("userGroups.editMembership") }}</Button></div>
    <p v-if="loading" class="text-sm text-gray-500">{{ t("common.loading") }}</p>
    <div v-else-if="error" class="flex items-center gap-2 text-sm text-red-700"><span>{{ t("userGroups.loadFailed") }}</span><Button variant="outline" size="sm" @click="load">{{ t("common.retry") }}</Button></div>
    <p v-else-if="memberNames.length === 0" class="text-sm text-gray-500">{{ t("userGroups.noMembership") }}</p>
    <div v-else class="flex flex-wrap gap-2"><Badge v-for="entry in memberNames" :key="entry.id" :variant="entry.enabled ? 'secondary' : 'outline'">{{ entry.name }}<span v-if="!entry.enabled" class="ml-1">· {{ t(entry.missing ? 'userGroups.unavailable' : 'userGroups.disabled') }}</span></Badge></div>
    <Drawer v-model:open="open" :direction="isDesktop ? 'right' : 'bottom'"><DrawerContent class="flex max-h-[90dvh] flex-col p-0 md:max-h-dvh"><DrawerHeader class="shrink-0 border-b border-gray-200 px-4 py-4 text-left sm:px-6"><DrawerTitle>{{ t("userGroups.editMembership") }}</DrawerTitle></DrawerHeader>
      <div class="min-h-0 flex-1 space-y-2 overflow-y-auto px-4 py-5 sm:px-6"><p class="pb-2 text-xs text-gray-500">{{ t("userGroups.membershipImpact") }}</p><p v-if="entries.length === 0" class="text-sm text-gray-500">{{ t("userGroups.empty") }}</p>
        <div v-for="entry in entries" :key="entry.id" class="flex items-center gap-3 border-b border-gray-100 py-3"><Checkbox :id="`member-group-${entry.id}`" :model-value="selected.includes(entry.id)" @update:model-value="toggle(entry.id, $event)" /><label :for="`member-group-${entry.id}`" class="min-w-0 flex-1 text-sm text-gray-900">{{ entry.name }}<span v-if="!entry.enabled" class="ml-2 text-xs text-gray-500">{{ t(entry.missing ? 'userGroups.unavailable' : 'userGroups.disabled') }}</span></label></div>
      </div><DrawerFooter class="shrink-0 flex-row justify-end gap-2 border-t border-gray-100 bg-white px-4 py-3 sm:px-6 [padding-bottom:max(0.75rem,env(safe-area-inset-bottom))]"><Button variant="ghost" :disabled="busy" @click="open = false">{{ t("common.cancel") }}</Button><Button :disabled="busy" @click="save">{{ t("userGroups.saveMembership") }}</Button></DrawerFooter>
    </DrawerContent></Drawer>
  </section>
</template>
