<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { Loader2 } from "lucide-vue-next";
import { useI18n } from "vue-i18n";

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
  targetName: string;
  loading: boolean;
}>();

const emit = defineEmits<{
  "update:open": [value: boolean];
  confirm: [apiKey: string];
}>();

const { t } = useI18n();
const apiKey = ref("");
const canSubmit = computed(() => apiKey.value.length > 0 && !props.loading);

watch(
  () => props.open,
  (open) => {
    if (open) apiKey.value = "";
  },
);

function handleOpenChange(open: boolean) {
  if (props.loading) return;
  emit("update:open", open);
}

function submit() {
  if (!canSubmit.value) return;
  emit("confirm", apiKey.value);
}
</script>

<template>
  <Dialog :open="open" @update:open="handleOpenChange">
    <DialogContent layer="nested" class="border border-gray-200 bg-white p-0 sm:max-w-lg">
      <DialogHeader class="border-b border-gray-100 px-4 py-4 sm:px-6">
        <DialogTitle class="text-lg font-semibold text-gray-900">
          {{ t("apiKeyPage.setSecret.title", { name: targetName }) }}
        </DialogTitle>
        <DialogDescription class="text-left text-sm leading-6 text-gray-500">
          {{ t("apiKeyPage.setSecret.description") }}
        </DialogDescription>
      </DialogHeader>

      <form class="space-y-2 px-4 py-5 sm:px-6" @submit.prevent="submit">
        <Label for="api-key-explicit-secret">
          {{ t("apiKeyPage.setSecret.label") }}
        </Label>
        <Input
          id="api-key-explicit-secret"
          v-model="apiKey"
          type="text"
          autocomplete="off"
          autocapitalize="off"
          spellcheck="false"
          class="font-mono"
          :placeholder="t('apiKeyPage.setSecret.placeholder')"
          :disabled="loading"
        />
        <p class="text-xs leading-5 text-gray-500">
          {{ t("apiKeyPage.setSecret.help") }}
        </p>
      </form>

      <DialogFooter class="border-t border-gray-100 px-4 py-4 sm:px-6">
        <Button
          variant="ghost"
          class="w-full sm:w-auto"
          :disabled="loading"
          @click="handleOpenChange(false)"
        >
          {{ t("common.cancel") }}
        </Button>
        <Button
          class="w-full sm:w-auto"
          :disabled="!canSubmit"
          @click="submit"
        >
          <Loader2 v-if="loading" class="h-4 w-4 animate-spin" />
          {{ t("apiKeyPage.setSecret.confirm") }}
        </Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>
</template>
