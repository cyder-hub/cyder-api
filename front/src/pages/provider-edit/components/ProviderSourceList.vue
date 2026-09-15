<template>
  <section class="space-y-4 rounded-xl border border-gray-200 bg-white p-4 sm:p-5">
    <div class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
      <SectionHeader
        :title="$t('providerEditPage.sources.title')"
        :help="$t('providerEditPage.sources.description')"
        :help-label="$t('providerEditPage.sources.title')"
      />
      <Button
        v-if="editingData.id"
        class="w-full sm:w-auto"
        @click="openCreate"
      >
        <Plus class="mr-1.5 h-4 w-4" />
        {{ $t("providerEditPage.sources.add") }}
      </Button>
    </div>

    <div
      v-if="!editingData.id"
      class="rounded-lg border border-dashed border-gray-200 bg-gray-50/60 px-4 py-6 text-sm leading-6 text-gray-500"
    >
      {{ $t("providerEditPage.sources.createHint") }}
    </div>

    <div
      v-else-if="editingData.upstream_sources.length === 0"
      class="flex flex-col items-center justify-center rounded-lg border border-dashed border-amber-200 bg-amber-50/60 px-4 py-10 text-center"
    >
      <Network class="h-8 w-8 stroke-1 text-amber-600" />
      <p class="mt-3 text-sm font-medium text-amber-900">
        {{ $t("providerEditPage.sources.zeroWarning") }}
      </p>
      <p class="mt-1 max-w-md text-xs leading-5 text-amber-800/80">
        {{ $t("providerEditPage.sources.zeroDescription") }}
      </p>
      <Button variant="outline" class="mt-4" @click="openCreate">
        <Plus class="mr-1.5 h-4 w-4" />
        {{ $t("providerEditPage.sources.add") }}
      </Button>
    </div>

    <template v-else>
      <div class="hidden overflow-hidden rounded-lg border border-gray-200 md:block">
        <Table scroll container-class="h-auto max-h-[32rem]">
          <TableHeader sticky>
            <TableRow class="bg-gray-50/80 hover:bg-gray-50/80">
              <TableHead class="text-xs font-medium uppercase tracking-wider text-gray-500">
                {{ $t("providerEditPage.sources.table.profile") }}
              </TableHead>
              <TableHead class="text-xs font-medium uppercase tracking-wider text-gray-500">
                {{ $t("providerEditPage.sources.table.baseUrl") }}
              </TableHead>
              <TableHead class="text-xs font-medium uppercase tracking-wider text-gray-500">
                {{ $t("providerEditPage.sources.table.reportedCost") }}
              </TableHead>
              <TableHead class="text-xs font-medium uppercase tracking-wider text-gray-500">
                {{ $t("providerEditPage.sources.table.state") }}
              </TableHead>
              <TableHead class="text-right text-xs font-medium uppercase tracking-wider text-gray-500">
                {{ $t("common.actions") }}
              </TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            <TableRow
              v-for="source in editingData.upstream_sources"
              :id="costSourceAnchor(source.id)"
              :key="source.id"
              :data-cost-source-id="source.id"
              tabindex="-1"
              class="scroll-mt-24 focus-visible:bg-amber-50/70 focus-visible:outline-none"
            >
              <TableCell>
                <Badge variant="outline">{{ sourceProfileLabel(source.profile_type) }}</Badge>
              </TableCell>
              <TableCell class="max-w-[22rem]">
                <div class="flex min-w-0 items-center gap-2">
                  <span class="block truncate font-mono text-xs text-gray-700" :title="source.base_url">
                    {{ source.base_url }}
                  </span>
                  <Badge v-if="source.base_url_is_default" variant="secondary" class="shrink-0 font-mono text-[9px]">
                    {{ $t("providerEditPage.sources.officialDefault") }}
                  </Badge>
                </div>
              </TableCell>
              <TableCell>
                <Badge variant="secondary" class="font-mono text-[10px]" :title="source.reported_cost_profile">
                  {{ reportedCostProfileLabel(source.reported_cost_profile) }}
                </Badge>
              </TableCell>
              <TableCell>
                <div class="flex items-center gap-2">
                  <Switch
                    :model-value="source.is_enabled"
                    :disabled="isBusy(source.id)"
                    :aria-label="source.is_enabled ? $t('providerEditPage.sources.disableAction') : $t('providerEditPage.sources.enableAction')"
                    @update:model-value="(enabled) => enabled !== source.is_enabled && toggleEnabled(source)"
                  />
                  <Badge v-if="source.is_default" class="border-gray-900 bg-gray-900 font-mono text-[10px] text-white hover:bg-gray-900">
                    {{ $t("providerEditPage.sources.default") }}
                  </Badge>
                  <Badge
                    v-if="sourceRuntime(source.id)"
                    :class="runtimeBadgeClass(sourceRuntime(source.id)?.runtime_level ?? 'no_traffic')"
                    class="font-mono text-[10px]"
                  >
                    {{ runtimeLevelLabel(sourceRuntime(source.id)?.runtime_level ?? "no_traffic") }}
                  </Badge>
                </div>
              </TableCell>
              <TableCell class="text-right">
                <div class="flex items-center justify-end gap-1">
                  <Button
                    variant="ghost"
                    size="sm"
                    :disabled="isBusy(source.id)"
                    @click="emit('checkSource', source.id)"
                  >
                    {{ $t("providerEditPage.sources.checkAction") }}
                  </Button>
                  <Button
                    variant="ghost"
                    size="sm"
                    :disabled="isBusy(source.id)"
                    @click="openEdit(source)"
                  >
                    {{ $t("common.edit") }}
                  </Button>
                  <DropdownMenu>
                    <DropdownMenuTrigger as-child>
                      <Button variant="ghost" size="icon-sm" :aria-label="$t('common.more')"><MoreHorizontal /></Button>
                    </DropdownMenuTrigger>
                    <DropdownMenuContent align="end">
                      <DropdownMenuGroup>
                        <DropdownMenuItem @select="toggleDefault(source)">
                          {{ source.is_default ? $t("providerEditPage.sources.unsetDefaultAction") : $t("providerEditPage.sources.setDefaultAction") }}
                        </DropdownMenuItem>
                      </DropdownMenuGroup>
                      <DropdownMenuSeparator />
                      <DropdownMenuGroup>
                        <DropdownMenuItem class="text-destructive" @select="deleteSource(source)">{{ $t("common.delete") }}</DropdownMenuItem>
                      </DropdownMenuGroup>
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
          v-for="source in editingData.upstream_sources"
          :key="source.id"
          :data-cost-source-id="source.id"
          tabindex="-1"
          class="scroll-mt-24 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-amber-300"
          :title="sourceProfileLabel(source.profile_type)"
          :description="source.base_url"
        >
          <template #header>
            <div class="flex flex-wrap items-center gap-1.5">
              <Switch
                :model-value="source.is_enabled"
                :disabled="isBusy(source.id)"
                @update:model-value="(enabled) => enabled !== source.is_enabled && toggleEnabled(source)"
              />
              <Badge v-if="source.is_default" class="border-gray-900 bg-gray-900 font-mono text-[10px] text-white hover:bg-gray-900">
                {{ $t("providerEditPage.sources.default") }}
              </Badge>
              <Badge
                v-if="sourceRuntime(source.id)"
                :class="runtimeBadgeClass(sourceRuntime(source.id)?.runtime_level ?? 'no_traffic')"
                class="font-mono text-[10px]"
              >
                {{ runtimeLevelLabel(sourceRuntime(source.id)?.runtime_level ?? "no_traffic") }}
              </Badge>
            </div>
          </template>
          <div class="space-y-2 text-xs text-gray-500">
            <div class="rounded-lg border border-gray-100 px-3 py-2.5">
              <span class="text-[11px] uppercase tracking-wide text-gray-400">
                {{ $t("providerEditPage.sources.table.baseUrl") }}
              </span>
              <p class="mt-1 break-all font-mono text-gray-700">{{ source.base_url }}</p>
              <Badge v-if="source.base_url_is_default" variant="secondary" class="mt-2 font-mono text-[9px]">
                {{ $t("providerEditPage.sources.officialDefault") }}
              </Badge>
            </div>
            <div class="flex items-center justify-between gap-3 rounded-lg border border-gray-100 px-3 py-2.5">
              <span>{{ $t("providerEditPage.sources.table.reportedCost") }}</span>
              <span class="text-right font-medium text-gray-700" :title="source.reported_cost_profile">
                {{ reportedCostProfileLabel(source.reported_cost_profile) }}
              </span>
            </div>
          </div>
          <template #actions>
            <Button variant="ghost" size="sm" class="w-full justify-center text-gray-600" :disabled="isBusy(source.id)" @click="emit('checkSource', source.id)">
              {{ $t("providerEditPage.sources.checkAction") }}
            </Button>
            <Button variant="ghost" size="sm" class="w-full justify-center" :disabled="isBusy(source.id)" @click="openEdit(source)">
              {{ $t("common.edit") }}
            </Button>
            <DropdownMenu>
              <DropdownMenuTrigger as-child>
                <Button variant="ghost" size="icon-sm" :aria-label="$t('common.more')"><MoreHorizontal /></Button>
              </DropdownMenuTrigger>
              <DropdownMenuContent align="end">
                <DropdownMenuGroup>
                  <DropdownMenuItem @select="toggleDefault(source)">{{ source.is_default ? $t("providerEditPage.sources.unsetDefaultAction") : $t("providerEditPage.sources.setDefaultAction") }}</DropdownMenuItem>
                </DropdownMenuGroup>
                <DropdownMenuSeparator />
                <DropdownMenuGroup>
                  <DropdownMenuItem class="text-destructive" @select="deleteSource(source)">{{ $t("common.delete") }}</DropdownMenuItem>
                </DropdownMenuGroup>
              </DropdownMenuContent>
            </DropdownMenu>
          </template>
        </MobileCrudCard>
      </div>
    </template>
  </section>

  <Drawer
    v-model:open="isDrawerOpen"
    :direction="isDesktop ? 'right' : 'bottom'"
    @update:open="(open) => !open && closeDrawer()"
  >
    <DrawerContent class="flex max-h-[92dvh] flex-col border-gray-200 bg-white p-0 outline-none md:h-full md:max-h-full md:max-w-xl md:rounded-none">
      <DrawerHeader class="border-b border-gray-100 px-4 py-4 text-left sm:px-6">
        <DrawerTitle class="text-lg font-semibold text-gray-900">
          {{ isEditing ? $t("providerEditPage.sources.editTitle") : $t("providerEditPage.sources.addTitle") }}
        </DrawerTitle>
        <DrawerDescription class="mt-1 text-sm leading-6 text-gray-500">
          {{ $t("providerEditPage.sources.drawerDescription") }}
        </DrawerDescription>
      </DrawerHeader>

      <div class="min-h-0 flex-1 space-y-5 overflow-y-auto px-4 py-5 sm:px-6">
        <div
          v-if="saveError"
          ref="saveErrorElement"
          role="alert"
          tabindex="-1"
          class="rounded-lg border border-red-200 bg-red-50 px-3 py-2.5 text-sm leading-6 text-red-700 outline-none focus:ring-2 focus:ring-red-500/30"
        >
          {{ saveError }}
        </div>

        <div v-if="isEditing" class="space-y-1.5">
          <Label id="source-profile-readonly-label" class="text-gray-700">{{ $t("providerEditPage.sources.profile") }}</Label>
          <div aria-labelledby="source-profile-readonly-label" class="flex items-center gap-2 rounded-md border border-gray-200 bg-gray-50 px-3 py-2">
            <Badge variant="outline" class="text-[10px]">{{ sourceProfileLabel(draft.profile_type) }}</Badge>
          </div>
        </div>
        <div v-else class="space-y-1.5">
          <Label for="source_profile_type" class="text-gray-700">{{ $t("providerEditPage.sources.profile") }}</Label>
          <Select v-model="draft.profile_type">
            <SelectTrigger id="source_profile_type" class="w-full">
              <SelectValue :placeholder="$t('providerEditPage.sources.profilePlaceholder')" />
            </SelectTrigger>
            <SelectContent>
              <SelectGroup>
                <SelectItem v-for="profile in providerProfileTypes" :key="profile" :value="profile">
                  {{ sourceProfileLabel(profile) }}
                </SelectItem>
              </SelectGroup>
            </SelectContent>
          </Select>
        </div>

        <div class="space-y-1.5">
          <Label
            :id="sourceSupportsReportedCostProfile(draft.profile_type) ? undefined : 'source-reported-cost-readonly-label'"
            :for="sourceSupportsReportedCostProfile(draft.profile_type) ? 'source_reported_cost_profile' : undefined"
            class="text-gray-700"
          >
            {{ $t("providerEditPage.sources.reportedCost.label") }}
          </Label>
          <Select
            v-if="sourceSupportsReportedCostProfile(draft.profile_type)"
            v-model="draft.reported_cost_profile"
          >
            <SelectTrigger id="source_reported_cost_profile" class="w-full">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectGroup>
                <SelectItem
                  v-for="profile in reportedCostProfiles"
                  :key="profile"
                  :value="profile"
                >
                  {{ reportedCostProfileLabel(profile) }}
                </SelectItem>
              </SelectGroup>
            </SelectContent>
          </Select>
          <div
            v-else
            aria-labelledby="source-reported-cost-readonly-label"
            class="flex h-9 items-center rounded-md border border-gray-200 bg-gray-50 px-3"
          >
            <span class="text-sm font-medium text-gray-600">
              {{ reportedCostProfileLabel("NONE") }}
            </span>
          </div>
          <p class="text-xs leading-5 text-gray-500">
            {{ $t("providerEditPage.sources.reportedCost.help") }}
          </p>
          <p
            v-if="!sourceSupportsReportedCostProfile(draft.profile_type)"
            class="text-xs leading-5 text-gray-500"
          >
            {{ $t("providerEditPage.sources.reportedCost.compatibleOnly") }}
          </p>
        </div>

        <div class="space-y-1.5">
          <Label for="source_base_url" class="text-gray-700">
            {{ $t("providerEditPage.sources.baseUrl") }}
            <span v-if="!sourceBaseUrlMayBeEmpty(draft.profile_type)" class="ml-0.5 text-red-500">*</span>
          </Label>
          <Input
            id="source_base_url"
            v-model="draft.base_url"
            class="font-mono text-sm"
            :placeholder="sourceBaseUrlMayBeEmpty(draft.profile_type) ? $t('providerEditPage.sources.officialDefaultPlaceholder') : ''"
          />
          <p v-if="sourceBaseUrlMayBeEmpty(draft.profile_type)" class="text-xs leading-5 text-gray-500">
            {{ $t("providerEditPage.sources.officialDefaultHelp") }}
          </p>
        </div>

        <div v-for="operation in operationRows" :key="operation.key" class="flex flex-col gap-3 border-b border-border pb-4">
          <div class="flex items-center justify-between gap-4">
            <div>
              <Label :for="`source-operation-${operation.key}`" class="cursor-pointer text-gray-700">
                {{ $t(`providerEditPage.sources.operations.${operation.key}.label`) }}
              </Label>
            </div>
            <Switch
              :id="`source-operation-${operation.key}`"
              v-model="draft[operation.enabledKey]"
            />
          </div>
          <div v-if="draft[operation.enabledKey]" class="space-y-1.5">
            <Label :for="`source-operation-path-${operation.key}`" class="text-xs text-gray-600">
              {{ $t("providerEditPage.sources.operationPathOverride") }}
            </Label>
            <Input
              :id="`source-operation-path-${operation.key}`"
              v-model="draft[operation.pathKey]"
              class="font-mono text-sm"
              :placeholder="$t('providerEditPage.sources.operationPathPlaceholder')"
            />
          </div>
        </div>

        <div class="flex items-center justify-between py-2">
          <Label for="source_use_proxy" class="cursor-pointer text-gray-700">
            {{ $t("providerEditPage.labelUseProxy") }}
          </Label>
          <Switch id="source_use_proxy" v-model="draft.use_proxy" />
        </div>
        <div class="flex items-center justify-between py-2">
          <Label for="source_enabled" class="cursor-pointer text-gray-700">
            {{ $t("providerEditPage.sources.enabled") }}
          </Label>
          <Switch id="source_enabled" v-model="draft.is_enabled" />
        </div>
        <div class="flex items-center justify-between py-2">
          <div>
            <Label for="source_default" class="cursor-pointer text-gray-700">
              {{ $t("providerEditPage.sources.default") }}
            </Label>
            <p class="mt-1 text-xs leading-5 text-gray-500">
              {{ $t("providerEditPage.sources.defaultHint") }}
            </p>
          </div>
          <Switch id="source_default" v-model="draft.is_default" />
        </div>

        <div v-if="isEditing && editingData.id && editingSourceId" class="min-h-[34rem] border-t border-border pt-4">
          <RequestPatchVariantManager
            :open="isDrawerOpen"
            :provider-id="editingData.id"
            :source-id="editingSourceId"
            :title="draft.profile_type"
            mode="source"
          />
        </div>
      </div>

      <DrawerFooter class="border-t border-gray-100 px-4 py-4 sm:flex-row sm:justify-end sm:px-6">
        <Button variant="ghost" class="w-full text-gray-600 sm:w-auto" :disabled="isSaving" @click="closeDrawer">
          {{ $t("common.cancel") }}
        </Button>
        <Button class="w-full sm:w-auto" :disabled="isSaving" @click="save">
          <Loader2 v-if="isSaving" class="mr-1.5 h-4 w-4 animate-spin" />
          {{ isEditing ? $t("common.save") : $t("providerEditPage.sources.add") }}
        </Button>
      </DrawerFooter>
    </DrawerContent>
  </Drawer>

  <PublicNameImpactDialog
    :open="sourceDeletionMutation.open.value"
    :title="sourceDeletionMutation.intent.value?.title ?? ''"
    :description="sourceDeletionMutation.intent.value?.description ?? ''"
    :confirm-label="sourceDeletionMutation.intent.value?.confirmLabel ?? ''"
    :classification="sourceDeletionMutation.intent.value?.classification"
    :preview="sourceDeletionMutation.mutation.preview.value"
    :phase="sourceDeletionMutation.mutation.phase.value"
    :error="sourceDeletionMutation.mutation.error.value"
    :committed-runtime-failure="sourceDeletionMutation.mutation.committedRuntimeFailure.value"
    :refresh-error="sourceDeletionMutation.mutation.refreshError.value"
    @cancel="sourceDeletionMutation.close"
    @confirm="sourceDeletionMutation.confirm"
    @repreview="sourceDeletionMutation.repreview"
  />
