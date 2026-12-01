<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { Check, ChevronsUpDown, Search } from "lucide-vue-next";
import { Field, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Button } from "@/components/ui/button";
import { Popover, PopoverTrigger, PopoverContent } from "@/components/ui/popover";
import { Skeleton } from "@/components/ui/skeleton";
import AdminReadNotice from "@/components/AdminReadNotice.vue";
import type { AdminOptionKind } from "@/services/types/adminStatistics";
import type { AdminOptionPage } from "@/composables/adminStatisticsBlocks";
import type { AdminReadValue } from "@/composables/adminStatisticsRead";
const props=defineProps<{kind:AdminOptionKind;selected?:string|null;selectedName?:string;block:AdminReadValue<AdminOptionPage>;disabled?:boolean;compact?:boolean}>();
const emit=defineEmits<{select:[id:string|undefined,name?:string|null];open:[];close:[];search:[value:string];more:[];retry:[]}>();
const {t}=useI18n();
const open=ref(false),draft=ref("");
const title=computed(()=>t(`adminStatistics.identities.${props.kind}`));
const selectedLabel=computed(()=>props.selected ? props.selectedName ?? props.block.data?.items.find(item=>item.id===props.selected)?.name ?? `#${props.selected}` : t("adminStatistics.all"));
const duplicates=computed(()=>{const counts=new Map<string,number>();for(const item of props.block.data?.items??[])if(item.name)counts.set(item.name,(counts.get(item.name)??0)+1);return counts;});
watch(open,value=>{if(value){draft.value=props.block.data?.search??"";emit("open");}else emit("close");});
function choose(id?:string,name?:string|null){emit("select",id,name);open.value=false;}
</script>
<template>
  <Field class="min-w-0" :class="compact && 'gap-0'" :data-history-kind="kind">
    <FieldLabel
      v-if="!compact"
      :for="`admin-history-${kind}`"
      class="text-xs font-medium text-gray-700"
    >{{ title }}</FieldLabel>
    <Popover v-model:open="open">
      <PopoverTrigger as-child>
        <Button
          :id="`admin-history-${kind}`"
          variant="outline"
          class="h-9 min-h-0 sm:h-9 sm:min-h-0 w-full min-w-0 justify-between gap-2 rounded-lg border-gray-200 px-3 text-xs font-normal shadow-none transition-colors hover:bg-gray-50"
          :class="selected ? 'border-gray-300 bg-gray-50/80 text-gray-900' : 'bg-white text-gray-700'"
          :disabled="disabled"
          :aria-label="title"
          :data-history-trigger="kind"
        >
          <span class="flex min-w-0 items-center gap-1.5">
            <span v-if="compact" class="shrink-0 text-xs text-gray-400">{{ title }}</span>
            <span class="min-w-0 truncate" :class="selected && 'font-medium text-gray-900'">{{ selectedLabel }}</span>
          </span>
          <ChevronsUpDown class="size-3.5 shrink-0 text-gray-400" aria-hidden="true" />
        </Button>
      </PopoverTrigger>
      <PopoverContent
        align="start"
        :collision-padding="12"
        class="w-80 max-w-[calc(100vw-2rem)] overflow-hidden rounded-xl border-gray-200/90 bg-white p-0 shadow-md"
      >
        <form
          class="flex min-w-0 items-center gap-1.5 border-b border-gray-100 bg-gray-50/60 p-2"
          @submit.prevent="emit('search', draft)"
        >
          <Input
            v-model="draft"
            class="h-8 min-w-0 bg-white text-xs"
            :placeholder="t('adminStatistics.searchOptions', { name: title })"
            :aria-label="t('adminStatistics.searchOptions', { name: title })"
            :maxlength="128"
          />
          <Button
            type="submit"
            variant="outline"
            size="icon"
            class="size-8 min-h-0 sm:size-8 sm:min-h-0 shrink-0 rounded-md border-gray-200 bg-white text-gray-600 shadow-none hover:bg-gray-50 hover:text-gray-900"
            :disabled="disabled"
            :aria-label="t('adminStatistics.search')"
          >
            <Search class="size-3.5" aria-hidden="true" />
          </Button>
        </form>

        <div v-if="block.status === 'failure'" class="px-2 pt-2">
          <AdminReadNotice :issue="block.issue" class="my-0" @retry="emit('retry')" />
        </div>

        <div class="flex max-h-64 min-w-0 flex-col gap-0.5 overflow-y-auto p-1.5" :aria-label="title">
          <Button
            variant="ghost"
            class="h-8 min-h-0 sm:h-8 sm:min-h-0 justify-between rounded-md px-2.5 text-xs font-normal"
            :class="!selected ? 'bg-gray-100/90 font-medium text-gray-900' : 'text-gray-700 hover:bg-gray-50'"
            @click="choose()"
          >
            <span>{{ t('adminStatistics.all') }}</span>
            <Check v-if="!selected" class="size-3.5 shrink-0 text-gray-700" aria-hidden="true" />
          </Button>
          <Button
            v-for="item in block.data?.items ?? []"
            :key="item.id"
            variant="ghost"
            class="h-auto min-h-8 sm:min-h-8 min-w-0 justify-between gap-2 rounded-md px-2.5 py-1.5 text-left text-xs whitespace-normal font-normal"
            :class="selected === item.id ? 'bg-gray-100/90 font-medium text-gray-900' : 'text-gray-700 hover:bg-gray-50'"
            :data-history-id="item.id"
            @click="choose(item.id, item.name)"
          >
            <span class="min-w-0 break-words">
              {{ item.name ?? `#${item.id}` }}<span v-if="item.name && (duplicates.get(item.name) ?? 0) > 1" class="ml-1 font-mono text-[11px] text-gray-400">#{{ item.id }}</span>
            </span>
            <Check v-if="selected === item.id" class="size-3.5 shrink-0 text-gray-700" aria-hidden="true" />
          </Button>
          <div v-if="['loading', 'idle', 'interrupted'].includes(block.status)" class="space-y-1.5 p-1">
            <Skeleton class="h-7 w-full rounded-md" />
            <Skeleton class="h-7 w-4/5 rounded-md" />
          </div>
          <span
            v-else-if="block.status === 'success' && !block.data?.items.length"
            class="py-4 text-center text-xs text-gray-400"
          >{{ t('adminStatistics.noOptions') }}</span>
        </div>

        <div
          v-if="block.data && BigInt(block.data.nextOffset) < BigInt(block.data.total)"
          class="border-t border-gray-100 p-1.5"
        >
          <Button
            class="h-8 min-h-0 sm:h-8 sm:min-h-0 w-full text-xs text-gray-600 hover:bg-gray-50 hover:text-gray-900"
            variant="ghost"
            size="sm"
            :disabled="block.status === 'loading'"
            @click="emit('more')"
          >{{ t('adminStatistics.moreOptions') }}</Button>
        </div>
      </PopoverContent>
    </Popover>
  </Field>
</template>
