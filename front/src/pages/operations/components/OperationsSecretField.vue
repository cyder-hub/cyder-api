<script setup lang="ts">
import { useI18n } from "vue-i18n";
import { Badge } from "@/components/ui/badge";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import type { OperationsSecretDraft } from "../operationsSettingsState";
import type { OperationsSecretField } from "@/services/types/operations";

const props = defineProps<{ field: OperationsSecretField; configured: boolean; disabled: boolean }>();
const model = defineModel<OperationsSecretDraft>({ required: true });
const { t } = useI18n();
function action(value: unknown) {
  if (value !== "KEEP" && value !== "CLEAR" && value !== "REPLACE") return;
  model.value = { action: value, value: "" };
}
</script>

<template>
  <div class="min-w-0 space-y-2">
    <div class="flex flex-wrap items-center gap-2">
      <Label :for="`notification-${props.field}-action`">{{ t(`operationsSettings.secrets.${props.field}`) }}</Label>
      <Badge variant="secondary">{{ t(props.configured ? "operationsSettings.configured" : "operationsSettings.unconfigured") }}</Badge>
    </div>
    <Select :model-value="model.action" :disabled="props.disabled" @update:model-value="action">
      <SelectTrigger :id="`notification-${props.field}-action`" class="w-full"><SelectValue /></SelectTrigger>
      <SelectContent>
        <SelectItem v-for="option in ['KEEP', 'REPLACE', 'CLEAR']" :key="option" :value="option">{{ t(`operationsSettings.secretActions.${option}`) }}</SelectItem>
      </SelectContent>
    </Select>
    <Input v-if="model.action === 'REPLACE'" :id="`notification-${props.field}`" v-model="model.value" type="password" autocomplete="off" data-lpignore="true" :disabled="props.disabled" :aria-label="t(`operationsSettings.secrets.${props.field}`)" :placeholder="t('operationsSettings.enterReplacement')" />
  </div>
</template>
