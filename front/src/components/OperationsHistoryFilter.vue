<script setup lang="ts">
import { computed, onUnmounted, watch } from "vue";
import { useI18n } from "vue-i18n";
import { Field, FieldLabel, FieldDescription } from "@/components/ui/field";
import { Select, SelectTrigger, SelectValue, SelectContent, SelectGroup, SelectItem } from "@/components/ui/select";
import { Input } from "@/components/ui/input";
import { Button } from "@/components/ui/button";
import { Popover, PopoverTrigger, PopoverContent } from "@/components/ui/popover";
import { createOperationsHistoryOptionsState } from "@/composables/operationsHistoryOptionsState";
import { getOperationsStatisticsOptions } from "@/services/statistics";
import type { OperationsOptionsRequest, OperationsStatisticsPage } from "@/services/types/operationsStatistics";

const props = defineProps<{ kind:NonNullable<OperationsOptionsRequest['kind']>; selected?:string|null; page?:OperationsStatisticsPage|null; scope?:OperationsOptionsRequest; scopeKey?:string; disabled?:boolean }>();
const emit=defineEmits<{ select:[string|undefined] }>();
const { t }=useI18n();
const state=createOperationsHistoryOptionsState(getOperationsStatisticsOptions,()=>t('usageStatistics.optionsFailed'));
const {items,next,loading,error,search,load}=state;
const label=computed(()=>t(`operationsStatistics.identities.${props.kind}`));
const historyScope=computed<OperationsOptionsRequest|null>(()=>props.scope ?? (props.page ? {
  range:props.page.current.range,view:props.page.view,grouping:props.page.grouping,metric:props.page.metric,
  filters:props.page.filters,expected_definition:props.page.definition,
}:null));
const options=computed(()=>props.selected && !items.value.some(item=>item.id===props.selected)
  ? [{id:props.selected,name:null},...items.value] : items.value);

const selectedLabel = computed(() => props.selected
  ? options.value.find(item => item.id === props.selected)?.name ?? `#${props.selected}`
  : t('usageStatistics.allEntities'));

watch(()=>[historyScope.value,props.scopeKey,props.kind,props.disabled] as const,()=>{
  const key=JSON.stringify([props.kind,props.scopeKey ?? historyScope.value,historyScope.value?.expected_definition,historyScope.value?.range?.start_ms]);
  state.updateScope(historyScope.value ? {...historyScope.value,kind:props.kind} : null,key,!!props.disabled);
},{immediate:true});
onUnmounted(()=>state.dispose());
</script>

<template>
  <Field class="min-w-0" :data-history-kind="kind">
    <FieldLabel :for="`history-${kind}`">{{ label }}</FieldLabel>
    <div class="flex min-w-0 gap-2">
      <div class="min-w-0 flex-1"><Select :disabled="disabled || !historyScope" :model-value="selected ?? 'ALL'" @update:model-value="emit('select', $event === 'ALL' ? undefined : String($event))"><SelectTrigger :id="`history-${kind}`" class="w-full"><SelectValue>{{ selectedLabel }}</SelectValue></SelectTrigger><SelectContent><SelectGroup>
        <SelectItem value="ALL">{{ t('usageStatistics.allEntities') }}</SelectItem>
        <SelectItem v-for="item in options" :key="item.id" :value="item.id" :data-history-id="item.id">{{ item.name ?? `#${item.id}` }}</SelectItem>
      </SelectGroup></SelectContent></Select></div>
      <Popover>
        <PopoverTrigger as-child><Button variant="outline" size="sm" :disabled="disabled || !historyScope" :aria-label="t('operationsStatistics.searchIdentity', {name:label})">{{ t('usageStatistics.search') }}</Button></PopoverTrigger>
        <PopoverContent align="end" class="w-72 max-w-[calc(100vw-2rem)]">
          <form class="flex gap-2" @submit.prevent="load()">
            <Input v-model="search" :aria-label="t('operationsStatistics.searchIdentity', {name:label})" :placeholder="label" />
            <Button type="submit" size="sm" :disabled="loading">{{ t('usageStatistics.search') }}</Button>
          </form>
          <FieldDescription class="mt-2">{{ t('operationsStatistics.historyScope') }}</FieldDescription>
        </PopoverContent>
      </Popover>
    </div>
    <FieldDescription v-if="loading" role="status">{{ t('usageStatistics.loading') }}</FieldDescription>
    <p v-if="error" role="alert" class="text-xs text-destructive">{{ error }}</p>
    <Button v-if="next !== null" class="self-start" variant="ghost" size="sm" :disabled="loading || disabled" @click="load(false)">{{ t('operationsStatistics.moreOptions') }}</Button>
  </Field>
</template>
