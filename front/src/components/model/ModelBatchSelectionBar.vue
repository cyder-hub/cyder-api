<script setup lang="ts">
import { useI18n } from "vue-i18n";
import { ListChecks } from "lucide-vue-next";
import { Button } from "@/components/ui/button";
import { Label } from "@/components/ui/label";
import { Checkbox } from "@/components/ui/checkbox";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Pagination, PaginationContent, PaginationNext, PaginationPrevious } from "@/components/ui/pagination";
const { t }=useI18n();
const props=defineProps<{selected:number;all:boolean;total:number;limit:boolean;prefix:string}>();
const page=defineModel<number>("page",{required:true});
const pageSize=defineModel<number>("pageSize",{required:true});
const emit=defineEmits<{selectPage:[checked:boolean];open:[]}>();
</script>
<template>
  <div class="flex flex-col gap-3 text-sm sm:flex-row sm:flex-wrap sm:items-center sm:justify-between" data-model-batch-selection>
    <div class="flex flex-wrap items-center gap-3">
      <Checkbox :id="`${prefix}-select-page`" :model-value="all" :disabled="total===0" :aria-label="t('modelBatch.selectPage')" @update:model-value="emit('selectPage',$event===true)" />
      <Label :for="`${prefix}-select-page`" class="cursor-pointer text-xs text-gray-600">{{ t("modelBatch.selectPage") }}</Label>
      <span class="text-xs text-gray-600" aria-live="polite">{{ t("modelBatch.selected",{count:selected,max:100}) }}</span>
      <Button variant="outline" size="sm" :disabled="selected===0 || selected>100" @click="emit('open')"><ListChecks class="size-4" />{{ t("modelBatch.open") }}</Button>
    </div>
    <div class="flex items-center gap-2">
      <Select :model-value="String(pageSize)" @update:model-value="pageSize=Number($event);page=1"><SelectTrigger class="w-20" :aria-label="t('modelBatch.pageSize')"><SelectValue /></SelectTrigger><SelectContent><SelectItem v-for="size in [20,50,100]" :key="size" :value="String(size)">{{ size }}</SelectItem></SelectContent></Select>
      <Pagination v-model:page="page" :items-per-page="pageSize" :total="total" class="w-auto"><PaginationContent><PaginationPrevious /><span class="px-2 text-xs text-gray-600">{{ t("modelBatch.pagination",{page,pages:Math.max(1,Math.ceil(props.total/pageSize)),count:total}) }}</span><PaginationNext /></PaginationContent></Pagination>
    </div>
    <p v-if="limit" class="w-full text-xs text-red-700" role="alert">{{ t("modelBatch.limit") }}</p>
  </div>
</template>
