<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { useAppI18n } from "@/i18n";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectGroup, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { useAuthStore } from "@/store/authStore";
import { changeUserRole, clearUserTotp } from "@/services/users";
import { isManagerReauthCancelled } from "@/services/managerReauth";
import { confirm } from "@/services/uiFeedback";
import { mayPerformUserOperation } from "@/router/management-permissions";
import type { User } from "@/services/types/users";
import { createUserSecurityActions } from "./userSecurityState";

const props = defineProps<{ user: User; refresh: (id: number) => Promise<void> }>();
const { t } = useAppI18n();
const auth = useAuthStore();
const selectedRole = ref<"manager" | "user">(props.user.role === "manager" ? "manager" : "user");
const canChange = computed(() => props.user.role !== "admin" && mayPerformUserOperation(auth.subject, "USER_ROLE_CHANGE"));
const { busy, notice, inspectionRequired, execute, inspect, reset, dispose } = createUserSecurityActions({
  actor: () => auth.subject, target: () => props.user,
  changeRole: changeUserRole, clearTotp: clearUserTotp,
  refresh: props.refresh, clearApproval: auth.clearReauth, cancelled: isManagerReauthCancelled,
  confirm: (action, role) => confirm({ title: t(action === "role" ? "userSecurity.roleConfirm" : "userSecurity.totpConfirm"),
    description: `${props.user.username}${role ? ` · ${t(`account.${role}Role`)}` : ""}. ${t(action === "role" ? "userSecurity.roleImpact" : "userSecurity.totpImpact")}`,
    confirmText: t("common.confirm") }),
});
watch(() => props.user.id, reset);
watch(() => props.user.role, (role) => { selectedRole.value = role === "manager" ? "manager" : "user"; });
onBeforeUnmount(dispose);
</script>

<template>
  <section class="flex flex-col gap-3.5 rounded-xl border border-gray-200/80 bg-white p-4 sm:p-5">
    <div class="flex flex-wrap items-center justify-between gap-2">
      <h2 class="text-sm font-semibold text-gray-900">{{ t("userSecurity.title") }}</h2>
      <Badge variant="outline" class="border-gray-200/80 bg-gray-50 font-medium text-gray-700">
        {{ t(`account.${user.role}Role`) }}
      </Badge>
    </div>
    <p class="text-xs leading-5 text-gray-500">{{ t(user.role === 'admin' ? 'userSecurity.adminImmutable' : 'userSecurity.help') }}</p>
    <div v-if="canChange" class="space-y-3">
      <div class="space-y-1.5">
        <Label for="user-security-role" class="text-xs text-gray-700">{{ t("account.role") }}</Label>
        <Select v-model="selectedRole" :disabled="busy || inspectionRequired">
          <SelectTrigger id="user-security-role" class="w-full"><SelectValue /></SelectTrigger>
          <SelectContent>
            <SelectGroup>
              <SelectItem value="user">{{ t("account.userRole") }}</SelectItem>
              <SelectItem value="manager">{{ t("account.managerRole") }}</SelectItem>
            </SelectGroup>
          </SelectContent>
        </Select>
      </div>
      <div class="flex flex-wrap gap-2">
        <Button variant="outline" size="sm" :disabled="busy || inspectionRequired || selectedRole === user.role" @click="execute('role', selectedRole)">
          {{ t("userSecurity.changeRole") }}
        </Button>
        <Button variant="outline" size="sm" :disabled="busy || inspectionRequired" @click="execute('totp')">
          {{ t("userSecurity.clearTotp") }}
        </Button>
      </div>
    </div>
    <p v-if="notice" role="status" class="text-xs text-gray-600">{{ t(`userSecurity.results.${notice}`) }}</p>
    <div v-if="inspectionRequired" role="alert" class="flex flex-col gap-2.5 rounded-lg border border-red-200 bg-red-50 p-3 sm:flex-row sm:items-center sm:justify-between">
      <p class="text-xs text-red-700">{{ t("userSecurity.inspectRequired") }}</p>
      <Button variant="outline" size="sm" :disabled="busy" @click="inspect">{{ t("userSecurity.inspect") }}</Button>
    </div>
  </section>
</template>
