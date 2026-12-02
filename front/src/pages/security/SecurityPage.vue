<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { onBeforeRouteLeave } from "vue-router";
import {
  KeyRound,
  Loader2,
  LogOut,
} from "lucide-vue-next";
import { useAppI18n } from "@/i18n";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import ChangePasswordDialog from "@/components/account/ChangePasswordDialog.vue";
import { getTotpStatus } from "@/services/auth";
import type { UserTotpState, UserTotpStatus } from "@/services/types";
import { useAuthStore } from "@/store/authStore";
import { formatTimestamp } from "@/utils/datetime";
import { accountVerificationState, currentAccountGeneration, onAccountScopeChange } from "@/services/accountScope";
import LogoutAllDialog from "./components/LogoutAllDialog.vue";
import TotpDisableDialog from "./components/TotpDisableDialog.vue";
import TotpSetupDialog from "./components/TotpSetupDialog.vue";
import type { TotpSetupMode } from "./selfTotpSetupState";
import {
  effectiveUserTotpState,
  reconcileUserTotpStatus,
} from "./totpStatus";

const { t, locale } = useAppI18n();
const authStore = useAuthStore();
const status = ref<UserTotpStatus | null>(null);
const isLoading = ref(false);
const loadError = ref(false);
const setupOpen = ref(false);
const setupMode = ref<TotpSetupMode>("enroll");
const disableOpen = ref(false);
const passwordOpen = ref(false);
const logoutAllOpen = ref(false);
const setupDialog = ref<InstanceType<typeof TotpSetupDialog> | null>(null);
let disposed = false;
const generation = currentAccountGeneration();
const current = () => !disposed && generation === currentAccountGeneration() && !accountVerificationState().pending;

const totpState = computed<UserTotpState>(
  () => effectiveUserTotpState(authStore.totpState, status.value),
);

const stateDotClass = computed(() => {
  if (totpState.value === "enabled") return "bg-emerald-500";
  if (totpState.value === "disabled") return "bg-amber-500";
  return "bg-red-500";
});

const stateBadgeClass = computed(() => {
  if (totpState.value === "enabled") {
    return "border-emerald-200 bg-emerald-50 text-emerald-700";
  }
  if (totpState.value === "disabled") {
    return "border-amber-200 bg-amber-50 text-amber-700";
  }
  return "border-red-200 bg-red-50 text-red-700";
});

const enabledAt = computed(() => {
  const seconds = status.value?.enabled_at;
  return seconds
    ? formatTimestamp(seconds * 1_000, locale.value)
    : "";
});

const loadStatus = async () => {
  if (!current()) return;
  if (isLoading.value) return;
  isLoading.value = true;
  loadError.value = false;
  try {
    const loaded = await getTotpStatus();
    if (!current()) return;
    status.value = reconcileUserTotpStatus(
      authStore.totpState,
      loaded,
    );
  } catch {
    if (current()) { loadError.value = true; authStore.setTotpState("unavailable"); }
  } finally {
    isLoading.value = false;
  }
};

const openSetup = (mode: TotpSetupMode) => {
  setupMode.value = mode;
  setupOpen.value = true;
};

const handleSetupCompleted = () => {
  status.value = {
    enabled: true,
  };
  authStore.setTotpState("enabled");
};

const handleDisableCompleted = () => {
  status.value = { enabled: false };
  authStore.setTotpState("disabled");
};

watch(
  () => authStore.totpState,
  (state) => {
    status.value = reconcileUserTotpStatus(state, status.value);
  },
);
onMounted(loadStatus);
const closeSecurity = () => {
  setupDialog.value?.reset();
  setupOpen.value = false;
  disableOpen.value = false;
  passwordOpen.value = false;
  logoutAllOpen.value = false;
};
const stopScope = onAccountScopeChange(() => { closeSecurity(); status.value = null; });
onBeforeRouteLeave(closeSecurity);
onBeforeUnmount(() => { disposed = true; closeSecurity(); stopScope(); });
withDefaults(defineProps<{ embedded?: boolean }>(), { embedded: false });
</script>

