<script setup lang="ts">
import { ref, watch } from "vue";
import { Loader2 } from "lucide-vue-next";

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

const props = defineProps<{
  open: boolean;
  modelName: string;
  pending: boolean;
  error: string | null;
}>();

const emit = defineEmits<{
  "update:open": [open: boolean];
  submit: [name: string | undefined];
}>();

const name = ref("");

watch(
  () => props.open,
  (open) => {
    if (open) name.value = "";
  },
);

function close(): void {
  if (!props.pending) emit("update:open", false);
}

function submit(): void {
  if (props.pending) return;
  const normalized = name.value.trim();
  emit("submit", normalized || undefined);
}
</script>

<template>
  <Dialog :open="open" @update:open="(value) => (value ? emit('update:open', true) : close())">
    <DialogContent class="border-gray-200 bg-white sm:max-w-lg" :show-close-button="!pending">
      <DialogHeader>
        <DialogTitle>{{ $t("lifecycle.quickPublish.title") }}</DialogTitle>
        <DialogDescription>
          {{ $t("lifecycle.quickPublish.description", { model: modelName }) }}
        </DialogDescription>
      </DialogHeader>

      <div class="space-y-2">
        <Label for="quick-publish-name">{{ $t("lifecycle.quickPublish.nameLabel") }}</Label>
        <Input
          id="quick-publish-name"
          v-model="name"
          :disabled="pending"
          :placeholder="$t('lifecycle.quickPublish.namePlaceholder', { model: modelName })"
          @keydown.enter.prevent="submit"
        />
        <p class="text-xs leading-5 text-gray-500">
          {{ $t("lifecycle.quickPublish.nameHelp") }}
        </p>
      </div>

      <p v-if="error" class="rounded-lg border border-red-200 bg-red-50 p-3 text-sm text-red-700">
        {{ error }}
      </p>

      <DialogFooter>
        <Button variant="ghost" class="w-full text-gray-600 sm:w-auto" :disabled="pending" @click="close">
          {{ $t("common.cancel") }}
        </Button>
        <Button class="w-full sm:w-auto" :disabled="pending" @click="submit">
          <Loader2 v-if="pending" class="mr-1.5 h-4 w-4 animate-spin" />
          {{ $t("lifecycle.quickPublish.submit") }}
        </Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>
</template>
