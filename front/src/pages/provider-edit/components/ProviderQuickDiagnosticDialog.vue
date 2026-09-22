<template>
  <Dialog :open="open" @update:open="(value) => emit('update:open', value)">
    <DialogContent class="flex max-h-[92dvh] flex-col p-0 sm:max-w-lg">
      <DialogHeader class="border-b border-gray-100 px-4 py-4 text-left sm:px-6">
        <DialogTitle>{{ $t("providerEditPage.diagnostics.quickTitle") }}</DialogTitle>
        <DialogDescription>{{ label }}</DialogDescription>
      </DialogHeader>
      <div class="min-h-0 flex-1 space-y-4 overflow-y-auto px-4 py-4 sm:px-6">
        <div v-if="needsReferenceModel" class="space-y-1.5">
          <Label>{{ $t("providerEditPage.diagnostics.referenceModel") }}</Label>
          <Select :model-value="referenceModelId === null ? undefined : String(referenceModelId)" @update:model-value="(value) => emit('update:referenceModelId', Number(value))">
            <SelectTrigger class="w-full"><SelectValue :placeholder="$t('providerEditPage.diagnostics.selectReferenceModel')" /></SelectTrigger>
            <SelectContent>
              <SelectItem v-for="option in referenceModels" :key="option.value" :value="String(option.value)">{{ option.label }}</SelectItem>
            </SelectContent>
          </Select>
        </div>
        <div v-if="needsHostModel" class="space-y-1.5">
          <Label>{{ $t("providerEditPage.diagnostics.hostModel") }}</Label>
          <Select :model-value="hostModelId === null ? undefined : String(hostModelId)" @update:model-value="(value) => emit('update:hostModelId', Number(value))">
            <SelectTrigger class="w-full"><SelectValue :placeholder="$t('providerEditPage.diagnostics.selectHost')" /></SelectTrigger>
            <SelectContent>
              <SelectItem v-for="option in hostModels" :key="option.value" :value="String(option.value)">{{ option.label }}</SelectItem>
            </SelectContent>
          </Select>
        </div>
        <div class="rounded-lg border border-gray-200 bg-gray-50 p-3">
          <div v-if="loading" class="flex items-center gap-2 text-sm text-gray-500"><Loader2 class="h-4 w-4 animate-spin" />{{ $t("providerEditPage.diagnostics.previewing") }}</div>
          <p v-else-if="error" class="text-sm text-red-600">{{ error }}</p>
          <template v-else-if="preview">
            <div class="grid grid-cols-2 gap-3 text-sm">
              <div><p class="text-xs text-gray-500">{{ $t("providerEditPage.diagnostics.maxRequests") }}</p><p class="mt-1 font-semibold">{{ preview.max_requests }}</p></div>
              <div><p class="text-xs text-gray-500">{{ $t("providerEditPage.diagnostics.images") }}</p><p class="mt-1 font-semibold">{{ preview.involved_images }}</p></div>
            </div>
            <p class="mt-3 text-xs text-gray-600">{{ $t("providerEditPage.diagnostics.consumer") }}: {{ preview.consumer.name }} · {{ preview.consumer.key_prefix }}••••{{ preview.consumer.key_last4 }}</p>
            <ul v-if="excludedItems.length" class="mt-3 space-y-1 text-xs text-amber-700">
              <li v-for="item in excludedItems" :key="`${item.model_id}:${item.case_id}`">{{ item.model_name }}: {{ item.exclusion_reason }}</li>
            </ul>
          </template>
          <p v-else class="text-sm text-gray-500">{{ $t("providerEditPage.diagnostics.completeSelections") }}</p>
        </div>
      </div>
      <DialogFooter class="border-t border-gray-100 px-4 py-4 sm:px-6">
        <Button variant="ghost" @click="emit('update:open', false)">{{ $t("common.cancel") }}</Button>
        <Button :disabled="loading || !preview || preview.max_requests === 0 || (needsHostModel && hostModelId === null)" @click="emit('confirm')">{{ $t("providerEditPage.diagnostics.start") }}</Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import { Loader2 } from "lucide-vue-next";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import type { ModelDiagnosticPlan } from "@/services/types";

const props = defineProps<{
  open: boolean;
  label: string;
  needsReferenceModel: boolean;
  needsHostModel: boolean;
  referenceModels: Array<{ value: number; label: string }>;
  hostModels: Array<{ value: number; label: string }>;
  referenceModelId: number | null;
  hostModelId: number | null;
  preview: ModelDiagnosticPlan | null;
  loading: boolean;
  error: string | null;
}>();
const emit = defineEmits<{
  "update:open": [value: boolean];
  "update:referenceModelId": [value: number | null];
  "update:hostModelId": [value: number | null];
  confirm: [];
}>();
const { t: $t } = useI18n();
const excludedItems = computed(() => props.preview?.items.filter((item) => !item.executable) ?? []);
</script>