<template>
  <section id="security" class="flex scroll-mt-6 flex-col gap-3 rounded-xl border border-gray-200/80 bg-white p-5 sm:p-6">
    <div class="flex flex-wrap items-center justify-between gap-3">
      <h2 class="text-sm font-semibold text-gray-900">{{ t("securityPage.title") }}</h2>
      <Button v-if="!embedded" variant="outline" size="sm" :disabled="isLoading" @click="loadStatus">{{ t("common.refresh") }}</Button>
    </div>

    <div
      v-if="loadError"
      role="alert"
      class="rounded-lg border border-red-200 bg-red-50 px-3 py-2 text-xs text-red-700"
    >
      {{ t("securityPage.loadFailed") }}
    </div>

    <div class="divide-y divide-gray-100 border-t border-gray-100">
      <section class="py-4">
        <div class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
          <div class="min-w-0">
            <div class="flex flex-wrap items-center gap-2">
              <h3 class="text-sm font-medium text-gray-900">
                {{ t("securityPage.totp.title") }}
              </h3>
              <Badge variant="outline" :class="['gap-1.5 font-medium', stateBadgeClass]">
                <span class="h-1.5 w-1.5 shrink-0 rounded-full" :class="stateDotClass" />
                {{ t(`securityPage.states.${totpState}`) }}
              </Badge>
            </div>
            <p v-if="totpState === 'enabled' && enabledAt" class="mt-1 font-mono text-xs text-gray-500">
              {{ t("securityPage.totp.enabledAt", { date: enabledAt }) }}
            </p>
            <p v-if="totpState === 'unavailable'" class="mt-1.5 text-xs font-medium text-red-700">
              {{ t("securityPage.totp.recoveryGuidance") }}
            </p>
          </div>
          <div class="flex w-full flex-col gap-2 sm:w-auto sm:flex-row">
            <Button
              v-if="totpState === 'disabled'"
              size="sm"
              class="w-full sm:w-auto"
              @click="openSetup('enroll')"
            >
              {{ t("securityPage.totp.enable") }}
            </Button>
            <template v-else-if="totpState === 'enabled'">
              <Button variant="outline" size="sm" class="w-full sm:w-auto" @click="openSetup('replace')">
                {{ t("securityPage.totp.replace") }}
              </Button>
              <Button variant="ghost" size="sm" class="w-full text-red-600 hover:text-red-700 sm:w-auto" @click="disableOpen = true">
                {{ t("securityPage.totp.disable") }}
              </Button>
            </template>
            <Button v-else variant="outline" size="sm" class="w-full sm:w-auto" disabled>
              {{ t("securityPage.unavailableAction") }}
            </Button>
          </div>
        </div>
      </section>

      <section class="py-4">
        <div class="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
          <div class="flex min-w-0 items-center gap-2.5">
            <KeyRound class="h-4 w-4 shrink-0 text-gray-400" />
            <h3 class="text-sm font-medium text-gray-900">
              {{ t("securityPage.password.title") }}
            </h3>
          </div>
          <Button
            variant="outline"
            size="sm"
            class="w-full sm:w-auto"
            :disabled="totpState === 'unavailable'"
            @click="passwordOpen = true"
          >
            {{ t("securityPage.password.action") }}
          </Button>
        </div>
      </section>

      <section class="pt-4">
        <div class="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
          <div class="flex min-w-0 items-center gap-2.5">
            <LogOut class="h-4 w-4 shrink-0 text-gray-400" />
            <h3 class="text-sm font-medium text-gray-900">
              {{ t("securityPage.sessions.title") }}
            </h3>
          </div>
          <Button
            variant="outline"
            size="sm"
            class="w-full sm:w-auto"
            :disabled="totpState === 'unavailable'"
            @click="logoutAllOpen = true"
          >
            {{ t("securityPage.sessions.action") }}
          </Button>
        </div>
      </section>
    </div>

    <div v-if="isLoading && !status" class="flex items-center justify-center gap-2 py-2 text-xs text-gray-500">
      <Loader2 class="size-3.5 animate-spin" />
      {{ t("common.loading") }}
    </div>

    <TotpSetupDialog
      ref="setupDialog"
      v-model:open="setupOpen"
      :mode="setupMode"
      @completed="handleSetupCompleted"
    />
    <TotpDisableDialog
      v-model:open="disableOpen"
      @completed="handleDisableCompleted"
    />
    <ChangePasswordDialog
      v-model:open="passwordOpen"
      :totp-state="totpState"
    />
    <LogoutAllDialog
      v-model:open="logoutAllOpen"
      :totp-state="totpState"
    />
  </section>
</template>
