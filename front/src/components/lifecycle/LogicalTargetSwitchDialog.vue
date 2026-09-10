<script setup lang="ts">
import { computed, ref, watch } from "vue";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import type {
  LogicalModelDetail,
  ModelSummaryItem,
  ProviderSummaryItem,
} from "@/services/types";

const props = defineProps<{
  open: boolean;
  detail: LogicalModelDetail | null;
  models: ModelSummaryItem[];
  providers: ProviderSummaryItem[];
}>();

const emit = defineEmits<{
  "update:open": [open: boolean];
  submit: [targetModelId: number];
}>();

const selectedId = ref("");
const candidates = computed(() =>
  props.models.filter(
    (model) =>
      model.model_kind === props.detail?.logical_model.model_kind &&
      model.id !== props.detail?.logical_model.target_model_id,
  ),
);
const selected = computed(() =>
  candidates.value.find((model) => String(model.id) === selectedId.value) ?? null,
);
const provider = computed(() =>
  props.providers.find((item) => item.id === selected.value?.provider_id) ?? null,
);

watch(
  () => props.open,
  (open) => {
    if (open) selectedId.value = "";
  },
);

function submit(): void {
  const id = Number(selectedId.value);
  if (Number.isSafeInteger(id) && id > 0) emit("submit", id);
}
</script>

<template>
  <Dialog :open="open" @update:open="(value) => emit('update:open', value)">
    <DialogContent class="border-gray-200 bg-white sm:max-w-lg">
      <DialogHeader>
        <DialogTitle>{{ $t("lifecycle.switch.selectTitle") }}</DialogTitle>
        <DialogDescription>
          {{ $t("lifecycle.switch.selectDescription", { name: detail?.logical_model.public_name ?? '' }) }}
        </DialogDescription>
      </DialogHeader>

      <div class="space-y-3">
        <div class="rounded-lg border border-gray-200 px-3 py-3 text-sm">
          <p class="text-xs text-gray-500">{{ $t("lifecycle.currentTarget") }}</p>
          <p class="mt-1 font-mono text-gray-900">
            {{ detail?.target.provider.provider_key }}/{{ detail?.target.public_name }}
          </p>
          <p class="mt-1 text-xs text-gray-500">#{{ detail?.target.id }}</p>
        </div>

        <Select v-model="selectedId">
          <SelectTrigger class="w-full">
            <SelectValue :placeholder="$t('lifecycle.switch.targetPlaceholder')" />
          </SelectTrigger>
          <SelectContent>
            <SelectItem v-for="model in candidates" :key="model.id" :value="String(model.id)">
              {{ model.provider_key }}/{{ model.public_name }} · #{{ model.id }}
            </SelectItem>
          </SelectContent>
        </Select>

        <div v-if="selected" class="space-y-2 border-y border-gray-100 py-3 text-sm">
          <div class="flex items-center justify-between gap-3">
            <span class="text-gray-500">{{ $t("lifecycle.switch.modelState") }}</span>
            <Badge variant="outline" class="font-mono text-[11px]">
              {{ selected.is_enabled ? $t("common.enabled") : $t("common.disabled") }}
            </Badge>
          </div>
          <div class="flex items-center justify-between gap-3">
            <span class="text-gray-500">{{ $t("lifecycle.switch.providerState") }}</span>
            <Badge variant="outline" class="font-mono text-[11px]">
              {{ provider?.is_enabled ? $t("common.enabled") : $t("common.disabled") }}
            </Badge>
          </div>
          <p class="text-xs leading-5 text-gray-500">
            {{ $t("lifecycle.switch.disabledBindingHelp") }}
          </p>
        </div>

        <p v-if="candidates.length === 0" class="text-sm text-gray-500">
          {{ $t("lifecycle.switch.noCandidates") }}
        </p>
      </div>

      <DialogFooter>
        <Button variant="ghost" class="w-full text-gray-600 sm:w-auto" @click="emit('update:open', false)">
          {{ $t("common.cancel") }}
        </Button>
        <Button class="w-full sm:w-auto" :disabled="!selected" @click="submit">
          {{ $t("lifecycle.switch.preview") }}
        </Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>
</template>
