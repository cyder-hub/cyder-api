<script setup lang="ts">
import HelpHint from "@/components/HelpHint.vue";
import { onBeforeUnmount, onMounted } from "vue";
import { useAppI18n } from "@/i18n";
import { Button } from "@/components/ui/button";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { listGroupUserOptions } from "@/services/userGroups";
import UserGroupMembershipSection from "./UserGroupMembershipSection.vue";
import { createGroupMemberPicker, GROUP_MEMBER_PAGE_SIZE } from "./memberPickerState";

const { t } = useAppI18n();
const { items, total, page, selected, loading, error, load, select, dispose } = createGroupMemberPicker(listGroupUserOptions);
onMounted(() => void load());
onBeforeUnmount(dispose);
</script>

<template>
  <section class="flex flex-col gap-4 border-t border-border pt-6">
    <div class="flex items-center gap-1">
      <h2 class="text-base font-semibold">{{ t("userGroups.members") }}</h2>
      <HelpHint :label="$t('common.details')" :content="t('userGroups.memberHelp')" />
    </div>
    <div v-if="error" role="alert" class="flex flex-wrap items-center gap-3 text-sm text-destructive">
      <p>{{ t("userGroups.memberLoadFailed") }}</p>
      <Button variant="outline" size="sm" @click="load()">{{ t("common.retry") }}</Button>
    </div>
    <div v-else class="flex flex-col gap-3 sm:flex-row sm:items-end">
      <div class="flex w-full min-w-0 flex-col gap-2 sm:max-w-sm">
        <Label for="group-member">{{ t("userGroups.chooseMember") }}</Label>
        <Select :model-value="selected ? String(selected.user_id) : undefined" :disabled="loading || items.length === 0" @update:model-value="select(String($event))">
          <SelectTrigger id="group-member" class="w-full"><SelectValue :placeholder="t(loading ? 'common.loading' : 'userGroups.chooseMember')" /></SelectTrigger>
          <SelectContent>
            <SelectItem v-for="item in items" :key="item.user_id" :value="String(item.user_id)">{{ item.nickname || item.username }} · {{ item.username }} · {{ t(`account.${item.role}Role`) }}<span v-if="!item.is_enabled"> · {{ t("common.disabled") }}</span></SelectItem>
          </SelectContent>
        </Select>
      </div>
      <div class="flex shrink-0 items-center gap-2">
        <Button variant="outline" size="sm" :disabled="loading || page <= 1" @click="load(page - 1)">{{ t("userPage.previous") }}</Button>
        <span class="text-sm tabular-nums text-muted-foreground">{{ page }} / {{ Math.max(1, Math.ceil(total / GROUP_MEMBER_PAGE_SIZE)) }}</span>
        <Button variant="outline" size="sm" :disabled="loading || page * GROUP_MEMBER_PAGE_SIZE >= total" @click="load(page + 1)">{{ t("userPage.next") }}</Button>
      </div>
    </div>
    <p v-if="!loading && !error && total === 0" class="text-sm text-muted-foreground">{{ t("userGroups.noMembers") }}</p>
    <UserGroupMembershipSection v-if="selected" :key="selected.user_id" :user-id="selected.user_id" />
  </section>
</template>
