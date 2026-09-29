<script setup lang="ts">
import { ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";

const props = defineProps<{ username: string; password: string | null }>();
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();
const copyFailed = ref(false);
watch(() => props.password, () => { copyFailed.value = false; });

async function copyPassword() {
  if (!props.password) return;
  try { await navigator.clipboard.writeText(props.password); }
  catch { copyFailed.value = true; }
}
</script>

<template>
  <Dialog :open="password !== null" @update:open="(open) => { if (!open) emit('close'); }">
    <DialogContent :show-close-button="false" @escape-key-down.prevent @pointer-down-outside.prevent @interact-outside.prevent>
      <DialogHeader><DialogTitle>{{ t("userPage.passwordResultTitle") }}</DialogTitle></DialogHeader>
      <p class="text-sm text-gray-600">{{ t("userPage.passwordOneTime") }}</p>
      <div class="space-y-2">
        <label class="block text-sm font-medium" for="issued-user-name">{{ t("userPage.username") }}</label>
        <Input id="issued-user-name" :model-value="username" readonly autocomplete="off" />
      </div>
      <div class="space-y-2">
        <label class="block text-sm font-medium" for="issued-user-password">{{ t("userPage.generatedPassword") }}</label>
        <Input id="issued-user-password" :model-value="password ?? ''" readonly autocomplete="off" spellcheck="false" class="font-mono" />
      </div>
      <p v-if="copyFailed" role="alert" class="text-sm text-red-700">{{ t("userPage.copyFailed") }}</p>
      <DialogFooter>
        <Button variant="outline" @click="copyPassword">{{ t("userPage.copy") }}</Button>
        <Button @click="emit('close')">{{ t("userPage.passwordAcknowledge") }}</Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>
</template>
