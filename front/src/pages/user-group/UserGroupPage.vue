<script setup lang="ts">
import HelpHint from "@/components/HelpHint.vue";
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { Plus, Shield, Star } from "lucide-vue-next";
import { useAppI18n } from "@/i18n";
import CrudPageLayout from "@/components/CrudPageLayout.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Pagination, PaginationContent, PaginationEllipsis, PaginationFirst, PaginationItem, PaginationLast, PaginationNext, PaginationPrevious } from "@/components/ui/pagination";
import { Skeleton } from "@/components/ui/skeleton";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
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
import GroupMemberPicker from "./GroupMemberPicker.vue";
import { currentAccountGeneration } from "@/services/accountScope";

const props = withDefaults(defineProps<{ embedded?: boolean }>(), { embedded: false });
const { t } = useAppI18n();
const PAGE_SIZE = 25;
const page = ref(1);
const data = ref<UserGroupPage>({ groups: [], total: 0 });
const policy = ref<DefaultUserGroupPolicy | null>(null);
const defaultName = ref("");
const options = ref<GroupTargetOption[]>([]);
const loading = ref(true);
const hasLoaded = ref(false);
const busy = ref(false);
const error = ref<string | null>(null);
const editorOpen = ref(false);
const editing = ref<UserGroup | null>(null);
let controller: AbortController | null = null;
const generation = currentAccountGeneration();
let disposed = false;
const isCurrent = () => !disposed && generation === currentAccountGeneration();
const isInitialLoading = computed(() => loading.value && !hasLoaded.value);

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
    hasLoaded.value = true;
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
defineExpose({ create });
onMounted(() => { void load(); });
onBeforeUnmount(() => { disposed = true; controller?.abort(); editing.value = null; editorOpen.value = false; });
</script>

