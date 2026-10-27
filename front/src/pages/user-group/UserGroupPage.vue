<script setup lang="ts">
import HelpHint from "@/components/HelpHint.vue";
import { onBeforeUnmount, onMounted, ref } from "vue";
import { useAppI18n } from "@/i18n";
import CrudPageLayout from "@/components/CrudPageLayout.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Pagination, PaginationContent, PaginationEllipsis, PaginationFirst, PaginationItem, PaginationLast, PaginationNext, PaginationPrevious } from "@/components/ui/pagination";
import { getProviderSummaryList } from "@/services/providers";
import { getModelSummaryList } from "@/services/models";
import { getLogicalModelList } from "@/services/logicalModels";
import {
  createUserGroup, deleteUserGroup, getDefaultUserGroup, getUserGroup,
  listUserGroups, setDefaultUserGroup, updateUserGroup,
} from "@/services/userGroups";
import type { DefaultUserGroupPolicy, GroupDraft, GroupTargetOption, UserGroup, UserGroupPage, UserGroupState } from "@/services/types/userGroups";
import { confirm, toastController } from "@/services/uiFeedback";
import { normalizeError } from "@/utils/error";
import { isRevisionConflict } from "./groupState";
import UserGroupEditor from "./UserGroupEditor.vue";
import UserManagementTabs from "@/pages/user/UserManagementTabs.vue";
import GroupMemberPicker from "./GroupMemberPicker.vue";
import { currentAccountGeneration } from "@/services/accountScope";

const { t } = useAppI18n();
const PAGE_SIZE = 25;
const page = ref(1);
const data = ref<UserGroupPage>({ groups: [], total: 0 });
const policy = ref<DefaultUserGroupPolicy | null>(null);
const defaultName = ref("");
const options = ref<GroupTargetOption[]>([]);
const loading = ref(true);
const busy = ref(false);
const error = ref<string | null>(null);
const editorOpen = ref(false);
const editing = ref<UserGroup | null>(null);
let controller: AbortController | null = null;
const generation = currentAccountGeneration();
let disposed = false;
const isCurrent = () => !disposed && generation === currentAccountGeneration();

async function load(): Promise<void> {
  if (!isCurrent()) return;
  controller?.abort();
  const current = new AbortController();
  controller = current;
  loading.value = true;
  error.value = null;
  try {
    const [groups, nextPolicy] = await Promise.all([
      listUserGroups(PAGE_SIZE, (page.value - 1) * PAGE_SIZE, current.signal),
      getDefaultUserGroup(current.signal),
    ]);
    if (current.signal.aborted || !isCurrent()) return;
    data.value = groups;
    policy.value = nextPolicy;
    defaultName.value = t("userGroups.noDefault");
    if (nextPolicy.default_group_id !== null) {
      defaultName.value = groups.groups.find((item) => item.id === nextPolicy.default_group_id)?.name
        ?? t("userGroups.unavailableGroup", { id: nextPolicy.default_group_id });
      if (!groups.groups.some((item) => item.id === nextPolicy.default_group_id)) {
        try {
          const defaultGroup = await getUserGroup(nextPolicy.default_group_id, current.signal);
          if (!current.signal.aborted && isCurrent()) defaultName.value = defaultGroup.state.name;
        } catch { /* Keep explicit unavailable label. */ }
      }
    }
  } catch (cause) {
    if (!current.signal.aborted && isCurrent()) error.value = normalizeError(cause, t("common.unknownError")).message;
  } finally {
    if (!current.signal.aborted && isCurrent()) loading.value = false;
  }
}

async function loadTargets(): Promise<void> {
  const [providers, models, logical] = await Promise.all([
    getProviderSummaryList(), getModelSummaryList(), getLogicalModelList(),
  ]);
  if (!isCurrent()) return;
  const providerNames = new Map(providers.map((item) => [item.id, item.name]));
  const providerEnabled = new Map(providers.map((item) => [item.id, item.is_enabled]));
  const modelEnabled = new Map(models.map((item) => [item.id, item.is_enabled && providerEnabled.get(item.provider_id) === true]));
  options.value = [
    ...providers.map((item) => ({ kind: "PROVIDER" as const, id: item.id, label: item.name, is_enabled: item.is_enabled })),
    ...models.map((item) => ({ kind: "MODEL" as const, id: item.id,
      label: `${providerNames.get(item.provider_id) ?? t("userGroups.unavailableProvider")} / ${item.public_name}`,
      is_enabled: modelEnabled.get(item.id) === true })),
    ...logical.map((item) => ({ kind: "LOGICAL_MODEL" as const, id: item.id,
      label: item.public_name, is_enabled: item.is_enabled && modelEnabled.get(item.target_model_id) === true })),
  ];
}

