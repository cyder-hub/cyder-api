<script setup lang="ts">
import { ref, watch } from "vue";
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
import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import type { AccountCurrency } from "@/services/types";

const props = defineProps<{
  open: boolean;
  currency: AccountCurrency;
  busy: boolean;
}>();
const emit = defineEmits<{
  (event: "update:open", value: boolean): void;
  (event: "submit", currency: AccountCurrency): void;
}>();
const { t } = useI18n();
const selection = ref<AccountCurrency>(props.currency);

watch(
  () => props.open,
  (open) => {
    if (open) selection.value = props.currency === "CNY" ? "USD" : "CNY";
  },
);
</script>

<template>
  <Dialog :open="open" @update:open="!busy && emit('update:open', $event)">
    <DialogContent layer="nested" class="sm:max-w-md">
      <form @submit.prevent="emit('submit', selection)">
        <DialogHeader>
          <DialogTitle>{{ t("creditAccount.currencyChange.title") }}</DialogTitle>
          <DialogDescription>
            {{ t("creditAccount.currencyChange.description") }}
          </DialogDescription>
        </DialogHeader>
        <div class="space-y-1.5 py-5">
          <Label>{{ t("creditAccount.currency") }}</Label>
          <Select
            :model-value="selection"
            :disabled="busy"
            @update:model-value="selection = $event as AccountCurrency"
          >
            <SelectTrigger class="w-full"><SelectValue /></SelectTrigger>
            <SelectContent :body-lock="false">
              <SelectItem value="CNY">CNY</SelectItem>
              <SelectItem value="USD">USD</SelectItem>
            </SelectContent>
          </Select>
        </div>
        <DialogFooter>
          <Button type="button" variant="ghost" :disabled="busy" @click="emit('update:open', false)">
            {{ t("common.cancel") }}
          </Button>
          <Button type="submit" :disabled="busy || selection === currency">
            {{ busy ? t("common.saving") : t("creditAccount.currencyChange.submit") }}
          </Button>
        </DialogFooter>
      </form>
    </DialogContent>
  </Dialog>
</template>
