<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { RouterLink, RouterView, useRoute } from "vue-router";
import { useI18n } from "vue-i18n";
import {
  Menu,
  PanelLeftClose,
  PanelLeftOpen,
  ArrowLeftRight,
} from "lucide-vue-next";

import IdentityMenu from "@/components/account/IdentityMenu.vue";
import { Button } from "@/components/ui/button";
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
import { navSectionOrder, type NavItem, type NavSection } from "@/router/nav-items";
import { onAccountScopeChange, onAccountVerificationChange } from "@/services/accountScope";
import { useAuthStore } from "@/store/authStore";
import { mayEnterManagementRoute, mayPerformUserOperation } from "@/router/management-permissions";
import { RouteName } from "@/router/route-names";

const props = withDefaults(defineProps<{
  items: readonly NavItem[];
  showSections?: boolean;
}>(), { showSections: true });

const { t } = useI18n();
const route = useRoute();
const auth = useAuthStore();
const inManagement = computed(() => route.matched.some((record) => record.meta.requiresManagement));
const consoleSwitch = computed(() => inManagement.value
  ? { name: RouteName.Account, label: t("account.enterAccount") }
  : mayEnterManagementRoute(auth.subject, true, RouteName.Dashboard)
    ? { name: RouteName.Dashboard, label: t("account.enterAdmin") }
    : null);

const isCollapsed = ref(false);
const isMobileNavOpen = ref(false);
const contentElement = ref<HTMLElement | null>(null);

type ManagerRouteMeta = {
  fixedContent?: boolean;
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
  props.showSections
    ? navSectionOrder
      .map((section) => ({
        section,
        items: props.items.filter((item) => item.section === section),
      }))
      .filter((group) => group.items.length > 0)
    : [{ section: "operations" as const, items: props.items }],
);

const translateNavItem = (item: { text?: string; i18nKey?: string }) =>
  item.i18nKey ? t(item.i18nKey) : item.text || "";

const isLinkActive = (item: NavItem) =>
  activeNavKey.value
    ? item.navKey === activeNavKey.value
    : route.name === item.name;

const currentPageTitle = computed(() => {
  if (
    route.name === RouteName.User &&
    !mayPerformUserOperation(auth.subject, "USER_MANAGEMENT")
  ) {
    return t("userGroups.title");
  }
  if (currentRouteMeta.value.titleKey) return t(currentRouteMeta.value.titleKey);
  const item = props.items.find((entry) => isLinkActive(entry));
  return item ? translateNavItem(item) : t("app.header");
});

const documentTitle = computed(() => {
  const appTitle = t("app.header");
  return currentPageTitle.value === appTitle
    ? appTitle
    : `${currentPageTitle.value} - ${appTitle}`;
});

watch(
  () => route.fullPath,
  () => {
    isMobileNavOpen.value = false;
  },
);
watch(documentTitle, (title) => (document.title = title), { immediate: true });
watch(() => route.path, () => { contentElement.value?.scrollTo({ top: 0 }); });
const stopScope = onAccountScopeChange(() => { isMobileNavOpen.value = false; });
const stopVerification = onAccountVerificationChange((state) => {
  if (state.pending) isMobileNavOpen.value = false;
});
onBeforeUnmount(() => { stopScope(); stopVerification(); });
</script>

