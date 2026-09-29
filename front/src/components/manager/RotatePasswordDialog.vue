<script setup lang="ts">
import ChangePasswordDialog from "@/components/account/ChangePasswordDialog.vue";
import type { ManagerTotpState } from "@/services/types";

defineProps<{ open: boolean; totpState: ManagerTotpState }>();
const emit = defineEmits<{ (event: "update:open", value: boolean): void }>();
</script>

<template>
  <ChangePasswordDialog :open="open" :totp-state="totpState" @update:open="emit('update:open', $event)" />
</template>
