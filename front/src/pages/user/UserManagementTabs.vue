<script setup lang="ts">
import { useRouter } from "vue-router";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { RouteName } from "@/router/route-names";
import { useAuthStore } from "@/store/authStore";
import { mayEnterManagementRoute } from "@/router/management-permissions";

type UserManagementView = "users" | "groups";

const props = defineProps<{ modelValue: UserManagementView }>();
const router = useRouter();
const auth = useAuthStore();

function navigate(value: string | number): void {
  const target = String(value) as UserManagementView;
  if (target === props.modelValue) return;
  const name = target === "groups" ? RouteName.UserGroups : RouteName.User;
  if (mayEnterManagementRoute(auth.subject, true, name)) void router.push({ name });
}
</script>

<template>
  <Tabs :model-value="modelValue" @update:model-value="navigate">
    <TabsList class="w-full justify-start sm:w-auto">
      <TabsTrigger v-if="mayEnterManagementRoute(auth.subject, true, RouteName.User)" value="users">{{ $t("userPage.title") }}</TabsTrigger>
      <TabsTrigger value="groups">{{ $t("userGroups.title") }}</TabsTrigger>
    </TabsList>
  </Tabs>
</template>
