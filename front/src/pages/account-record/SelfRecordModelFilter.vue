<script setup lang="ts">
import { computed, nextTick } from "vue";
import { Check, ChevronsUpDown, Search } from "lucide-vue-next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { DropdownMenu, DropdownMenuContent, DropdownMenuGroup, DropdownMenuItem, DropdownMenuPortal, DropdownMenuSeparator, DropdownMenuSub, DropdownMenuSubContent, DropdownMenuSubTrigger, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { useAppI18n } from "@/i18n";
import type { SelfRecordOption } from "@/services/types/selfRecords";
import { recordModelGroups } from "./recordState";
defineOptions({ inheritAttrs: false });

const props = defineProps<{
  open: boolean; label: string; options: SelfRecordOption[];
  modelId?: string | number; logicalModelId?: string | number;
  search: string; loading: boolean; hasMore: boolean;
}>();
const emit = defineEmits<{
  "update:open": [value: boolean]; "update:search": [value: string];
  select: [option: SelfRecordOption | null]; search: []; more: [];
}>();
const { t } = useAppI18n();
const providers = computed(() => recordModelGroups(props.options));
const logical = computed(() => props.options.filter(option => option.kind === "LOGICAL"));
function choose(option: SelfRecordOption | null) { emit("select", option); emit("update:open", false); }
function focusSearch(event: Event) { event.preventDefault(); void nextTick(() => document.getElementById("self-record-model-search")?.focus()); }
function focusOptions() { document.querySelector<HTMLElement>("[data-record-model-menu] [role=menuitem]")?.focus(); }
</script>

<template>
  <DropdownMenu :open="open" :modal="false" @update:open="emit('update:open', $event)">
    <DropdownMenuTrigger as-child><Button v-bind="$attrs" variant="outline" class="w-full min-w-0 justify-between gap-2 px-3 font-normal" data-record-model-filter :aria-label="`${t('selfRecords.model')}: ${label}`"><span class="truncate">{{ label }}</span><ChevronsUpDown class="shrink-0 text-gray-400" /></Button></DropdownMenuTrigger>
    <DropdownMenuContent align="start" class="w-72 max-w-[calc(100vw-2rem)]" :collision-padding="12" data-record-model-menu @open-auto-focus="focusSearch">
      <form class="flex gap-2 p-2" @submit.prevent="emit('search')">
        <Input id="self-record-model-search" :model-value="search" maxlength="100" :placeholder="t('selfRecords.searchModels')" :aria-label="t('selfRecords.searchModels')" @update:model-value="emit('update:search', String($event))" @keydown.stop @keydown.down.prevent="focusOptions" @keydown.esc.prevent="emit('update:open', false)" />
        <Button type="submit" variant="outline" size="icon" :disabled="loading" :aria-label="t('selfRecords.search')"><Search /></Button>
      </form>
      <slot />
      <DropdownMenuSeparator />
      <DropdownMenuGroup>
        <DropdownMenuItem @select="choose(null)">{{ t("selfRecords.all") }}</DropdownMenuItem>
        <DropdownMenuSub>
          <DropdownMenuSubTrigger data-record-model-kind="PHYSICAL">{{ t("selfRecords.physicalModels") }}</DropdownMenuSubTrigger>
          <DropdownMenuPortal><DropdownMenuSubContent class="max-h-(--reka-dropdown-menu-content-available-height) w-64 max-w-[calc(100vw-2rem)] overflow-y-auto" :collision-padding="12" data-record-model-providers>
            <DropdownMenuGroup>
              <DropdownMenuSub v-for="provider in providers" :key="provider.key">
                <DropdownMenuSubTrigger :data-record-provider="provider.key"><span class="truncate">{{ provider.name ?? t('selfRecords.unknownProvider') }}</span></DropdownMenuSubTrigger>
                <DropdownMenuPortal><DropdownMenuSubContent class="max-h-(--reka-dropdown-menu-content-available-height) w-64 max-w-[calc(100vw-2rem)] overflow-y-auto" :collision-padding="12" :data-record-provider-models="provider.key">
                  <DropdownMenuGroup><DropdownMenuItem v-for="model in provider.models" :key="model.id" :data-record-model-option="`PHYSICAL:${model.id}`" @select="choose(model)"><Check v-if="String(modelId) === model.id" class="shrink-0" /><span class="min-w-0 break-words">{{ model.name }}</span></DropdownMenuItem></DropdownMenuGroup>
                </DropdownMenuSubContent></DropdownMenuPortal>
              </DropdownMenuSub>
            </DropdownMenuGroup>
            <p v-if="providers.length === 0" class="px-2 py-2 text-xs text-gray-500">{{ t(loading ? 'common.loading' : 'selfRecords.noModels') }}</p>
          </DropdownMenuSubContent></DropdownMenuPortal>
        </DropdownMenuSub>
        <DropdownMenuSub>
          <DropdownMenuSubTrigger data-record-model-kind="LOGICAL">{{ t("selfRecords.logicalModels") }}</DropdownMenuSubTrigger>
          <DropdownMenuPortal><DropdownMenuSubContent class="max-h-(--reka-dropdown-menu-content-available-height) w-64 max-w-[calc(100vw-2rem)] overflow-y-auto" :collision-padding="12" data-record-logical-models>
            <DropdownMenuGroup><DropdownMenuItem v-for="model in logical" :key="model.id" :data-record-model-option="`LOGICAL:${model.id}`" @select="choose(model)"><Check v-if="String(logicalModelId) === model.id" class="shrink-0" /><span class="min-w-0 break-words">{{ model.name }}</span></DropdownMenuItem></DropdownMenuGroup>
            <p v-if="logical.length === 0" class="px-2 py-2 text-xs text-gray-500">{{ t(loading ? 'common.loading' : 'selfRecords.noModels') }}</p>
          </DropdownMenuSubContent></DropdownMenuPortal>
        </DropdownMenuSub>
      </DropdownMenuGroup>
      <Button v-if="hasMore" type="button" variant="ghost" size="sm" class="w-full" :disabled="loading" @click="emit('more')">{{ t("selfRecords.moreModels") }}</Button>
      <p v-if="loading" role="status" class="px-2 py-2 text-xs text-gray-500">{{ t("common.loading") }}</p>
    </DropdownMenuContent>
  </DropdownMenu>
</template>
