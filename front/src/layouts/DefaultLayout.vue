<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { RouterLink, RouterView, useRoute, useRouter } from "vue-router";
import { useI18n } from "vue-i18n";
import {
  Check,
  Languages,
  LogOut,
  Menu,
  PanelLeftClose,
  PanelLeftOpen,
  Settings,
} from "lucide-vue-next";

import ManagerReauthDialog from "@/components/manager/ManagerReauthDialog.vue";
import { Avatar, AvatarFallback } from "@/components/ui/avatar";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import {
  Sheet,
  SheetContent,
  SheetHeader,
  SheetTitle,
} from "@/components/ui/sheet";
import {
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
} from "@/components/ui/tooltip";
import { navItems, navSectionOrder, type NavSection } from "@/router/nav-items";
import { logout as logoutSession } from "@/services/auth";
import { toastController } from "@/services/uiFeedback";
import { setStoredAppLocale } from "@/i18n";

const { t, locale } = useI18n();
const route = useRoute();
const router = useRouter();

const isCollapsed = ref(false);
const isMobileNavOpen = ref(false);
const isLoggingOut = ref(false);

type ManagerRouteMeta = {
  titleKey?: string;
  navKey?: string;
  parentNavKey?: string;
  navGroup?: NavSection;
};

const currentRouteMeta = computed(() => route.meta as ManagerRouteMeta);
const activeNavKey = computed(
  () => currentRouteMeta.value.parentNavKey || currentRouteMeta.value.navKey || "",
);
const groupedNavItems = computed(() =>
  navSectionOrder
    .map((section) => ({
      section,
      items: navItems.filter((item) => item.section === section),
    }))
    .filter((group) => group.items.length > 0),
);

const translateNavItem = (item: { text?: string; i18nKey?: string }) =>
  item.i18nKey ? t(item.i18nKey) : item.text || "";

const isLinkActive = (item: { path: string; navKey: string }) =>
  activeNavKey.value
    ? item.navKey === activeNavKey.value
    : route.path === item.path || route.path.startsWith(`${item.path}/`);

const currentPageTitle = computed(() => {
  if (currentRouteMeta.value.titleKey) return t(currentRouteMeta.value.titleKey);
  const item = navItems.find((entry) => isLinkActive(entry));
  return item ? translateNavItem(item) : t("app.header");
});

const documentTitle = computed(() => {
  const appTitle = t("app.header");
  return currentPageTitle.value === appTitle
    ? appTitle
    : `${currentPageTitle.value} - ${appTitle}`;
});

const setLanguage = (value: "en" | "zh") => {
  locale.value = value;
  setStoredAppLocale(value);
};

const handleLogout = async () => {
  if (isLoggingOut.value) return;
  isLoggingOut.value = true;
  try {
    const outcome = await logoutSession();
    isMobileNavOpen.value = false;
    await router.replace({ name: "Login" });
    if (!outcome.serverRevocationConfirmed) {
      toastController.warn(
        t("app.logoutLocalOnlyTitle"),
        t("app.logoutLocalOnlyDescription"),
      );
    }
  } finally {
    isLoggingOut.value = false;
  }
};

watch(
  () => route.fullPath,
  () => {
    isMobileNavOpen.value = false;
  },
);
watch(documentTitle, (title) => (document.title = title), { immediate: true });
</script>

