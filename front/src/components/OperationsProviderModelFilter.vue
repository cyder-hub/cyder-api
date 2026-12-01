<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { Check, ChevronRight, ChevronsUpDown, Search } from "lucide-vue-next";
import { Field, FieldLabel } from "@/components/ui/field";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Skeleton } from "@/components/ui/skeleton";
import AdminReadNotice from "@/components/AdminReadNotice.vue";
import type { AdminFilters } from "@/services/types/adminStatistics";
import type { AdminOptionPage } from "@/composables/adminStatisticsBlocks";
import type { AdminReadValue } from "@/composables/adminStatisticsRead";
const props=defineProps<{filters:AdminFilters;provider:AdminReadValue<AdminOptionPage>;physical:AdminReadValue<AdminOptionPage>;names:Record<string,string>;disabled?:boolean;compact?:boolean}>();
const emit=defineEmits<{select:[filters:Pick<AdminFilters,"provider_id"|"physical_model_id">,names:Record<string,string>];options:[kind:"PROVIDER"|"PHYSICAL",search:string,more:boolean,providerId?:string|null];close:[];retry:[kind:"PROVIDER"|"PHYSICAL"]}>();
const {t}=useI18n();
const open=ref(false),providerDraft=ref(""),physicalDraft=ref("");
const preview=ref<string|null>(null),previewName=ref("");
const hasSelection=computed(()=>Boolean(props.filters.physical_model_id||props.filters.provider_id));
const label=computed(()=>props.filters.physical_model_id?props.names[`PHYSICAL:${props.filters.physical_model_id}`]??`#${props.filters.physical_model_id}`:props.filters.provider_id?props.names[`PROVIDER:${props.filters.provider_id}`]??`#${props.filters.provider_id}`:t("adminStatistics.all"));
function previewProvider(id:string|null,name="") {preview.value=id;previewName.value=name;physicalDraft.value="";emit("options","PHYSICAL","",false,id);}
watch(open,value=>{if(value){providerDraft.value="";preview.value=props.filters.provider_id??null;previewName.value=preview.value?props.names[`PROVIDER:${preview.value}`]??`#${preview.value}`:"";emit("options","PROVIDER","",false);previewProvider(preview.value,previewName.value);}else emit("close");});
function selectProvider(id?:string,name?:string|null){emit("select",{provider_id:id,physical_model_id:undefined},id&&name?{[`PROVIDER:${id}`]:name}:{});open.value=false;}
function selectPhysical(id:string,name:string|null){emit("select",{provider_id:preview.value??undefined,physical_model_id:id},{...(name?{[`PHYSICAL:${id}`]:name}:{}),...(preview.value&&previewName.value?{[`PROVIDER:${preview.value}`]:previewName.value}:{})});open.value=false;}
const duplicates=computed(()=>{const names=new Map<string,number>();for(const item of props.physical.data?.items??[])if(item.name)names.set(item.name,(names.get(item.name)??0)+1);return names;});
</script>
<template>
  <Field class="min-w-0" :class="compact && 'gap-0'" data-admin-provider-model>
    <FieldLabel
      v-if="!compact"
      for="admin-provider-model"
      class="text-xs font-medium text-gray-700"
    >{{ t('adminStatistics.providerModel') }}</FieldLabel>
    <Popover v-model:open="open">
      <PopoverTrigger as-child>
        <Button
          id="admin-provider-model"
          variant="outline"
          class="h-9 min-h-0 sm:h-9 sm:min-h-0 w-full min-w-0 justify-between gap-2 rounded-lg border-gray-200 px-3 text-xs font-normal shadow-none transition-colors hover:bg-gray-50"
          :class="hasSelection ? 'border-gray-300 bg-gray-50/80 text-gray-900' : 'bg-white text-gray-700'"
          :disabled="disabled"
          data-admin-provider-model-trigger
        >
          <span class="flex min-w-0 items-center gap-1.5">
            <span v-if="compact" class="shrink-0 text-xs text-gray-400">{{ t('adminStatistics.providerModel') }}</span>
            <span class="min-w-0 truncate" :class="hasSelection && 'font-medium text-gray-900'">{{ label }}</span>
          </span>
          <ChevronsUpDown class="size-3.5 shrink-0 text-gray-400" aria-hidden="true" />
        </Button>
      </PopoverTrigger>
      <PopoverContent
        align="start"
        :collision-padding="12"
        class="w-[min(44rem,calc(100vw-2rem))] overflow-hidden rounded-xl border-gray-200/90 bg-white p-0 shadow-md"
      >
        <div class="border-b border-gray-100 bg-gray-50/60 px-2 py-1.5">
          <Button
            variant="ghost"
            size="sm"
            class="h-8 min-h-0 sm:h-8 sm:min-h-0 w-full justify-between rounded-md px-2.5 text-xs"
            :class="!hasSelection ? 'bg-white font-medium text-gray-900 shadow-2xs' : 'text-gray-600 hover:bg-white hover:text-gray-900'"
            @click="selectProvider()"
          >
            <span>{{ t('adminStatistics.allProvidersModels') }}</span>
            <Check v-if="!hasSelection" class="size-3.5 shrink-0 text-gray-700" aria-hidden="true" />
          </Button>
        </div>

        <div class="grid min-w-0 divide-y divide-gray-100 sm:grid-cols-2 sm:divide-x sm:divide-y-0">
          <!-- Providers Column -->
          <section class="min-w-0 p-3">
            <h3 class="mb-2 text-[11px] font-medium text-gray-500">
              {{ t('adminStatistics.identities.PROVIDER') }}
            </h3>
            <form class="flex min-w-0 gap-1.5" @submit.prevent="emit('options', 'PROVIDER', providerDraft, false)">
              <Input
                v-model="providerDraft"
                class="h-8 min-w-0 bg-white text-xs"
                :placeholder="t('adminStatistics.searchOptions', { name: t('adminStatistics.identities.PROVIDER') })"
                :aria-label="t('adminStatistics.searchOptions', { name: t('adminStatistics.identities.PROVIDER') })"
                :maxlength="128"
              />
              <Button
                type="submit"
                variant="outline"
                size="icon"
                class="size-8 min-h-0 sm:size-8 sm:min-h-0 shrink-0 rounded-md border-gray-200 bg-white text-gray-600 shadow-none hover:bg-gray-50 hover:text-gray-900"
                :aria-label="t('adminStatistics.search')"
              >
                <Search class="size-3.5" aria-hidden="true" />
              </Button>
            </form>
            <AdminReadNotice v-if="provider.status === 'failure'" :issue="provider.issue" class="mt-2 mb-0" @retry="emit('retry', 'PROVIDER')" />
            <div class="mt-2 flex max-h-52 min-w-0 flex-col gap-0.5 overflow-y-auto">
              <div
                v-for="item in provider.data?.items ?? []"
                :key="item.id"
                class="flex min-w-0 items-center gap-0.5 rounded-md"
                :class="preview === item.id && 'bg-gray-100/80'"
              >
                <Button
                  variant="ghost"
                  class="h-auto min-h-8 sm:min-h-8 min-w-0 flex-1 justify-between gap-2 rounded-md px-2.5 py-1.5 text-left text-xs whitespace-normal font-normal hover:bg-gray-100/80"
                  :class="filters.provider_id === item.id && !filters.physical_model_id ? 'font-medium text-gray-900' : 'text-gray-700'"
                  :data-admin-provider="item.id"
                  @click="selectProvider(item.id, item.name)"
                >
                  <span class="min-w-0 break-words">{{ item.name ?? `#${item.id}` }}</span>
                  <Check v-if="filters.provider_id === item.id && !filters.physical_model_id" class="size-3.5 shrink-0 text-gray-700" aria-hidden="true" />
                </Button>
                <Button
                  variant="ghost"
                  size="icon"
                  class="size-7 min-h-0 sm:size-7 sm:min-h-0 shrink-0 rounded-md text-gray-400 hover:bg-gray-200/70 hover:text-gray-900"
                  :class="preview === item.id && 'text-gray-900'"
                  :aria-label="t('adminStatistics.providerChildren', { name: item.name ?? `#${item.id}` })"
                  :aria-pressed="preview === item.id"
                  :data-admin-provider-children="item.id"
                  @click="previewProvider(item.id, item.name ?? `#${item.id}`)"
                >
                  <ChevronRight class="size-3.5" aria-hidden="true" />
                </Button>
              </div>
              <div v-if="['idle', 'loading', 'interrupted'].includes(provider.status)" class="space-y-1.5 py-1">
                <Skeleton class="h-7 w-full rounded-md" />
                <Skeleton class="h-7 w-4/5 rounded-md" />
              </div>
            </div>
            <Button
              v-if="provider.data && BigInt(provider.data.nextOffset) < BigInt(provider.data.total)"
              variant="ghost"
              size="sm"
              class="mt-1.5 h-7 min-h-0 sm:h-7 sm:min-h-0 w-full text-xs text-gray-500 hover:text-gray-900"
              :disabled="provider.status === 'loading'"
              @click="emit('options', 'PROVIDER', '', true)"
            >{{ t('adminStatistics.moreOptions') }}</Button>
          </section>

          <!-- Physical Models Column -->
          <section class="min-w-0 p-3">
            <h3 class="mb-2 truncate text-[11px] font-medium text-gray-500">
              {{ previewName || t('adminStatistics.identities.PHYSICAL') }}
            </h3>
            <form class="flex min-w-0 gap-1.5" @submit.prevent="emit('options', 'PHYSICAL', physicalDraft, false, preview)">
              <Input
                v-model="physicalDraft"
                class="h-8 min-w-0 bg-white text-xs"
                :placeholder="t('adminStatistics.searchOptions', { name: t('adminStatistics.identities.PHYSICAL') })"
                :aria-label="t('adminStatistics.searchOptions', { name: t('adminStatistics.identities.PHYSICAL') })"
                :maxlength="128"
              />
              <Button
                type="submit"
                variant="outline"
                size="icon"
                class="size-8 min-h-0 sm:size-8 sm:min-h-0 shrink-0 rounded-md border-gray-200 bg-white text-gray-600 shadow-none hover:bg-gray-50 hover:text-gray-900"
                :aria-label="t('adminStatistics.search')"
              >
                <Search class="size-3.5" aria-hidden="true" />
              </Button>
            </form>
            <AdminReadNotice v-if="physical.status === 'failure'" :issue="physical.issue" class="mt-2 mb-0" @retry="emit('retry', 'PHYSICAL')" />
            <div class="mt-2 flex max-h-52 min-w-0 flex-col gap-0.5 overflow-y-auto">
              <Button
                v-if="preview"
                variant="ghost"
                class="h-8 min-h-0 sm:h-8 sm:min-h-0 justify-start rounded-md px-2.5 text-xs font-medium text-gray-700 hover:bg-gray-100/80"
                @click="selectProvider(preview, previewName)"
              >{{ t('adminStatistics.onlyProvider') }}</Button>
              <Button
                v-for="item in physical.data?.items ?? []"
                :key="item.id"
                variant="ghost"
                class="h-auto min-h-8 sm:min-h-8 min-w-0 justify-between gap-2 rounded-md px-2.5 py-1.5 text-left text-xs whitespace-normal font-normal hover:bg-gray-100/80"
                :class="filters.physical_model_id === item.id ? 'bg-gray-100/90 font-medium text-gray-900' : 'text-gray-700'"
                :data-admin-physical="item.id"
                @click="selectPhysical(item.id, item.name)"
              >
                <span class="min-w-0 break-words">
                  {{ item.name ?? `#${item.id}` }}<span v-if="item.name && (duplicates.get(item.name) ?? 0) > 1" class="ml-1 font-mono text-[11px] text-gray-400">#{{ item.id }}</span>
                </span>
                <Check v-if="filters.physical_model_id === item.id" class="size-3.5 shrink-0 text-gray-700" aria-hidden="true" />
              </Button>
              <div v-if="['idle', 'loading', 'interrupted'].includes(physical.status)" class="space-y-1.5 py-1">
                <Skeleton class="h-7 w-full rounded-md" />
                <Skeleton class="h-7 w-4/5 rounded-md" />
              </div>
              <span
                v-else-if="physical.status === 'success' && !physical.data?.items.length"
                class="py-4 text-center text-xs text-gray-400"
              >{{ t('adminStatistics.noOptions') }}</span>
            </div>
            <Button
              v-if="physical.data && BigInt(physical.data.nextOffset) < BigInt(physical.data.total)"
              variant="ghost"
              size="sm"
              class="mt-1.5 h-7 min-h-0 sm:h-7 sm:min-h-0 w-full text-xs text-gray-500 hover:text-gray-900"
              :disabled="physical.status === 'loading'"
              @click="emit('options', 'PHYSICAL', '', true, preview)"
            >{{ t('adminStatistics.moreOptions') }}</Button>
          </section>
        </div>
      </PopoverContent>
    </Popover>
  </Field>
</template>
