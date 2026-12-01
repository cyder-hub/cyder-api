<script setup lang="ts">
import { computed, nextTick } from "vue";
import { Check, ChevronsUpDown, Loader2, Search } from "lucide-vue-next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuPortal,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { useAppI18n } from "@/i18n";
import type { SelfRecordOption } from "@/services/types/selfRecords";
import { recordModelGroups } from "./recordState";

defineOptions({ inheritAttrs: false });

const props = defineProps<{
  open: boolean;
  label: string;
  prefix?: string;
  active?: boolean;
  options: SelfRecordOption[];
  modelId?: string | number;
  logicalModelId?: string | number;
  search: string;
  loading: boolean;
  hasMore: boolean;
}>();
const emit = defineEmits<{
  "update:open": [value: boolean];
  "update:search": [value: string];
  select: [option: SelfRecordOption | null];
  search: [];
  more: [];
}>();
const { t } = useAppI18n();
const providers = computed(() => recordModelGroups(props.options));
const logical = computed(() => props.options.filter((option) => option.kind === "LOGICAL"));
function choose(option: SelfRecordOption | null) {
  emit("select", option);
  emit("update:open", false);
}
function focusSearch(event: Event) {
  event.preventDefault();
  void nextTick(() => document.getElementById("self-record-model-search")?.focus());
}
function focusOptions() {
  document.querySelector<HTMLElement>("[data-record-model-menu] [role=menuitem]")?.focus();
}
</script>

