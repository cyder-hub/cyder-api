<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { useAppI18n } from "@/i18n";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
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
  <section class="flex flex-col gap-4 rounded-xl border border-border p-4 sm:p-5">
    <div class="flex flex-wrap items-center gap-3"><h2 class="text-base font-semibold">{{ t("userSecurity.title") }}</h2><Badge variant="secondary">{{ t(`account.${user.role}Role`) }}</Badge></div>
    <p class="text-sm text-muted-foreground">{{ t(user.role === 'admin' ? 'userSecurity.adminImmutable' : 'userSecurity.help') }}</p>
    <div v-if="canChange" class="flex flex-col gap-4 sm:flex-row sm:items-end">
      <div class="flex min-w-0 flex-1 flex-col gap-2"><Label for="user-security-role">{{ t("account.role") }}</Label>
        <Select v-model="selectedRole" :disabled="busy || inspectionRequired"><SelectTrigger id="user-security-role" class="w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="user">{{ t("account.userRole") }}</SelectItem><SelectItem value="manager" :disabled="!user.has_password">{{ t("account.managerRole") }}</SelectItem></SelectContent></Select>
        <p v-if="!user.has_password" class="text-xs text-muted-foreground">{{ t("userSecurity.results.passwordRequired") }}</p>
      </div>
      <div class="flex flex-wrap gap-2">
        <Button variant="outline" :disabled="busy || inspectionRequired || selectedRole === user.role" @click="execute('role', selectedRole)">{{ t("userSecurity.changeRole") }}</Button>
        <Button variant="outline" :disabled="busy || inspectionRequired" @click="execute('totp')">{{ t("userSecurity.clearTotp") }}</Button>
      </div>
    </div>
    <p v-if="notice" role="status" class="text-sm text-muted-foreground">{{ t(`userSecurity.results.${notice}`) }}</p>
    <div v-if="inspectionRequired" role="alert" class="flex flex-col gap-3 sm:flex-row sm:items-center"><p class="text-sm text-destructive">{{ t("userSecurity.inspectRequired") }}</p><Button variant="outline" size="sm" :disabled="busy" @click="inspect">{{ t("userSecurity.inspect") }}</Button></div>
  </section>
</template>
