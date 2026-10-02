<script setup lang="ts">
import { RouteName } from "@/router/route-names";
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import { useRoute, useRouter } from "vue-router";
import { Check, Languages, LogOut, Settings, Shield, UserRound } from "lucide-vue-next";
import { Avatar, AvatarFallback } from "@/components/ui/avatar";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu, DropdownMenuContent, DropdownMenuGroup, DropdownMenuItem,
  DropdownMenuLabel, DropdownMenuSeparator, DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { useAuthStore } from "@/store/authStore";
import { logout } from "@/services/auth";
import { toastController } from "@/services/uiFeedback";
import { setStoredAppLocale } from "@/i18n";
import { mayEnterManagementRoute } from "@/router/management-permissions";

const { t, locale } = useI18n();
const route = useRoute();
const router = useRouter();
const auth = useAuthStore();
const isLoggingOut = ref(false);
const initials = computed(() => (auth.subject?.nickname || auth.subject?.username || "?").slice(0, 1).toUpperCase());

function setLanguage(value: "en" | "zh") {
  locale.value = value;
  setStoredAppLocale(value);
}

async function handleLogout() {
  if (isLoggingOut.value) return;
  isLoggingOut.value = true;
  try {
    const outcome = await logout();
    await router.replace({ name: RouteName.Login });
    if (!outcome.serverRevocationConfirmed) {
      toastController.warn(t("app.logoutLocalOnlyTitle"), t("app.logoutLocalOnlyDescription"));
    }
  } finally {
    isLoggingOut.value = false;
  }
}
</script>

<template>
  <DropdownMenu>
    <DropdownMenuTrigger as-child>
      <Button variant="ghost" size="icon" :aria-label="t('app.userMenu')">
        <Avatar class="size-8"><AvatarFallback>{{ initials }}</AvatarFallback></Avatar>
      </Button>
    </DropdownMenuTrigger>
    <DropdownMenuContent align="end" class="w-56">
      <DropdownMenuLabel class="min-w-0">
        <span class="block truncate text-sm">{{ auth.subject?.nickname || auth.subject?.username }}</span>
        <span class="block truncate text-xs font-normal text-muted-foreground">{{ auth.subject?.username }}</span>
      </DropdownMenuLabel>
      <DropdownMenuSeparator />
      <DropdownMenuGroup>
        <DropdownMenuItem v-if="route.name !== RouteName.AccountProfile" @select="router.push({ name: RouteName.AccountProfile })">
          <UserRound />{{ t("account.title") }}
        </DropdownMenuItem>
        <DropdownMenuItem v-if="mayEnterManagementRoute(auth.subject, true, RouteName.Dashboard) && !route.matched.some((record) => record.meta.requiresManagement)" @select="router.push({ name: RouteName.Dashboard })">
          <Shield />{{ t("account.enterAdmin") }}
        </DropdownMenuItem>
        <DropdownMenuItem v-if="mayEnterManagementRoute(auth.subject, true, RouteName.Settings) && route.name !== RouteName.Settings" @select="router.push({ name: RouteName.Settings })">
          <Settings />{{ t("settingsPage.title") }}
        </DropdownMenuItem>
      </DropdownMenuGroup>
      <DropdownMenuSeparator />
      <DropdownMenuLabel class="flex items-center gap-2 text-xs font-normal text-muted-foreground">
        <Languages />{{ t("language.change") }}
      </DropdownMenuLabel>
      <DropdownMenuGroup>
        <DropdownMenuItem @select="setLanguage('zh')">
          <Check :class="locale === 'zh' ? 'opacity-100' : 'opacity-0'" />{{ t("language.chinese") }}
        </DropdownMenuItem>
        <DropdownMenuItem @select="setLanguage('en')">
          <Check :class="locale === 'en' ? 'opacity-100' : 'opacity-0'" />{{ t("language.english") }}
        </DropdownMenuItem>
      </DropdownMenuGroup>
      <DropdownMenuSeparator />
      <DropdownMenuItem :disabled="isLoggingOut" @select="handleLogout">
        <LogOut />{{ t("app.logout") }}
      </DropdownMenuItem>
    </DropdownMenuContent>
  </DropdownMenu>
</template>