<template>
  <TooltipProvider>
    <div class="console-shell flex h-dvh overflow-hidden bg-background font-sans" data-console-shell>
      <aside
        class="hidden h-full shrink-0 flex-col overflow-hidden border-r border-sidebar-border bg-sidebar text-sidebar-foreground transition-[width] duration-200 md:flex"
        :class="isCollapsed ? 'w-16' : 'w-64'"
      >
        <div
          class="flex h-16 shrink-0 items-center border-b border-sidebar-border px-3"
          :class="isCollapsed ? 'justify-center' : 'gap-2'"
        >
          <div v-if="!isCollapsed" class="flex size-8 shrink-0 items-center justify-center rounded-md bg-primary text-sm font-semibold text-primary-foreground">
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
                data-sidebar-toggle
                @click="isCollapsed = !isCollapsed"
              >
                <PanelLeftOpen v-if="isCollapsed" />
                <PanelLeftClose v-else />
              </Button>
            </TooltipTrigger>
            <TooltipContent side="right">{{ t("app.toggleSidebar") }}</TooltipContent>
          </Tooltip>
        </div>

        <nav class="flex min-h-0 flex-1 flex-col overflow-y-auto px-2 py-3">
          <div
            v-for="group in groupedNavItems"
            :key="group.section"
            class="mb-3 last:mb-0"
          >
            <p
              v-if="!isCollapsed && showSections"
              class="px-2 pb-1.5 text-[10px] font-medium uppercase tracking-wider text-muted-foreground"
            >
              {{ t(`sidebar.sections.${group.section}`) }}
            </p>
            <ul class="flex list-none flex-col gap-0.5">
              <li v-for="item in group.items" :key="item.name">
                <Tooltip>
                  <TooltipTrigger as-child>
                    <RouterLink
                      :to="{ name: item.name }"
                      :aria-label="translateNavItem(item)"
                      :aria-current="isLinkActive(item) ? 'page' : undefined"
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
        <div v-if="consoleSwitch" class="shrink-0 border-t border-sidebar-border p-2" data-console-switch>
          <Tooltip>
            <TooltipTrigger as-child>
              <Button as-child variant="ghost" class="w-full justify-start" :class="isCollapsed && 'justify-center px-0'">
                <RouterLink :to="{ name: consoleSwitch.name }" :aria-label="consoleSwitch.label">
                  <ArrowLeftRight class="size-4 shrink-0" />
                  <span v-if="!isCollapsed" class="truncate">{{ consoleSwitch.label }}</span>
                </RouterLink>
              </Button>
            </TooltipTrigger>
            <TooltipContent v-if="isCollapsed" side="right">{{ consoleSwitch.label }}</TooltipContent>
          </Tooltip>
        </div>
      </aside>

      <div class="flex h-full min-w-0 flex-1 flex-col overflow-hidden">
        <header class="console-header flex h-14 shrink-0 items-center gap-3 border-b border-border bg-background md:h-16">
          <Button
            class="md:hidden"
            variant="outline"
            size="icon-sm"
            :aria-label="t('app.toggleSidebar')"
            data-mobile-nav-trigger
            @click="isMobileNavOpen = true"
          >
            <Menu />
          </Button>
          <h1 id="console-page-title" class="min-w-0 flex-1 truncate text-base font-semibold tracking-tight sm:text-lg">
            {{ currentPageTitle }}
          </h1>
          <IdentityMenu />
        </header>

        <Sheet v-model:open="isMobileNavOpen">
          <SheetContent side="left" class="w-[min(19rem,calc(100vw-2rem))] p-0 sm:max-w-xs">
            <SheetHeader class="border-b border-border px-4 py-4 text-left">
              <SheetTitle class="flex items-center gap-3">
                <span class="flex size-8 items-center justify-center rounded-md bg-primary text-sm text-primary-foreground">C</span>
                {{ t("app.header") }}
              </SheetTitle>
            </SheetHeader>
            <nav class="flex flex-1 flex-col gap-3 overflow-y-auto px-3 py-4">
              <div v-for="group in groupedNavItems" :key="group.section">
                <p v-if="showSections" class="px-2 pb-1.5 text-[10px] font-medium uppercase tracking-wider text-muted-foreground">
                  {{ t(`sidebar.sections.${group.section}`) }}
                </p>
                <ul class="flex list-none flex-col gap-1">
                  <li v-for="item in group.items" :key="item.name">
                    <RouterLink
                      :to="{ name: item.name }"
                      :aria-current="isLinkActive(item) ? 'page' : undefined"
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
            <div v-if="consoleSwitch" class="shrink-0 border-t border-border p-3" data-console-switch>
              <Button as-child variant="ghost" class="w-full justify-start">
                <RouterLink :to="{ name: consoleSwitch.name }"><ArrowLeftRight />{{ consoleSwitch.label }}</RouterLink>
              </Button>
            </div>
          </SheetContent>
        </Sheet>

        <main
          ref="contentElement"
          aria-labelledby="console-page-title"
          class="console-content min-h-0 flex-1 overflow-y-auto overflow-x-hidden overscroll-y-contain"
          :class="{ 'console-content--fixed': currentRouteMeta.fixedContent }"
          data-mobile-scroll-root
          data-page-scroll-root
        >
          <div class="console-page"><RouterView /></div>
        </main>
      </div>
      <slot />
    </div>
  </TooltipProvider>
</template>
