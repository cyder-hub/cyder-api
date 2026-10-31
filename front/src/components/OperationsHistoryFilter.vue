<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { ChevronDown } from "lucide-vue-next";
import { Field, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Button } from "@/components/ui/button";
import { Popover, PopoverTrigger, PopoverContent } from "@/components/ui/popover";
import { Skeleton } from "@/components/ui/skeleton";
import AdminReadNotice from "@/components/AdminReadNotice.vue";
import type { AdminOptionKind } from "@/services/types/adminStatistics";
import type { AdminOptionPage } from "@/composables/adminStatisticsBlocks";
import type { AdminReadValue } from "@/composables/adminStatisticsRead";
const props=defineProps<{kind:AdminOptionKind;selected?:string|null;selectedName?:string;block:AdminReadValue<AdminOptionPage>;disabled?:boolean}>();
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
  <Field class="min-w-0" :data-history-kind="kind">
    <FieldLabel :for="`admin-history-${kind}`">{{title}}</FieldLabel>
    <Popover v-model:open="open">
      <PopoverTrigger as-child><Button :id="`admin-history-${kind}`" variant="outline" class="w-full min-w-0 justify-between font-normal" :disabled="disabled" :aria-label="title" :data-history-trigger="kind"><span class="min-w-0 truncate">{{selectedLabel}}</span><ChevronDown aria-hidden="true" /></Button></PopoverTrigger>
      <PopoverContent align="start" :collision-padding="12" class="w-80 max-w-[calc(100vw-2rem)]">
        <form class="flex min-w-0 gap-2" @submit.prevent="emit('search',draft)"><Input v-model="draft" class="min-w-0" :aria-label="t('adminStatistics.searchOptions',{name:title})" :maxlength="128" /><Button type="submit" variant="outline" size="sm" :disabled="disabled">{{t('adminStatistics.search')}}</Button></form>
        <AdminReadNotice v-if="block.status==='failure'" :issue="block.issue" @retry="emit('retry')" />
        <div class="mt-3 flex max-h-64 min-w-0 flex-col gap-1 overflow-y-auto" :aria-label="title">
          <Button variant="ghost" class="justify-start" @click="choose()">{{t('adminStatistics.all')}}</Button>
          <Button v-for="item in block.data?.items??[]" :key="item.id" variant="ghost" class="h-auto min-w-0 justify-start whitespace-normal py-2 text-left font-normal" :data-history-id="item.id" @click="choose(item.id,item.name)">
            <span class="min-w-0 break-words">{{item.name??`#${item.id}`}}<span v-if="item.name&&(duplicates.get(item.name)??0)>1" class="ml-1 text-xs text-muted-foreground">#{{item.id}}</span></span>
          </Button>
          <Skeleton v-if="['loading','idle','interrupted'].includes(block.status)" class="my-2 h-8 w-full" />
          <span v-else-if="block.status==='success'&&!block.data?.items.length" class="p-2 text-sm text-muted-foreground">{{t('adminStatistics.noOptions')}}</span>
        </div>
        <Button v-if="block.data&&BigInt(block.data.nextOffset)<BigInt(block.data.total)" class="mt-2" variant="ghost" size="sm" :disabled="block.status==='loading'" @click="emit('more')">{{t('adminStatistics.moreOptions')}}</Button>
      </PopoverContent>
    </Popover>
  </Field>
</template>