async function create(): Promise<void> {
  editing.value = null;
  try { await loadTargets(); if (isCurrent()) editorOpen.value = true; }
  catch { if (isCurrent()) toastController.error(t("userGroups.targetLoadFailed")); }
}

async function edit(group: UserGroupState): Promise<void> {
  try {
    const [detail] = await Promise.all([getUserGroup(group.id), loadTargets()]);
    if (!isCurrent()) return;
    editing.value = detail;
    editorOpen.value = true;
  } catch { if (isCurrent()) toastController.error(t("userGroups.loadFailed")); }
}

async function save(draft: GroupDraft): Promise<void> {
  if (busy.value || !isCurrent()) return;
  const current = editing.value;
  if (current && current.state.is_enabled && !draft.is_enabled) {
    try { policy.value = await getDefaultUserGroup(); }
    catch { if (isCurrent()) toastController.error(t("userGroups.loadFailed")); return; }
    if (!isCurrent()) return;
    const isDefault = policy.value.default_group_id === current.state.id;
    const accepted = await confirm({
      title: t("userGroups.disableConfirm"),
      description: t(isDefault ? "userGroups.disableDefaultImpact" : "userGroups.disableImpact"),
      confirmText: t("userGroups.disable"),
    });
    if (!accepted || !isCurrent()) return;
  }
  if (!isCurrent()) return;
  busy.value = true;
  try {
    if (current) await updateUserGroup(current.state.id, current.state.revision, draft);
    else await createUserGroup(draft);
    if (!isCurrent()) return;
    editorOpen.value = false;
    toastController.success(t("userGroups.saved"));
    await load();
  } catch (cause) {
    if (!isCurrent()) return;
    if (isRevisionConflict(cause) && current) {
      editorOpen.value = false;
      await load();
      if (!isCurrent()) return;
      toastController.warn(t("userGroups.conflict"));
    } else toastController.error(normalizeError(cause, t("userGroups.saveFailed")).message);
  } finally { busy.value = false; }
}

async function changeDefault(groupId: number | null): Promise<void> {
  if (!policy.value || busy.value || !isCurrent() || policy.value.default_group_id === groupId) return;
  if (groupId === null) {
    const accepted = await confirm({ title: t("userGroups.clearDefaultConfirm"),
      description: t("userGroups.clearDefaultImpact"), confirmText: t("userGroups.clearDefault") });
    if (!accepted || !isCurrent()) return;
  }
  if (!isCurrent()) return;
  busy.value = true;
  try {
    policy.value = await setDefaultUserGroup(policy.value.revision, groupId);
    if (!isCurrent()) return;
    toastController.success(t("userGroups.defaultSaved"));
    await load();
  } catch (cause) {
    if (!isCurrent()) return;
    if (isRevisionConflict(cause)) { await load(); if (isCurrent()) toastController.warn(t("userGroups.conflict")); }
    else toastController.error(normalizeError(cause, t("userGroups.saveFailed")).message);
  } finally { busy.value = false; }
}

async function remove(group: UserGroupState): Promise<void> {
  if (busy.value || !isCurrent()) return;
  try { policy.value = await getDefaultUserGroup(); }
  catch { if (isCurrent()) toastController.error(t("userGroups.loadFailed")); return; }
  if (!isCurrent()) return;
  const isDefault = policy.value.default_group_id === group.id;
  const accepted = await confirm({ title: t("userGroups.deleteConfirm", { name: group.name }),
    description: t(isDefault ? "userGroups.deleteDefaultImpact" : "userGroups.deleteImpact"),
    confirmText: t("userGroups.delete") });
  if (!accepted || !isCurrent()) return;
  busy.value = true;
  try {
    await deleteUserGroup(group.id, group.revision);
    if (!isCurrent()) return;
    toastController.success(t("userGroups.deleted"));
    if (data.value.groups.length === 1 && page.value > 1) page.value -= 1;
    await load();
  } catch (cause) {
    if (!isCurrent()) return;
    if (isRevisionConflict(cause)) { await load(); if (isCurrent()) toastController.warn(t("userGroups.conflict")); }
    else toastController.error(normalizeError(cause, t("userGroups.deleteFailed")).message);
  } finally { busy.value = false; }
}