<template>
  <TooltipProvider>
    <div class="flex h-dvh overflow-hidden bg-background font-sans">
      <aside
        class="hidden h-full shrink-0 flex-col overflow-hidden border-r border-sidebar-border bg-sidebar text-sidebar-foreground transition-[width] duration-200 md:flex"
        :class="isCollapsed ? 'w-16' : 'w-56'"
      >
        <div
          class="flex h-16 shrink-0 items-center border-b border-sidebar-border px-3"
          :class="isCollapsed ? 'justify-center' : 'gap-2'"
        >
          <div class="flex size-8 shrink-0 items-center justify-center rounded-md bg-primary text-sm font-semibold text-primary-foreground">
            C
          </div>
          <span v-if="!isCollapsed" class="min-w-0 flex-1 truncate text-sm font-semibold">
            {{ t("app.header") }}
          </span>
          <Tooltip>
            <TooltipTrigger as-child>
              <Button
                variant="ghost"
                size="icon-sm"
                :aria-label="t('app.toggleSidebar')"
                @click="isCollapsed = !isCollapsed"
              >
                <PanelLeftOpen v-if="isCollapsed" />
                <PanelLeftClose v-else />
              </Button>
            </TooltipTrigger>
            <TooltipContent side="right">{{ t("app.toggleSidebar") }}</TooltipContent>
          </Tooltip>
        </div>

        <nav class="flex min-h-0 flex-1 flex-col overflow-hidden px-2 py-3">
          <div
            v-for="group in groupedNavItems"
            :key="group.section"
            class="mb-3 last:mb-0"
          >
            <p
              v-if="!isCollapsed"
              class="px-2 pb-1.5 text-[10px] font-medium uppercase tracking-wider text-muted-foreground"
            >
              {{ t(`sidebar.sections.${group.section}`) }}
            </p>
            <ul class="flex list-none flex-col gap-0.5">
              <li v-for="item in group.items" :key="item.path">
                <Tooltip>
                  <TooltipTrigger as-child>
                    <RouterLink
                      :to="item.path"
                      class="flex min-h-8 items-center gap-2 rounded-md px-2 text-sm font-medium transition-colors hover:bg-sidebar-accent hover:text-sidebar-accent-foreground"
                      :class="[
                        isLinkActive(item) && 'bg-sidebar-accent text-sidebar-accent-foreground',
                        isCollapsed && 'justify-center',
                      ]"
                    >
                      <component :is="item.icon" class="size-4 shrink-0" />
                      <span v-if="!isCollapsed" class="min-w-0 flex-1 truncate">
                        {{ translateNavItem(item) }}
                      </span>
                    </RouterLink>
                  </TooltipTrigger>
                  <TooltipContent v-if="isCollapsed" side="right">
                    {{ translateNavItem(item) }}
                  </TooltipContent>
                </Tooltip>
              </li>
            </ul>
          </div>
        </nav>
      </aside>

      <div class="flex h-full min-w-0 flex-1 flex-col overflow-hidden">
        <header class="flex h-14 shrink-0 items-center gap-3 border-b border-border bg-background px-3 sm:px-4 md:h-16 md:px-6">
          <Button
            class="md:hidden"
            variant="outline"
            size="icon-sm"
            :aria-label="t('app.toggleSidebar')"
            @click="isMobileNavOpen = true"
          >
            <Menu />
          </Button>
          <h1 class="min-w-0 flex-1 truncate text-base font-semibold tracking-tight sm:text-lg">
            {{ currentPageTitle }}
          </h1>
          <div id="app-page-actions" class="flex min-w-0 items-center gap-2" />

          <DropdownMenu>
            <DropdownMenuTrigger as-child>
              <Button variant="ghost" size="icon" :aria-label="t('app.userMenu')">
                <Avatar class="size-8">
                  <AvatarFallback>A</AvatarFallback>
                </Avatar>
              </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" class="w-52">
              <DropdownMenuLabel>{{ t("app.administrator") }}</DropdownMenuLabel>
              <DropdownMenuSeparator />
              <DropdownMenuGroup>
                <DropdownMenuItem @select="router.push({ name: 'Settings' })">
                  <Settings />
                  {{ t("settingsPage.title") }}
                </DropdownMenuItem>
              </DropdownMenuGroup>
              <DropdownMenuSeparator />
              <DropdownMenuLabel class="flex items-center gap-2 text-xs font-normal text-muted-foreground">
                <Languages />
                {{ t("language.change") }}
              </DropdownMenuLabel>
              <DropdownMenuGroup>
                <DropdownMenuItem @select="setLanguage('zh')">
                  <Check :class="locale === 'zh' ? 'opacity-100' : 'opacity-0'" />
                  {{ t("language.chinese") }}
                </DropdownMenuItem>
                <DropdownMenuItem @select="setLanguage('en')">
                  <Check :class="locale === 'en' ? 'opacity-100' : 'opacity-0'" />
                  {{ t("language.english") }}
                </DropdownMenuItem>
              </DropdownMenuGroup>
              <DropdownMenuSeparator />
              <DropdownMenuGroup>
                <DropdownMenuItem :disabled="isLoggingOut" @select="handleLogout">
                  <LogOut />
                  {{ t("app.logout") }}
                </DropdownMenuItem>
              </DropdownMenuGroup>
            </DropdownMenuContent>
          </DropdownMenu>
        </header>

        <Sheet v-model:open="isMobileNavOpen">
          <SheetContent side="left" class="w-[min(19rem,calc(100vw-2rem))] p-0 sm:max-w-xs">
            <SheetHeader class="border-b border-border px-4 py-4 text-left">
              <SheetTitle class="flex items-center gap-3">
                <span class="flex size-8 items-center justify-center rounded-md bg-primary text-sm text-primary-foreground">C</span>
                {{ t("app.header") }}
              </SheetTitle>
            </SheetHeader>
            <nav class="flex flex-1 flex-col gap-3 overflow-hidden px-3 py-4">
              <div v-for="group in groupedNavItems" :key="group.section">
                <p class="px-2 pb-1.5 text-[10px] font-medium uppercase tracking-wider text-muted-foreground">
                  {{ t(`sidebar.sections.${group.section}`) }}
                </p>
                <ul class="flex list-none flex-col gap-1">
                  <li v-for="item in group.items" :key="item.path">
                    <RouterLink
                      :to="item.path"
                      class="flex min-h-10 items-center gap-3 rounded-md px-3 text-sm font-medium hover:bg-accent"
                      :class="isLinkActive(item) && 'bg-accent text-accent-foreground'"
                    >
                      <component :is="item.icon" class="size-4 shrink-0" />
                      <span class="truncate">{{ translateNavItem(item) }}</span>
                    </RouterLink>
                  </li>
                </ul>
              </div>
            </nav>
          </SheetContent>
        </Sheet>

        <main
          class="min-h-0 flex-1 overflow-y-auto overflow-x-hidden overscroll-y-contain"
          data-mobile-scroll-root
          data-page-scroll-root
        >
          <RouterView />
        </main>
      </div>
      <ManagerReauthDialog />
    </div>
  </TooltipProvider>
</template>