<template>
  <component
    :is="props.embedded ? 'div' : CrudPageLayout"
    v-bind="props.embedded ? { class: 'space-y-4' } : { title: t('userGroups.title'), loading: isInitialLoading, error }"
  >
    <template v-if="!props.embedded" #actions>
      <Button class="w-full sm:w-auto" @click="create">
        <Plus class="h-4 w-4" />{{ t("userGroups.create") }}
      </Button>
    </template>

    <div v-if="props.embedded && isInitialLoading" class="space-y-4">
      <div class="rounded-xl border border-gray-200/80 bg-white p-4">
        <Skeleton class="h-5 w-52" />
      </div>
      <div class="overflow-hidden rounded-xl border border-gray-200/80 bg-white">
        <div class="grid grid-cols-4 gap-4 border-b border-gray-200/80 bg-gray-50/80 px-4 py-3">
          <Skeleton v-for="i in 4" :key="i" class="h-3.5 w-20" />
        </div>
        <div class="divide-y divide-gray-100">
          <div v-for="i in 4" :key="i" class="grid grid-cols-4 items-center gap-4 px-4 py-3.5">
            <Skeleton class="h-4 w-36" />
            <Skeleton class="h-5 w-16 rounded-md" />
            <Skeleton class="h-5 w-20 rounded-full" />
            <Skeleton class="ml-auto h-7 w-24" />
          </div>
        </div>
      </div>
    </div>

    <div
      v-else-if="props.embedded && error"
      role="alert"
      class="rounded-xl border border-red-200 bg-red-50 px-4 py-4 text-sm text-red-700"
    >
      <p>{{ error }}</p>
      <Button class="mt-3" variant="outline" size="sm" @click="load">{{ t("common.retry") }}</Button>
    </div>

    <div v-else class="space-y-4">
      <section class="flex flex-col gap-3 rounded-xl border border-gray-200/80 bg-white px-4 py-3.5 sm:flex-row sm:items-center sm:justify-between">
        <div class="flex flex-wrap items-center gap-2 text-sm">
          <Star class="h-4 w-4 shrink-0 text-gray-400" />
          <span class="font-medium text-gray-700">{{ t("userGroups.currentDefault") }}</span>
          <HelpHint :label="$t('common.details')" :content="t('userGroups.defaultHelp')" />
          <Badge
            v-if="policy?.default_group_id !== null"
            variant="outline"
            class="border-gray-200/80 bg-gray-50 font-medium text-gray-900"
          >
            {{ defaultName }}
          </Badge>
          <span v-else class="text-xs text-gray-500">{{ defaultName }}</span>
        </div>
        <Button
          v-if="policy?.default_group_id !== null"
          variant="ghost"
          size="sm"
          class="h-8 self-start px-2.5 text-xs text-gray-600 hover:text-gray-900 sm:self-auto"
          :disabled="busy"
          @click="changeDefault(null)"
        >
          {{ t("userGroups.clearDefault") }}
        </Button>
      </section>

      <div
        v-if="data.total === 0"
        class="flex flex-col items-center justify-center rounded-xl border border-dashed border-gray-200 bg-white py-16 text-center"
      >
        <Shield class="h-9 w-9 stroke-1 text-gray-400" />
        <p class="mt-3 text-sm font-medium text-gray-600">{{ t("userGroups.empty") }}</p>
      </div>

      <template v-else>
        <div
          class="grid grid-cols-1 gap-3 md:hidden"
          :class="{ 'opacity-60 transition-opacity': loading }"
        >
          <article
            v-for="group in data.groups"
            :key="group.id"
            class="rounded-xl border border-gray-200/80 bg-white p-4"
          >
            <div class="flex items-start justify-between gap-3">
              <div class="min-w-0">
                <Button
                  variant="link"
                  class="h-auto max-w-full truncate p-0 text-left font-semibold text-gray-900 sm:h-auto"
                  :disabled="busy"
                  @click="edit(group)"
                >
                  {{ group.name }}
                </Button>
                <p v-if="group.description" class="mt-0.5 line-clamp-2 text-xs text-gray-500">
                  {{ group.description }}
                </p>
              </div>
              <Badge
                :class="
                  group.is_enabled
                    ? 'border-emerald-200 bg-emerald-50 text-emerald-700'
                    : 'border-gray-200 bg-gray-100 text-gray-500'
                "
                class="shrink-0 gap-1.5 font-medium"
              >
                <span
                  class="h-1.5 w-1.5 shrink-0 rounded-full"
                  :class="group.is_enabled ? 'bg-emerald-500' : 'bg-gray-400'"
                />
                {{ t(group.is_enabled ? "userGroups.enabled" : "userGroups.disabled") }}
              </Badge>
            </div>
            <div class="mt-2.5 flex flex-wrap items-center gap-1.5">
              <Badge
                variant="outline"
                :class="
                  group.default_action === 'ALLOW'
                    ? 'border-emerald-200 bg-emerald-50/60 text-emerald-700'
                    : 'border-gray-200/80 bg-gray-50/80 text-gray-700'
                "
                class="text-[11px] font-medium"
              >
                {{ t("userGroups.defaultAction") }}: {{ t(group.default_action === "DENY" ? "userGroups.deny" : "userGroups.allow") }}
              </Badge>
              <Badge
                v-if="policy?.default_group_id === group.id"
                variant="outline"
                class="border-gray-900/15 bg-gray-900 text-[11px] font-medium text-white"
              >
                {{ t("userGroups.defaultBadge") }}
              </Badge>
            </div>
            <div class="mt-3 flex flex-wrap items-center gap-2 border-t border-gray-100 pt-3">
              <Button variant="outline" size="sm" :disabled="busy" @click="edit(group)">
                {{ t("userGroups.edit") }}
              </Button>
              <Button
                v-if="policy?.default_group_id === group.id"
                variant="ghost"
                size="sm"
                :disabled="busy"
                @click="changeDefault(null)"
              >
                {{ t("userGroups.clearDefault") }}
              </Button>
              <Button
                v-else-if="group.is_enabled"
                variant="ghost"
                size="sm"
                :disabled="busy"
                @click="changeDefault(group.id)"
              >
                {{ t("userGroups.setDefault") }}
              </Button>
              <Button
                variant="ghost"
                size="sm"
                class="ml-auto text-red-600 hover:text-red-700"
                :disabled="busy"
                @click="remove(group)"
              >
                {{ t("userGroups.delete") }}
              </Button>
            </div>
          </article>
        </div>

        <div
          class="hidden overflow-hidden rounded-xl border border-gray-200/80 bg-white md:block"
          :class="{ 'opacity-60 transition-opacity': loading }"
        >
          <Table scroll>
            <TableHeader sticky>
              <TableRow class="border-b border-gray-200/80 bg-gray-50/80 hover:bg-gray-50/80">
                <TableHead class="text-xs font-medium text-gray-500">{{ t("userGroups.name") }}</TableHead>
                <TableHead class="text-xs font-medium text-gray-500">{{ t("userGroups.defaultAction") }}</TableHead>
                <TableHead class="text-xs font-medium text-gray-500">{{ t("userPage.status") }}</TableHead>
                <TableHead class="text-right text-xs font-medium text-gray-500">{{ t("common.actions") }}</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              <TableRow
                v-for="group in data.groups"
                :key="group.id"
                class="border-b border-gray-100 transition-colors hover:bg-gray-50/70"
              >
                <TableCell class="max-w-md whitespace-normal">
                  <div class="min-w-0">
                    <div class="flex flex-wrap items-center gap-2">
                      <Button
                        variant="link"
                        class="h-auto max-w-full truncate p-0 text-left font-medium text-gray-900 sm:h-auto"
                        :disabled="busy"
                        @click="edit(group)"
                      >
                        {{ group.name }}
                      </Button>
                      <Badge
                        v-if="policy?.default_group_id === group.id"
                        variant="outline"
                        class="border-gray-900/15 bg-gray-900 px-1.5 py-0 text-[11px] font-medium text-white"
                      >
                        {{ t("userGroups.defaultBadge") }}
                      </Badge>
                    </div>
                    <p v-if="group.description" class="mt-0.5 line-clamp-1 text-xs text-gray-500">
                      {{ group.description }}
                    </p>
                  </div>
                </TableCell>
                <TableCell>
                  <Badge
                    variant="outline"
                    :class="
                      group.default_action === 'ALLOW'
                        ? 'border-emerald-200 bg-emerald-50/60 text-emerald-700'
                        : 'border-gray-200/80 bg-gray-50/80 text-gray-700'
                    "
                    class="font-medium"
                  >
                    {{ t(group.default_action === "DENY" ? "userGroups.deny" : "userGroups.allow") }}
                  </Badge>
                </TableCell>
                <TableCell>
                  <Badge
                    :class="
                      group.is_enabled
                        ? 'border-emerald-200 bg-emerald-50 text-emerald-700'
                        : 'border-gray-200 bg-gray-100 text-gray-500'
                    "
                    class="gap-1.5 font-medium"
                  >
                    <span
                      class="h-1.5 w-1.5 shrink-0 rounded-full"
                      :class="group.is_enabled ? 'bg-emerald-500' : 'bg-gray-400'"
                    />
                    {{ t(group.is_enabled ? "userGroups.enabled" : "userGroups.disabled") }}
                  </Badge>
                </TableCell>
                <TableCell>
                  <div class="flex justify-end gap-1">
                    <Button
                      variant="ghost"
                      size="sm"
                      class="h-8 px-2.5 text-xs text-gray-700 hover:text-gray-950"
                      :disabled="busy"
                      @click="edit(group)"
                    >
                      {{ t("userGroups.edit") }}
                    </Button>
                    <Button
                      v-if="policy?.default_group_id === group.id"
                      variant="ghost"
                      size="sm"
                      class="h-8 px-2.5 text-xs text-gray-600 hover:text-gray-900"
                      :disabled="busy"
                      @click="changeDefault(null)"
                    >
                      {{ t("userGroups.clearDefault") }}
                    </Button>
                    <Button
                      v-else-if="group.is_enabled"
                      variant="ghost"
                      size="sm"
                      class="h-8 px-2.5 text-xs text-gray-600 hover:text-gray-900"
                      :disabled="busy"
                      @click="changeDefault(group.id)"
                    >
                      {{ t("userGroups.setDefault") }}
                    </Button>
                    <Button
                      variant="ghost"
                      size="sm"
                      class="h-8 px-2.5 text-xs text-red-600 hover:text-red-700"
                      :disabled="busy"
                      @click="remove(group)"
                    >
                      {{ t("userGroups.delete") }}
                    </Button>
                  </div>
                </TableCell>
              </TableRow>
            </TableBody>
          </Table>
        </div>

        <Pagination
          v-if="data.total > PAGE_SIZE"
          v-slot="{ page: current }"
          :total="data.total"
          :items-per-page="PAGE_SIZE"
          :page="page"
          :sibling-count="1"
          show-edges
          @update:page="changePage"
        >
          <PaginationContent v-slot="{ items }">
            <PaginationFirst />
            <PaginationPrevious />
            <template v-for="(item, index) in items" :key="index">
              <PaginationItem v-if="item.type === 'page'" :value="item.value" :is-active="item.value === current">
                {{ item.value }}
              </PaginationItem>
              <PaginationEllipsis v-else :index="index" />
            </template>
            <PaginationNext />
            <PaginationLast />
          </PaginationContent>
        </Pagination>
      </template>

      <GroupMemberPicker />
    </div>

    <UserGroupEditor v-model:open="editorOpen" :group="editing" :options="options" :busy="busy" @save="save" />
  </component>
</template>
