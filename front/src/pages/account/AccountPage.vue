<script setup lang="ts">
import { computed, nextTick, onMounted } from "vue";
import { useAppI18n } from "@/i18n";
import { useAuthStore } from "@/store/authStore";
import { Badge } from "@/components/ui/badge";
import SecurityPage from "@/pages/security/SecurityPage.vue";
import { useRoute } from "vue-router";

const { t } = useAppI18n();
const auth = useAuthStore();
const route = useRoute();
const avatarInitial = computed(() => {
  const source = auth.subject?.nickname || auth.subject?.username || "U";
  return source.trim().charAt(0).toUpperCase();
});
const roleBadgeClass = computed(() => {
  const role = auth.subject?.role;
  if (role === "admin") return "border-gray-900/15 bg-gray-900 text-white";
  if (role === "manager") return "border-gray-300 bg-gray-100 text-gray-800";
  return "border-gray-200/80 bg-gray-50/80 text-gray-600";
});

onMounted(async () => {
  await nextTick();
  if (route.hash === "#security") document.getElementById("security")?.scrollIntoView({ block: "start" });
});
</script>

<template>
  <div class="app-page">
    <div class="app-page-shell app-page-shell--narrow space-y-4">
      <section class="rounded-xl border border-gray-200/80 bg-white p-5 sm:p-6">
        <div class="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
          <div class="flex min-w-0 items-center gap-3.5">
            <div class="flex h-11 w-11 shrink-0 items-center justify-center rounded-full bg-gray-900 text-sm font-semibold text-white">
              {{ avatarInitial }}
            </div>
            <div class="min-w-0">
              <div class="flex flex-wrap items-center gap-2">
                <h2 class="truncate text-base font-semibold tracking-tight text-gray-900">
                  {{ auth.subject?.nickname || auth.subject?.username }}
                </h2>
                <Badge v-if="auth.subject" variant="outline" class="font-medium" :class="roleBadgeClass">
                  {{ t(`account.${auth.subject.role}Role`) }}
                </Badge>
              </div>
              <p class="mt-0.5 truncate font-mono text-xs text-gray-500">
                {{ auth.subject?.username }}
              </p>
            </div>
          </div>
          <Badge class="w-fit shrink-0 gap-1.5 border-emerald-200 bg-emerald-50 font-medium text-emerald-700">
            <span class="h-1.5 w-1.5 shrink-0 rounded-full bg-emerald-500" />
            {{ t("account.signedIn") }}
          </Badge>
        </div>

        <dl class="mt-5 grid grid-cols-1 gap-3 border-t border-gray-100 pt-4 text-sm sm:grid-cols-2">
          <div>
            <dt class="text-xs text-gray-500">{{ t("account.nickname") }}</dt>
            <dd class="mt-0.5 font-medium text-gray-900">{{ auth.subject?.nickname }}</dd>
          </div>
          <div>
            <dt class="text-xs text-gray-500">{{ t("account.username") }}</dt>
            <dd class="mt-0.5 font-mono text-gray-900">{{ auth.subject?.username }}</dd>
          </div>
          <div>
            <dt class="text-xs text-gray-500">{{ t("account.role") }}</dt>
            <dd v-if="auth.subject" class="mt-0.5 font-medium text-gray-900">{{ t(`account.${auth.subject.role}Role`) }}</dd>
          </div>
          <div>
            <dt class="text-xs text-gray-500">{{ t("account.loginStatus") }}</dt>
            <dd class="mt-0.5 font-medium text-gray-900">{{ t("account.signedIn") }}</dd>
          </div>
        </dl>
      </section>

      <SecurityPage embedded />
    </div>
  </div>
</template>
