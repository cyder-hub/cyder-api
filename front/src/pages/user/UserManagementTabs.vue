<script setup lang="ts">
import { computed } from "vue";
import { Shield, UsersRound } from "lucide-vue-next";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { useAuthStore } from "@/store/authStore";
import { mayPerformUserOperation } from "@/router/management-permissions";

export type UserManagementView = "users" | "groups";

const props = defineProps<{
  modelValue: UserManagementView;
  canManageUsers?: boolean;
}>();
const emit = defineEmits<{
  "update:modelValue": [value: UserManagementView];
}>();

const auth = useAuthStore();
const showUsersTab = computed(
  () => props.canManageUsers ?? mayPerformUserOperation(auth.subject, "USER_MANAGEMENT"),
);

function select(value: string | number): void {
  const target = String(value) as UserManagementView;
  if (target === props.modelValue) return;
  if (target === "users" && !showUsersTab.value) return;
  emit("update:modelValue", target);
}
</script>

<template>
  <div class="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
    <Tabs :model-value="modelValue" @update:model-value="select">
      <TabsList
        class="h-auto w-full justify-start overflow-visible rounded-lg border border-gray-200/80 bg-gray-100/85 p-0.5 sm:w-auto sm:self-start"
      >
        <TabsTrigger
          v-if="showUsersTab"
          value="users"
          class="h-8 min-h-0 flex-1 gap-1.5 whitespace-nowrap rounded-md px-2.5 text-xs font-medium sm:h-7 sm:min-h-0 sm:flex-initial sm:px-3"
        >
          <UsersRound class="hidden h-3.5 w-3.5 shrink-0 opacity-75 sm:inline-block" />
          <span>{{ $t("userPage.title") }}</span>
        </TabsTrigger>
        <TabsTrigger
          value="groups"
          class="h-8 min-h-0 flex-1 gap-1.5 whitespace-nowrap rounded-md px-2.5 text-xs font-medium sm:h-7 sm:min-h-0 sm:flex-initial sm:px-3"
        >
          <Shield class="hidden h-3.5 w-3.5 shrink-0 opacity-75 sm:inline-block" />
          <span>{{ $t("userGroups.title") }}</span>
        </TabsTrigger>
      </TabsList>
    </Tabs>
    <div v-if="$slots.actions" class="flex shrink-0 flex-wrap items-center gap-2 sm:justify-end">
      <slot name="actions" />
    </div>
  </div>
</template>
