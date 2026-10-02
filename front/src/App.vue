<script setup lang="ts">
import { computed, onUnmounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import { useRoute } from "vue-router";
import GlobalConfirmDialog from "@/components/GlobalConfirmDialog.vue";
import Toaster from "@/components/ui/toast/Toaster.vue";
import { accountVerificationState, currentAccountGeneration, onAccountScopeChange, onAccountVerificationChange } from "@/services/accountScope";
import { recheckAuthVerification } from "@/services/auth";
import { Button } from "@/components/ui/button";
import { useAuthStore } from "@/store/authStore";
import { mayEnterAdminRoute } from "@/router/auth-state";
import { mayEnterManagementRoute } from "@/router/management-permissions";

const { t } = useI18n();
const route = useRoute();
const authStore = useAuthStore();
const accountGeneration = ref(currentAccountGeneration());
const stop = onAccountScopeChange((generation) => { accountGeneration.value = generation; });
const verification = ref(accountVerificationState());
const showRoute = computed(() => !verification.value.pending &&
  (!route.meta.requiresAuth ||
    (authStore.lifecycle === "authenticated" && authStore.subject?.is_enabled === true)) &&
  mayEnterAdminRoute(authStore.subject, Boolean(route.meta.requiresAdmin)) &&
  mayEnterManagementRoute(authStore.subject, Boolean(route.meta.requiresManagement), route.name));
const stopVerification = onAccountVerificationChange((state) => { verification.value = state; });
onUnmounted(() => { stop(); stopVerification(); });
</script>

<template>
  <router-view v-slot="{ Component }">
    <component :is="Component" :key="accountGeneration" v-show="showRoute" />
  </router-view>
  <div v-if="verification.pending" class="fixed inset-0 z-[110] flex flex-col items-center justify-center gap-3 bg-white p-6 text-center" role="status">
    <p class="text-sm text-gray-700">{{ t(verification.failed ? "app.sessionCheckFailed" : "app.sessionChecking") }}</p>
    <Button v-if="verification.failed" variant="outline" @click="recheckAuthVerification">{{ t("app.sessionCheckRetry") }}</Button>
  </div>
  <Toaster />
  <GlobalConfirmDialog :key="accountGeneration" />
</template>

<style scoped></style>