function changePage(next: number): void { page.value = next; void load(); }
onMounted(() => { void load(); });
onBeforeUnmount(() => { disposed = true; controller?.abort(); editing.value = null; editorOpen.value = false; });
</script>

<template>
  <CrudPageLayout :title="t('userGroups.title')" :loading="loading" :error="error">
    <template #actions><Button variant="outline" @click="create">{{ t("userGroups.create") }}</Button></template>
    <template #navigation><UserManagementTabs model-value="groups" /></template>
    <template #error="{ error: message }"><div role="alert" class="space-y-3 text-sm text-red-700"><p>{{ message }}</p><Button variant="outline" @click="load">{{ t("common.retry") }}</Button></div></template>
    <div class="space-y-5">
      <div class="border-b border-gray-100 pb-4 text-sm">
        <p class="font-medium text-gray-900">{{ t("userGroups.currentDefault") }}: {{ defaultName }}</p>
        <HelpHint :label="$t('common.details')" :content="t('userGroups.defaultHelp')" />
      </div>
      <p v-if="data.total === 0" class="py-10 text-center text-sm text-gray-500">{{ t("userGroups.empty") }}</p>
      <div v-for="group in data.groups" :key="group.id" class="flex flex-col gap-3 border-b border-gray-100 pb-4 sm:flex-row sm:items-center sm:justify-between">
        <div class="min-w-0 space-y-1"><div class="flex flex-wrap items-center gap-2"><p class="truncate text-sm font-medium text-gray-900">{{ group.name }}</p><Badge v-if="policy?.default_group_id === group.id" variant="secondary">{{ t("userGroups.defaultBadge") }}</Badge><Badge v-if="!group.is_enabled" variant="outline">{{ t("userGroups.disabled") }}</Badge></div><p v-if="group.description" class="text-xs text-gray-500">{{ group.description }}</p><p class="text-xs text-gray-500">{{ t("userGroups.defaultAction") }}: {{ t(group.default_action === 'DENY' ? 'userGroups.deny' : 'userGroups.allow') }}</p></div>
        <div class="flex shrink-0 flex-wrap gap-2">
          <Button variant="outline" size="sm" :disabled="busy" @click="edit(group)">{{ t("userGroups.edit") }}</Button>
          <Button v-if="policy?.default_group_id === group.id" variant="ghost" size="sm" :disabled="busy" @click="changeDefault(null)">{{ t("userGroups.clearDefault") }}</Button>
          <Button v-else-if="group.is_enabled" variant="ghost" size="sm" :disabled="busy" @click="changeDefault(group.id)">{{ t("userGroups.setDefault") }}</Button>
          <Button variant="ghost" size="sm" class="text-red-600" :disabled="busy" @click="remove(group)">{{ t("userGroups.delete") }}</Button>
        </div>
      </div>
      <Pagination v-if="data.total > PAGE_SIZE" v-slot="{ page: current }" :total="data.total" :items-per-page="PAGE_SIZE" :page="page" :sibling-count="1" show-edges @update:page="changePage">
        <PaginationContent v-slot="{ items }"><PaginationFirst /><PaginationPrevious /><template v-for="(item, index) in items" :key="index"><PaginationItem v-if="item.type === 'page'" :value="item.value" :is-active="item.value === current">{{ item.value }}</PaginationItem><PaginationEllipsis v-else :index="index" /></template><PaginationNext /><PaginationLast /></PaginationContent>
      </Pagination>
      <GroupMemberPicker />
    </div>
    <template #modals><UserGroupEditor v-model:open="editorOpen" :group="editing" :options="options" :busy="busy" @save="save" /></template>
  </CrudPageLayout>
</template>
