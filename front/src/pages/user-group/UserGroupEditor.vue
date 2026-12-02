<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { useMediaQuery } from "@vueuse/core";
import { Plus, Trash2, X } from "lucide-vue-next";
import { useAppI18n } from "@/i18n";
import { Badge } from "@/components/ui/badge";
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

function targetKindLabel(kind: GroupTargetKind): string {
  if (kind === "PROVIDER") return t("userGroups.provider");
  if (kind === "MODEL") return t("userGroups.model");
  return t("userGroups.logicalModel");
}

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
  else {
    error.value = "";
    newTarget.value = "";
  }
}

function save(): void {
  const value = normalizedGroupDraft(draft.value);
  if (!value) { error.value = t("userGroups.invalidDraft"); return; }
  error.value = "";
  emit("save", value);
}
</script>

<template>
  <Drawer
    :open="open"
    :direction="isDesktop ? 'right' : 'bottom'"
    :handle-only="true"
    @update:open="emit('update:open', $event)"
  >
    <DrawerContent
      data-vaul-no-drag
      class="flex max-h-[90dvh] select-text! flex-col p-0 md:max-h-dvh md:max-w-lg"
    >
      <DrawerHeader class="flex shrink-0 flex-row items-center justify-between border-b border-gray-200 px-4 py-4 text-left sm:px-6">
        <DrawerTitle>{{ t(group ? "userGroups.edit" : "userGroups.create") }}</DrawerTitle>
        <Button
          type="button"
          variant="ghost"
          size="icon-sm"
          class="h-8 w-8 text-gray-400 hover:text-gray-700"
          :aria-label="t('common.close')"
          @click="emit('update:open', false)"
        >
          <X class="h-4 w-4" />
        </Button>
      </DrawerHeader>
      <div class="min-h-0 flex-1 space-y-5 overflow-y-auto px-4 py-5 sm:px-6">
        <div class="space-y-1.5">
          <Label for="group-name">{{ t("userGroups.name") }}</Label>
          <Input id="group-name" v-model="draft.name" maxlength="120" class="w-full" />
        </div>
        <div class="space-y-1.5">
          <Label for="group-description">{{ t("userGroups.description") }}</Label>
          <Textarea
            id="group-description"
            :model-value="draft.description ?? ''"
            class="w-full"
            @update:model-value="draft.description = String($event)"
          />
        </div>
        <div class="space-y-1.5">
          <Label for="group-default-action">{{ t("userGroups.defaultAction") }}</Label>
          <Select v-model="draft.default_action">
            <SelectTrigger id="group-default-action" class="w-full"><SelectValue /></SelectTrigger>
            <SelectContent>
              <SelectItem value="DENY">{{ t("userGroups.deny") }}</SelectItem>
              <SelectItem value="ALLOW">{{ t("userGroups.allow") }}</SelectItem>
            </SelectContent>
          </Select>
        </div>
        <div class="flex items-center justify-between rounded-xl border border-gray-200/80 bg-gray-50/50 px-3.5 py-3">
          <Label for="group-enabled" class="cursor-pointer">{{ t("userGroups.enabled") }}</Label>
          <Switch id="group-enabled" v-model="draft.is_enabled" />
        </div>

        <section class="space-y-3 border-t border-gray-100 pt-5">
          <div>
            <h3 class="text-sm font-semibold text-gray-900">{{ t("userGroups.rules") }}</h3>
            <p class="mt-0.5 text-xs text-gray-500">{{ t("userGroups.denyPrecedence") }}</p>
          </div>

          <div
            v-if="draft.rules.length"
            class="divide-y divide-gray-100 rounded-xl border border-gray-200/80 bg-white"
          >
            <div
              v-for="(rule, index) in draft.rules"
              :key="`${rule.effect}:${rule.target.target_kind}:${rule.target.target_id}`"
              class="flex items-center justify-between gap-3 px-3 py-2.5 text-sm"
            >
              <div class="flex min-w-0 flex-wrap items-center gap-1.5">
                <Badge
                  variant="outline"
                  :class="
                    rule.effect === 'DENY'
                      ? 'border-red-200 bg-red-50 text-red-700'
                      : 'border-emerald-200 bg-emerald-50 text-emerald-700'
                  "
                  class="px-1.5 py-0 text-[11px] font-medium"
                >
                  {{ t(rule.effect === "DENY" ? "userGroups.deny" : "userGroups.allow") }}
                </Badge>
                <Badge variant="outline" class="border-gray-200/80 bg-gray-50/80 px-1.5 py-0 text-[11px] text-gray-600">
                  {{ targetKindLabel(rule.target.target_kind) }}
                </Badge>
                <span class="truncate text-xs font-medium text-gray-800">
                  {{ targetLabel(rule.target.target_kind, rule.target.target_id) }}
                </span>
              </div>
              <Button
                variant="ghost"
                size="icon-sm"
                class="h-7 w-7 shrink-0 text-gray-400 hover:text-red-600"
                :aria-label="t('userGroups.removeRule')"
                :disabled="busy"
                @click="draft.rules.splice(index, 1)"
              >
                <Trash2 class="h-3.5 w-3.5" />
              </Button>
            </div>
          </div>

          <div class="space-y-2.5 rounded-xl border border-gray-200/80 bg-gray-50/60 p-3">
            <div class="grid gap-2 sm:grid-cols-2">
              <Select v-model="newEffect">
                <SelectTrigger class="w-full bg-white"><SelectValue /></SelectTrigger>
                <SelectContent>
                  <SelectItem value="ALLOW">{{ t("userGroups.allow") }}</SelectItem>
                  <SelectItem value="DENY">{{ t("userGroups.deny") }}</SelectItem>
                </SelectContent>
              </Select>
              <Select v-model="newKind">
                <SelectTrigger class="w-full bg-white"><SelectValue /></SelectTrigger>
                <SelectContent>
                  <SelectItem value="PROVIDER">{{ t("userGroups.provider") }}</SelectItem>
                  <SelectItem value="MODEL">{{ t("userGroups.model") }}</SelectItem>
                  <SelectItem value="LOGICAL_MODEL">{{ t("userGroups.logicalModel") }}</SelectItem>
                </SelectContent>
              </Select>
            </div>
            <div class="flex flex-col gap-2 sm:flex-row">
              <Select v-model="newTarget">
                <SelectTrigger class="w-full bg-white">
                  <SelectValue :placeholder="t('userGroups.chooseTarget')" />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem
                    v-for="option in targets"
                    :key="`${option.kind}:${option.id}`"
                    :value="String(option.id)"
                  >
                    {{ option.label }}<span v-if="!option.is_enabled" class="ml-1 text-gray-500">· {{ t("userGroups.disabled") }}</span>
                  </SelectItem>
                </SelectContent>
              </Select>
              <Button variant="outline" class="shrink-0 bg-white" :disabled="!newTarget || busy" @click="addRule">
                <Plus class="h-3.5 w-3.5" />{{ t("userGroups.addRule") }}
              </Button>
            </div>
            <p v-if="targets.length === 0" class="text-xs text-gray-500">{{ t("userGroups.noTargets") }}</p>
          </div>
        </section>

        <p v-if="error" role="alert" class="rounded-lg border border-red-200 bg-red-50 px-3 py-2 text-sm text-red-700">
          {{ error }}
        </p>
      </div>
      <DrawerFooter class="shrink-0 flex-row justify-end gap-2 border-t border-gray-100 bg-white px-4 py-3 sm:px-6 [padding-bottom:max(0.75rem,env(safe-area-inset-bottom))]">
        <Button variant="ghost" :disabled="busy" @click="emit('update:open', false)">{{ t("common.cancel") }}</Button>
        <Button :disabled="busy" @click="save">{{ t("common.save") }}</Button>
      </DrawerFooter>
    </DrawerContent>
  </Drawer>
</template>
