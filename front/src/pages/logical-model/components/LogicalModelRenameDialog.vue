<script setup lang="ts">
import { nextTick, ref, watch } from "vue";

import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import type { LogicalModelDetail } from "@/services/types";

const props = defineProps<{ open: boolean; detail: LogicalModelDetail | null }>();
const emit = defineEmits<{
  "update:open": [open: boolean];
  submit: [name: string];
}>();
const name = ref("");
const input = ref<HTMLInputElement | null>(null);
const validName = /^[A-Za-z0-9](?:[A-Za-z0-9._-]{0,126}[A-Za-z0-9])?$/;

watch(
  () => props.open,
  async (open) => {
    if (!open) return;
    name.value = props.detail?.logical_model.public_name ?? "";
    await nextTick();
    input.value?.focus();
    input.value?.select();
  },
);

function submit(): void {
  const normalized = name.value.trim();
  if (!validName.test(normalized) || normalized === props.detail?.logical_model.public_name) return;
  emit("submit", normalized);
}
</script>

<template>
  <Dialog :open="open" @update:open="(value) => emit('update:open', value)">
    <DialogContent class="border-gray-200 bg-white sm:max-w-lg">
      <form @submit.prevent="submit">
        <DialogHeader>
          <DialogTitle>{{ $t("logicalModelPage.rename.title") }}</DialogTitle>
          <DialogDescription>{{ $t("logicalModelPage.rename.description") }}</DialogDescription>
        </DialogHeader>
        <div class="space-y-1.5 py-5">
          <Label for="logical-model-rename">{{ $t("logicalModelPage.form.name") }}</Label>
          <Input id="logical-model-rename" ref="input" v-model="name" maxlength="128" autocomplete="off" />
          <p class="text-xs leading-5 text-gray-500">{{ $t("logicalModelPage.rename.help") }}</p>
        </div>
        <DialogFooter class="flex-col gap-2 sm:flex-row sm:justify-end">
          <Button type="button" variant="ghost" class="w-full sm:w-auto" @click="emit('update:open', false)">{{ $t("common.cancel") }}</Button>
          <Button type="submit" class="w-full sm:w-auto" :disabled="!validName.test(name.trim()) || name.trim() === detail?.logical_model.public_name">{{ $t("logicalModelPage.rename.review") }}</Button>
        </DialogFooter>
      </form>
    </DialogContent>
  </Dialog>
</template>