</template>

<script setup lang="ts">
import { computed, nextTick, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { useMediaQuery } from "@vueuse/core";
import { Loader2, MoreHorizontal, Network, Plus } from "lucide-vue-next";

import MobileCrudCard from "@/components/MobileCrudCard.vue";
import SectionHeader from "@/components/SectionHeader.vue";
import PublicNameImpactDialog from "@/components/lifecycle/PublicNameImpactDialog.vue";
import * as providerRuntimeService from "@/services/providerRuntime";
import type {
  ProviderRuntimeItem,
  ProviderRuntimeLevel,
  ReportedCostProfile,
} from "@/services/types";
import { costSourceAnchor } from "@/pages/cost/composables/costContextLinks";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import {
  Drawer,
  DrawerContent,
  DrawerDescription,
  DrawerFooter,
  DrawerHeader,
  DrawerTitle,
} from "@/components/ui/drawer";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import type { EditingProviderData } from "../types";
import RequestPatchVariantManager from "@/components/request-patch/RequestPatchVariantManager.vue";
import { providerProfileTypes, useProviderSources } from "../composables/useProviderSources";
import {
  reportedCostProfiles,
  sourceProfileLabel,
  sourceBaseUrlMayBeEmpty,
  sourceSupportsOperation,
  sourceSupportsReportedCostProfile,
} from "../composables/sourceProfileContract";

const { t: $t } = useI18n();
const isDesktop = useMediaQuery("(min-width: 768px)");
const editingData = defineModel<EditingProviderData>("editingData", { required: true });
const emit = defineEmits<{
  checkSource: [sourceId: number];
}>();
const {
  draft,
  editingSourceId,
  isDrawerOpen,
  isEditing,
  isSaving,
  saveError,
  sourceDeletionMutation,
  busySourceId,
  closeDrawer,
  deleteSource,
  openCreate,
  openEdit,
  save,
  toggleDefault,
  toggleEnabled,
} = useProviderSources(editingData);

const saveErrorElement = ref<HTMLElement | null>(null);
watch(saveError, async (error) => {
  if (!error) return;
  await nextTick();
  saveErrorElement.value?.focus();
});

const reportedCostProfileLabel = (profile: ReportedCostProfile) =>
  $t(`providerEditPage.sources.reportedCost.options.${profile}`);

const isBusy = (sourceId: number) => busySourceId.value === sourceId;
const operationRows = computed(() =>
  [
    {
      key: "chatCompletions",
      operation: "chat_completions",
      enabledKey: "chat_completions_enabled",
      pathKey: "chat_completions_path_override",
    },
    {
      key: "embeddings",
      operation: "embeddings",
      enabledKey: "embeddings_enabled",
      pathKey: "embeddings_path_override",
    },
    {
      key: "rerank",
      operation: "rerank",
      enabledKey: "rerank_enabled",
      pathKey: "rerank_path_override",
    },
  ].filter((item) =>
    sourceSupportsOperation(
      draft.profile_type,
      item.operation as "chat_completions" | "embeddings" | "rerank",
    ),
  ) as Array<{
    key: string;
    enabledKey: "chat_completions_enabled" | "embeddings_enabled" | "rerank_enabled";
    pathKey:
      | "chat_completions_path_override"
      | "embeddings_path_override"
      | "rerank_path_override";
  }>,
);

const runtimeBySourceId = ref<Record<number, ProviderRuntimeItem>>({});

const sourceRuntime = (sourceId: number) => runtimeBySourceId.value[sourceId];

const runtimeLevelLabel = (level: ProviderRuntimeLevel) =>
  $t(`providerRuntimePage.status.${level}`);

const runtimeBadgeClass = (level: ProviderRuntimeLevel) => {
  switch (level) {
    case "degraded":
      return "border-orange-200 bg-orange-50 text-orange-700";
    case "healthy":
      return "border-emerald-200 bg-emerald-50 text-emerald-700";
    case "no_traffic":
      return "border-gray-200 bg-gray-100 text-gray-600";
  }
};

const loadSourceRuntime = async () => {
  const providerId = editingData.value.id;
  if (!providerId) {
    runtimeBySourceId.value = {};
    return;
  }

  try {
    const { items } = await providerRuntimeService.getProviderRuntimeSnapshot({
      window: "1h",
      only_enabled: false,
    });
    runtimeBySourceId.value = Object.fromEntries(
      items
        .filter((item) => item.provider_id === providerId)
        .map((item) => [item.source_id, item]),
    );
  } catch {
    runtimeBySourceId.value = {};
  }
};

watch(
  () => [
    editingData.value.id,
    editingData.value.upstream_sources
      .map((source) => `${source.id}:${source.is_enabled}:${source.is_default}`)
      .join(","),
  ],
  () => {
    void loadSourceRuntime();
  },
  { immediate: true },
);
</script>
