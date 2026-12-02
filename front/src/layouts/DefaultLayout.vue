<script setup lang="ts">
import ConsoleShell from "./ConsoleShell.vue";
import ManagerReauthDialog from "@/components/manager/ManagerReauthDialog.vue";
import { navItems } from "@/router/nav-items";
import { computed } from "vue";
import { useAuthStore } from "@/store/authStore";
import { RouteName } from "@/router/route-names";
import { mayPerformUserOperation, permittedManagementItems } from "@/router/management-permissions";
const auth = useAuthStore();
const visibleItems = computed(() =>
  permittedManagementItems(navItems, auth.subject).map((item) =>
    item.name === RouteName.User && !mayPerformUserOperation(auth.subject, "USER_MANAGEMENT")
      ? { ...item, i18nKey: "userGroups.title" }
      : item,
  ),
);
</script>

<template>
  <ConsoleShell :items="visibleItems">
    <ManagerReauthDialog />
  </ConsoleShell>
</template>
