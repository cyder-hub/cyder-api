<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { ChevronDown, ChevronRight } from "lucide-vue-next";
import { Field, FieldLabel } from "@/components/ui/field";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Skeleton } from "@/components/ui/skeleton";
import AdminReadNotice from "@/components/AdminReadNotice.vue";
import type { AdminFilters } from "@/services/types/adminStatistics";
import type { AdminOptionPage } from "@/composables/adminStatisticsBlocks";
import type { AdminReadValue } from "@/composables/adminStatisticsRead";
const props=defineProps<{filters:AdminFilters;provider:AdminReadValue<AdminOptionPage>;physical:AdminReadValue<AdminOptionPage>;names:Record<string,string>;disabled?:boolean}>();
const emit=defineEmits<{select:[filters:Pick<AdminFilters,"provider_id"|"physical_model_id">,names:Record<string,string>];options:[kind:"PROVIDER"|"PHYSICAL",search:string,more:boolean,providerId?:string|null];close:[];retry:[kind:"PROVIDER"|"PHYSICAL"]}>();
const {t}=useI18n();
const open=ref(false),providerDraft=ref(""),physicalDraft=ref("");
const preview=ref<string|null>(null),previewName=ref("");
const label=computed(()=>props.filters.physical_model_id?props.names[`PHYSICAL:${props.filters.physical_model_id}`]??`#${props.filters.physical_model_id}`:props.filters.provider_id?props.names[`PROVIDER:${props.filters.provider_id}`]??`#${props.filters.provider_id}`:t("adminStatistics.all"));
function previewProvider(id:string|null,name="") {preview.value=id;previewName.value=name;physicalDraft.value="";emit("options","PHYSICAL","",false,id);}
watch(open,value=>{if(value){providerDraft.value="";preview.value=props.filters.provider_id??null;previewName.value=preview.value?props.names[`PROVIDER:${preview.value}`]??`#${preview.value}`:"";emit("options","PROVIDER","",false);previewProvider(preview.value,previewName.value);}else emit("close");});
function selectProvider(id?:string,name?:string|null){emit("select",{provider_id:id,physical_model_id:undefined},id&&name?{[`PROVIDER:${id}`]:name}:{});open.value=false;}
function selectPhysical(id:string,name:string|null){emit("select",{provider_id:preview.value??undefined,physical_model_id:id},{...(name?{[`PHYSICAL:${id}`]:name}:{}),...(preview.value&&previewName.value?{[`PROVIDER:${preview.value}`]:previewName.value}:{})});open.value=false;}
const duplicates=computed(()=>{const names=new Map<string,number>();for(const item of props.physical.data?.items??[])if(item.name)names.set(item.name,(names.get(item.name)??0)+1);return names;});
</script>
<template>
  <Field class="min-w-0" data-admin-provider-model>
    <FieldLabel for="admin-provider-model">{{t('adminStatistics.providerModel')}}</FieldLabel>
    <Popover v-model:open="open"><PopoverTrigger as-child><Button id="admin-provider-model" variant="outline" class="w-full min-w-0 justify-between font-normal" :disabled="disabled" data-admin-provider-model-trigger><span class="min-w-0 truncate">{{label}}</span><ChevronDown aria-hidden="true" /></Button></PopoverTrigger>
      <PopoverContent align="start" :collision-padding="12" class="w-[min(44rem,calc(100vw-2rem))]">
        <Button variant="ghost" class="mb-2 w-full justify-start" @click="selectProvider()">{{t('adminStatistics.allProvidersModels')}}</Button>
        <div class="grid min-w-0 gap-4 sm:grid-cols-2">
          <section class="min-w-0"><h3 class="mb-2 text-xs text-muted-foreground">{{t('adminStatistics.identities.PROVIDER')}}</h3>
            <form class="flex min-w-0 gap-2" @submit.prevent="emit('options','PROVIDER',providerDraft,false)"><Input v-model="providerDraft" class="min-w-0" :aria-label="t('adminStatistics.searchOptions',{name:t('adminStatistics.identities.PROVIDER')})" :maxlength="128" /><Button type="submit" variant="outline" size="sm">{{t('adminStatistics.search')}}</Button></form>
            <AdminReadNotice v-if="provider.status==='failure'" :issue="provider.issue" @retry="emit('retry','PROVIDER')" />
            <div class="mt-2 flex max-h-52 min-w-0 flex-col gap-1 overflow-y-auto">
              <div v-for="item in provider.data?.items??[]" :key="item.id" class="flex min-w-0 items-center gap-1">
                <Button variant="ghost" class="h-auto min-w-0 flex-1 justify-start whitespace-normal py-2 text-left font-normal" :data-admin-provider="item.id" @click="selectProvider(item.id,item.name)"><span class="min-w-0 break-words">{{item.name??`#${item.id}`}}</span></Button>
                <Button variant="ghost" size="icon-sm" :aria-label="t('adminStatistics.providerChildren',{name:item.name??`#${item.id}`})" :aria-pressed="preview===item.id" :data-admin-provider-children="item.id" @click="previewProvider(item.id,item.name??`#${item.id}`)"><ChevronRight aria-hidden="true" /></Button>
              </div>
              <Skeleton v-if="['idle','loading','interrupted'].includes(provider.status)" class="h-8 w-full" />
            </div>
            <Button v-if="provider.data&&BigInt(provider.data.nextOffset)<BigInt(provider.data.total)" variant="ghost" size="sm" :disabled="provider.status==='loading'" @click="emit('options','PROVIDER','',true)">{{t('adminStatistics.moreOptions')}}</Button>
          </section>
          <section class="min-w-0"><h3 class="mb-2 truncate text-xs text-muted-foreground">{{previewName||t('adminStatistics.identities.PHYSICAL')}}</h3>
            <form class="flex min-w-0 gap-2" @submit.prevent="emit('options','PHYSICAL',physicalDraft,false,preview)"><Input v-model="physicalDraft" class="min-w-0" :aria-label="t('adminStatistics.searchOptions',{name:t('adminStatistics.identities.PHYSICAL')})" :maxlength="128" /><Button type="submit" variant="outline" size="sm">{{t('adminStatistics.search')}}</Button></form>
            <AdminReadNotice v-if="physical.status==='failure'" :issue="physical.issue" @retry="emit('retry','PHYSICAL')" />
            <div class="mt-2 flex max-h-52 min-w-0 flex-col gap-1 overflow-y-auto">
              <Button v-if="preview" variant="ghost" class="justify-start" @click="selectProvider(preview,previewName)">{{t('adminStatistics.onlyProvider')}}</Button>
              <Button v-for="item in physical.data?.items??[]" :key="item.id" variant="ghost" class="h-auto min-w-0 justify-start whitespace-normal py-2 text-left font-normal" :data-admin-physical="item.id" @click="selectPhysical(item.id,item.name)"><span class="min-w-0 break-words">{{item.name??`#${item.id}`}}<span v-if="item.name&&(duplicates.get(item.name)??0)>1" class="ml-1 text-xs text-muted-foreground">#{{item.id}}</span></span></Button>
              <Skeleton v-if="['idle','loading','interrupted'].includes(physical.status)" class="h-8 w-full" />
              <span v-else-if="physical.status==='success'&&!physical.data?.items.length" class="p-2 text-sm text-muted-foreground">{{t('adminStatistics.noOptions')}}</span>
            </div>
            <Button v-if="physical.data&&BigInt(physical.data.nextOffset)<BigInt(physical.data.total)" variant="ghost" size="sm" :disabled="physical.status==='loading'" @click="emit('options','PHYSICAL','',true,preview)">{{t('adminStatistics.moreOptions')}}</Button>
          </section>
        </div>
      </PopoverContent>
    </Popover>
  </Field>
</template>
