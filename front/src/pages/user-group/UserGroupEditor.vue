<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { useMediaQuery } from "@vueuse/core";
import { useAppI18n } from "@/i18n";
import { Button } from "@/components/ui/button";
import { Drawer, DrawerContent, DrawerFooter, DrawerHeader, DrawerTitle } from "@/components/ui/drawer";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { Textarea } from "@/components/ui/textarea";
import type { GroupAction, GroupDraft, GroupTargetKind, GroupTargetOption, UserGroup } from "@/services/types/userGroups";
import { addGroupRule, draftFromGroup, emptyGroupDraft, normalizedGroupDraft } from "./groupState";

const props = defineProps<{
  open: boolean;
  group: UserGroup | null;
  options: GroupTargetOption[];
  busy: boolean;
}>();
const emit = defineEmits<{
  (event: "update:open", value: boolean): void;
  (event: "save", value: GroupDraft): void;
}>();
const { t } = useAppI18n();
const isDesktop = useMediaQuery("(min-width: 768px)");
const draft = ref<GroupDraft>(emptyGroupDraft());
const newEffect = ref<GroupAction>("ALLOW");
const newKind = ref<GroupTargetKind>("PROVIDER");
const newTarget = ref("");
const error = ref("");
const targets = computed(() => props.options.filter((option) => option.kind === newKind.value));

watch(() => props.open, (open) => {
  if (!open) return;
  draft.value = props.group ? draftFromGroup(props.group) : emptyGroupDraft();
  newEffect.value = "ALLOW";
  newKind.value = "PROVIDER";
  newTarget.value = "";
  error.value = "";
});
watch(newKind, () => { newTarget.value = ""; });

function targetLabel(kind: GroupTargetKind, id: number): string {
  const option = props.options.find((value) => value.kind === kind && value.id === id);
  if (!option) return t("userGroups.unavailableTarget", { id });
  return option.is_enabled ? option.label : `${option.label} · ${t("userGroups.disabled")}`;
}

function addRule(): void {
  const id = Number(newTarget.value);
  if (!Number.isSafeInteger(id) || !props.options.some((option) => option.kind === newKind.value && option.id === id)) return;
  const added = addGroupRule(draft.value, {
    effect: newEffect.value,
    target: { target_kind: newKind.value, target_id: id },
  });
  if (!added) error.value = t("userGroups.duplicateRule");
  else error.value = "";
}

function save(): void {
  const value = normalizedGroupDraft(draft.value);
  if (!value) { error.value = t("userGroups.invalidDraft"); return; }
  error.value = "";
  emit("save", value);
}
</script>

<template>
  <Drawer :open="open" :direction="isDesktop ? 'right' : 'bottom'" @update:open="emit('update:open', $event)">
    <DrawerContent class="flex max-h-[90dvh] flex-col p-0 md:max-h-dvh">
      <DrawerHeader class="shrink-0 border-b border-gray-200 px-4 py-4 text-left sm:px-6">
        <DrawerTitle>{{ t(group ? "userGroups.edit" : "userGroups.create") }}</DrawerTitle>
      </DrawerHeader>
      <div class="min-h-0 flex-1 space-y-5 overflow-y-auto px-4 py-5 sm:px-6">
        <div class="space-y-2"><Label for="group-name">{{ t("userGroups.name") }}</Label><Input id="group-name" v-model="draft.name" maxlength="120" class="w-full" /></div>
        <div class="space-y-2"><Label for="group-description">{{ t("userGroups.description") }}</Label><Textarea id="group-description" :model-value="draft.description ?? ''" class="w-full" @update:model-value="draft.description = String($event)" /></div>
        <div class="space-y-2">
          <Label for="group-default-action">{{ t("userGroups.defaultAction") }}</Label>
          <Select v-model="draft.default_action"><SelectTrigger id="group-default-action" class="w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="DENY">{{ t("userGroups.deny") }}</SelectItem><SelectItem value="ALLOW">{{ t("userGroups.allow") }}</SelectItem></SelectContent></Select>
        </div>
        <div class="flex items-center justify-between rounded-lg border border-gray-200 p-3.5"><Label for="group-enabled">{{ t("userGroups.enabled") }}</Label><Switch id="group-enabled" v-model="draft.is_enabled" /></div>
        <section class="space-y-3 border-t border-gray-100 pt-5">
          <h3 class="text-sm font-semibold text-gray-900">{{ t("userGroups.rules") }}</h3>
          <p class="text-xs text-gray-500">{{ t("userGroups.denyPrecedence") }}</p>
          <div v-for="(rule, index) in draft.rules" :key="`${rule.effect}:${rule.target.target_kind}:${rule.target.target_id}`" class="flex items-center justify-between gap-3 border-b border-gray-100 py-2 text-sm">
            <div class="min-w-0"><span class="font-medium">{{ t(rule.effect === 'DENY' ? 'userGroups.deny' : 'userGroups.allow') }}</span><span class="ml-2 text-gray-600">{{ targetLabel(rule.target.target_kind, rule.target.target_id) }}</span></div>
            <Button variant="ghost" size="sm" :disabled="busy" @click="draft.rules.splice(index, 1)">{{ t("userGroups.removeRule") }}</Button>
          </div>
          <div class="grid gap-2 sm:grid-cols-2">
            <Select v-model="newEffect"><SelectTrigger class="w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="ALLOW">{{ t("userGroups.allow") }}</SelectItem><SelectItem value="DENY">{{ t("userGroups.deny") }}</SelectItem></SelectContent></Select>
            <Select v-model="newKind"><SelectTrigger class="w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="PROVIDER">{{ t("userGroups.provider") }}</SelectItem><SelectItem value="MODEL">{{ t("userGroups.model") }}</SelectItem><SelectItem value="LOGICAL_MODEL">{{ t("userGroups.logicalModel") }}</SelectItem></SelectContent></Select>
          </div>
          <div class="flex flex-col gap-2 sm:flex-row">
            <Select v-model="newTarget"><SelectTrigger class="w-full"><SelectValue :placeholder="t('userGroups.chooseTarget')" /></SelectTrigger><SelectContent><SelectItem v-for="option in targets" :key="`${option.kind}:${option.id}`" :value="String(option.id)">{{ option.label }}<span v-if="!option.is_enabled" class="ml-1 text-gray-500">· {{ t("userGroups.disabled") }}</span></SelectItem></SelectContent></Select>
            <Button variant="outline" :disabled="!newTarget || busy" @click="addRule">{{ t("userGroups.addRule") }}</Button>
          </div>
          <p v-if="targets.length === 0" class="text-xs text-gray-500">{{ t("userGroups.noTargets") }}</p>
        </section>
        <p v-if="error" role="alert" class="text-sm text-red-700">{{ error }}</p>
      </div>
      <DrawerFooter class="shrink-0 flex-row justify-end gap-2 border-t border-gray-100 bg-white px-4 py-3 sm:px-6 [padding-bottom:max(0.75rem,env(safe-area-inset-bottom))]">
        <Button variant="ghost" :disabled="busy" @click="emit('update:open', false)">{{ t("common.cancel") }}</Button>
        <Button :disabled="busy" @click="save">{{ t("common.save") }}</Button>
      </DrawerFooter>
    </DrawerContent>
  </Drawer>
</template>
