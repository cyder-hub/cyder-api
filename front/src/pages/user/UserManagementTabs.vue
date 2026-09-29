<script setup lang="ts">
import { useRouter } from "vue-router";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { RouteName } from "@/router/route-names";

type UserManagementView = "users" | "groups";

const props = defineProps<{ modelValue: UserManagementView }>();
const router = useRouter();

function navigate(value: string | number): void {
  const target = String(value) as UserManagementView;
  if (target === props.modelValue) return;
  void router.push({ name: target === "groups" ? RouteName.UserGroups : RouteName.User });
}
</script>

<template>
  <Tabs :model-value="modelValue" @update:model-value="navigate">
    <TabsList class="w-full justify-start sm:w-auto">
      <TabsTrigger value="users">{{ $t("userPage.title") }}</TabsTrigger>
      <TabsTrigger value="groups">{{ $t("userGroups.title") }}</TabsTrigger>
    </TabsList>
  </Tabs>
</template>