<template>
  <DropdownMenu :open="open" :modal="false" @update:open="emit('update:open', $event)">
    <DropdownMenuTrigger as-child>
      <Button
        v-bind="$attrs"
        variant="outline"
        class="w-full min-w-0 justify-between gap-2 px-3 font-normal transition-colors hover:bg-gray-50"
        :class="active ? 'border-gray-300 bg-gray-50/80 text-gray-900' : 'bg-white'"
        data-record-model-filter
        :aria-label="`${t('selfRecords.model')}: ${label}`"
      >
        <span class="flex min-w-0 items-center gap-1.5">
          <span v-if="prefix" class="shrink-0 text-xs text-gray-400">{{ prefix }}</span>
          <span class="truncate" :class="active && 'font-medium text-gray-900'">{{ label }}</span>
        </span>
        <ChevronsUpDown class="size-3.5 shrink-0 text-gray-400" />
      </Button>
    </DropdownMenuTrigger>
    <DropdownMenuContent
      align="start"
      class="w-72 max-w-[calc(100vw-2rem)] overflow-hidden rounded-lg border-gray-200/90 bg-white p-0 shadow-sm"
      :collision-padding="12"
      data-record-model-menu
      @open-auto-focus="focusSearch"
    >
      <form class="flex items-center gap-1.5 border-b border-gray-100 bg-gray-50/60 p-2" @submit.prevent="emit('search')">
        <Input
          id="self-record-model-search"
          :model-value="search"
          maxlength="100"
          class="h-8 bg-white text-xs"
          :placeholder="t('selfRecords.searchModels')"
          :aria-label="t('selfRecords.searchModels')"
          @update:model-value="emit('update:search', String($event))"
          @keydown.stop
          @keydown.down.prevent="focusOptions"
          @keydown.esc.prevent="emit('update:open', false)"
        />
        <Button
          type="submit"
          variant="outline"
          size="icon"
          class="size-8 shrink-0 bg-white"
          :disabled="loading"
          :aria-label="t('selfRecords.search')"
        >
          <Search class="size-3.5" />
        </Button>
      </form>
      <div class="px-2 pt-2 empty:hidden">
        <slot />
      </div>
      <div class="p-1">
        <DropdownMenuGroup>
          <DropdownMenuItem class="rounded-md py-1.5 text-xs sm:text-sm" @select="choose(null)">
            <Check v-if="!modelId && !logicalModelId" class="size-3.5 shrink-0 text-gray-900" />
            <span v-else class="size-3.5 shrink-0" aria-hidden="true" />
            <span>{{ t("selfRecords.all") }}</span>
          </DropdownMenuItem>
          <DropdownMenuSub>
            <DropdownMenuSubTrigger class="rounded-md py-1.5 pl-8 text-xs sm:text-sm" data-record-model-kind="PHYSICAL">
              {{ t("selfRecords.physicalModels") }}
            </DropdownMenuSubTrigger>
            <DropdownMenuPortal>
              <DropdownMenuSubContent
                class="max-h-(--reka-dropdown-menu-content-available-height) w-64 max-w-[calc(100vw-2rem)] overflow-y-auto rounded-lg border-gray-200/90 bg-white p-1 shadow-sm"
                :collision-padding="12"
                data-record-model-providers
              >
                <DropdownMenuGroup>
                  <DropdownMenuSub v-for="provider in providers" :key="provider.key">
                    <DropdownMenuSubTrigger class="rounded-md py-1.5 text-xs sm:text-sm" :data-record-provider="provider.key">
                      <span class="truncate">{{ provider.name ?? t('selfRecords.unknownProvider') }}</span>
                    </DropdownMenuSubTrigger>
                    <DropdownMenuPortal>
                      <DropdownMenuSubContent
                        class="max-h-(--reka-dropdown-menu-content-available-height) w-64 max-w-[calc(100vw-2rem)] overflow-y-auto rounded-lg border-gray-200/90 bg-white p-1 shadow-sm"
                        :collision-padding="12"
                        :data-record-provider-models="provider.key"
                      >
                        <DropdownMenuGroup>
                          <DropdownMenuItem
                            v-for="model in provider.models"
                            :key="model.id"
                            class="rounded-md py-1.5 text-xs sm:text-sm"
                            :data-record-model-option="`PHYSICAL:${model.id}`"
                            @select="choose(model)"
                          >
                            <Check v-if="String(modelId) === model.id" class="size-3.5 shrink-0 text-gray-900" />
                            <span class="min-w-0 break-words">{{ model.name }}</span>
                          </DropdownMenuItem>
                        </DropdownMenuGroup>
                      </DropdownMenuSubContent>
                    </DropdownMenuPortal>
                  </DropdownMenuSub>
                </DropdownMenuGroup>
                <p v-if="providers.length === 0" class="px-2.5 py-2 text-xs text-gray-400">
                  {{ t(loading ? 'common.loading' : 'selfRecords.noModels') }}
                </p>
              </DropdownMenuSubContent>
            </DropdownMenuPortal>
          </DropdownMenuSub>
          <DropdownMenuSub>
            <DropdownMenuSubTrigger class="rounded-md py-1.5 pl-8 text-xs sm:text-sm" data-record-model-kind="LOGICAL">
              {{ t("selfRecords.logicalModels") }}
            </DropdownMenuSubTrigger>
            <DropdownMenuPortal>
              <DropdownMenuSubContent
                class="max-h-(--reka-dropdown-menu-content-available-height) w-64 max-w-[calc(100vw-2rem)] overflow-y-auto rounded-lg border-gray-200/90 bg-white p-1 shadow-sm"
                :collision-padding="12"
                data-record-logical-models
              >
                <DropdownMenuGroup>
                  <DropdownMenuItem
                    v-for="model in logical"
                    :key="model.id"
                    class="rounded-md py-1.5 text-xs sm:text-sm"
                    :data-record-model-option="`LOGICAL:${model.id}`"
                    @select="choose(model)"
                  >
                    <Check v-if="String(logicalModelId) === model.id" class="size-3.5 shrink-0 text-gray-900" />
                    <span class="min-w-0 break-words">{{ model.name }}</span>
                  </DropdownMenuItem>
                </DropdownMenuGroup>
                <p v-if="logical.length === 0" class="px-2.5 py-2 text-xs text-gray-400">
                  {{ t(loading ? 'common.loading' : 'selfRecords.noModels') }}
                </p>
              </DropdownMenuSubContent>
            </DropdownMenuPortal>
          </DropdownMenuSub>
        </DropdownMenuGroup>
      </div>
      <div v-if="hasMore || loading" class="border-t border-gray-100 p-1">
        <Button
          v-if="hasMore"
          type="button"
          variant="ghost"
          size="sm"
          class="h-8 w-full text-xs text-gray-600 hover:text-gray-900"
          :disabled="loading"
          @click="emit('more')"
        >
          {{ t("selfRecords.moreModels") }}
        </Button>
        <p v-if="loading" role="status" class="flex items-center justify-center gap-1.5 py-1.5 text-xs text-gray-500">
          <Loader2 class="size-3.5 animate-spin" aria-hidden="true" />
          <span>{{ t("common.loading") }}</span>
        </p>
      </div>
    </DropdownMenuContent>
  </DropdownMenu>
</template>
