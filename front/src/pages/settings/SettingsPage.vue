<script setup lang="ts">
import { RouteName } from "@/router/route-names";
import { nextTick, onMounted, watch } from "vue";
import { useI18n } from "vue-i18n";
import { useRoute, useRouter } from "vue-router";
import { ArrowLeft } from "lucide-vue-next";

import { Button } from "@/components/ui/button";
import IdentityMenu from "@/components/account/IdentityMenu.vue";
import SecurityPage from "@/pages/security/SecurityPage.vue";
import PortableConfigSettingsSection from "./components/PortableConfigSettingsSection.vue";
import SettingsFxSection from "./components/SettingsFxSection.vue";
import SettingsModelDiagnosticsSection from "./components/SettingsModelDiagnosticsSection.vue";
import SettingsUserKeyPolicySection from "./components/SettingsUserKeyPolicySection.vue";
import SettingsPerformanceLogsSection from "./components/SettingsPerformanceLogsSection.vue";
import { useAuthStore } from "@/store/authStore";
import { mayPerformUserOperation } from "@/router/management-permissions";

const { t } = useI18n();
const route = useRoute();
const router = useRouter();
const auth = useAuthStore();

async function revealSection() {
  await nextTick();
  if (!["#security", "#model-diagnostics", "#user-key-policy", "#fx-rate", "#portable-config", "#performance-logs"].includes(route.hash)) return;
  document.querySelector(route.hash)?.scrollIntoView({ block: "start" });
}

watch(() => route.hash, revealSection);
onMounted(revealSection);
</script>

<template>
  <div class="flex h-full flex-col overflow-hidden">
    <header class="flex h-16 shrink-0 items-center gap-3 border-b border-border px-4 sm:px-6">
      <Button variant="ghost" size="icon-sm" :aria-label="t('settingsPage.back')" @click="router.push({ name: RouteName.Dashboard })">
        <ArrowLeft />
      </Button>
      <h1 class="text-lg font-semibold tracking-tight">{{ t("settingsPage.title") }}</h1>
      <div class="ml-auto"><IdentityMenu /></div>
    </header>

    <main class="min-h-0 flex-1 overflow-y-auto">
      <div class="mx-auto flex w-full max-w-4xl flex-col gap-10 px-4 py-6 sm:px-6 sm:py-10">
        <SecurityPage v-if="mayPerformUserOperation(auth.subject, 'SELF_TOTP')" />
        <section v-if="mayPerformUserOperation(auth.subject, 'SYSTEM_GOVERNANCE')" class="flex flex-col gap-3 border-b border-border pb-5" data-notification-settings-entry><h2 class="text-base font-semibold">{{ t("operationsSettings.title") }}</h2><div><Button variant="outline" @click="router.push({ name: RouteName.OperationsSettings })">{{ t("operationsSettings.open") }}</Button></div></section>
        <SettingsModelDiagnosticsSection v-if="mayPerformUserOperation(auth.subject, 'DIAGNOSTICS_SETTINGS_READ')" />
        <SettingsUserKeyPolicySection v-if="mayPerformUserOperation(auth.subject, 'KEY_POLICY_MANAGEMENT')" />
        <SettingsFxSection />
        <PortableConfigSettingsSection v-if="mayPerformUserOperation(auth.subject, 'SYSTEM_GOVERNANCE')" />
        <SettingsPerformanceLogsSection v-if="mayPerformUserOperation(auth.subject, 'SYSTEM_GOVERNANCE')" />
      </div>
    </main>
  </div>
</template>
