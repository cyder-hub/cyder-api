import { createRouter, createWebHistory } from "vue-router";
import DefaultLayout from "@/layouts/DefaultLayout.vue";
import LoginLayout from "@/layouts/LoginLayout.vue";
import SettingsLayout from "@/layouts/SettingsLayout.vue";
import AccountLayout from "@/layouts/AccountLayout.vue";
import { useAuthStore } from "@/store/authStore";
import { getBootstrapStatus, restoreSession } from "@/services/auth";
import { registerLoginNavigation, registerSubjectNavigation } from "@/services/authRuntime";
import { decideAuthRoute, mayEnterAdminRoute, type AuthRouteKind } from "./auth-state";

const router = createRouter({
  history: createWebHistory(import.meta.env.BASE_URL),
  routes: [
    { path: "/", redirect: { name: "Account" } },
    {
      path: "/account",
      component: AccountLayout,
      meta: { requiresAuth: true },
      children: [{
        path: "",
        name: "Account",
        component: () => import("@/pages/account/AccountPage.vue"),
        meta: { titleKey: "account.title" },
      }],
    },
    {
      path: "/forbidden",
      component: AccountLayout,
      meta: { requiresAuth: true },
      children: [{
        path: "",
        name: "Forbidden",
        component: () => import("@/pages/account/ForbiddenPage.vue"),
      }],
    },
    {
      path: "/admin",
      component: DefaultLayout,
      meta: { requiresAuth: true, requiresAdmin: true },
      children: [
        {
          path: "",
          redirect: { name: "Dashboard" },
        },
        {
          path: "dashboard",
          name: "Dashboard",
          component: () => import("@/pages/dashboard/DashboardPage.vue"),
          meta: {
            titleKey: "dashboard.title",
            navKey: "dashboard",
            navGroup: "operations",
            operatorPriority: "primary",
          },
        },
        {
          path: "usage-statistics",
          name: "UsageStatistics",
          component: () => import("@/pages/usage-statistics/UsageStatisticsPage.vue"),
          meta: {
            titleKey: "usageStatistics.title",
            navKey: "usageStatistics",
            navGroup: "traffic",
            operatorPriority: "primary",
          },
        },
        {
          path: "user",
          name: "User",
          component: () => import("@/pages/user/UserPage.vue"),
          meta: {
            titleKey: "userPage.title",
            navKey: "user",
            navGroup: "resources",
            operatorPriority: "secondary",
          },
        },
        {
          path: "user/:id",
          name: "UserDetail",
          component: () => import("@/pages/user/UserDetailPage.vue"),
          meta: {
            titleKey: "userPage.detail",
            navKey: "userDetail",
            parentNavKey: "user",
            navGroup: "resources",
            operatorPriority: "detail",
          },
        },
        {
          path: "api_key",
          redirect: (to) => ({ name: "User", query: to.query }),
        },
        {
          path: "rate-card",
          name: "RateCard",
          component: () => import("@/pages/rate-card/RateCardPage.vue"),
          meta: {
            titleKey: "rateCardPage.title",
            navKey: "rateCard",
            navGroup: "governance",
            operatorPriority: "secondary",
          },
        },
        {
          path: "pricing-adjustment",
          name: "PricingAdjustment",
          component: () => import("@/pages/pricing-adjustment/PricingAdjustmentPage.vue"),
          meta: {
            titleKey: "pricingAdjustmentPage.title",
            navKey: "pricingAdjustment",
            navGroup: "governance",
            operatorPriority: "secondary",
          },
        },
        {
          path: "pricing-schedule",
          name: "PricingSchedule",
          component: () => import("@/pages/pricing-schedule/PricingSchedulePage.vue"),
          meta: {
            titleKey: "pricingSchedulePage.title",
            navKey: "rateCard",
            navGroup: "governance",
            operatorPriority: "secondary",
          },
        },
        {
          path: "security",
          name: "Security",
          redirect: { name: "Settings", hash: "#security" },
        },
        {
          path: "portable-config",
          name: "PortableConfig",
          redirect: { name: "Settings", hash: "#portable-config" },
        },
        {
          path: "provider",
          name: "Provider",
          component: () => import("@/pages/provider/ProviderPage.vue"),
          meta: {
            titleKey: "providerPage.title",
            navKey: "provider",
            navGroup: "resources",
            operatorPriority: "secondary",
          },
        },
        {
          path: "model",
          name: "Model",
          component: () => import("@/pages/model/ModelPage.vue"),
          meta: {
            titleKey: "providerPage.title",
            navKey: "provider",
            navGroup: "resources",
            operatorPriority: "secondary",
          },
        },
        {
          path: "logical-model",
          name: "LogicalModel",
          component: () => import("@/pages/logical-model/LogicalModelPage.vue"),
          meta: {
            titleKey: "providerPage.title",
            navKey: "provider",
            navGroup: "resources",
            operatorPriority: "secondary",
          },
        },
        {
          path: "provider/runtime",
          name: "ProviderRuntime",
          redirect: { name: "Dashboard", hash: "#runtime" },
        },
        {
          path: "cost",
          name: "Cost",
          redirect: (to) => ({ name: "UsageStatistics", query: to.query }),
        },
        {
          path: "fx-rate",
          name: "FxRate",
          redirect: (to) => ({
            name: "Settings",
            query: to.query,
            hash: "#fx-rate",
          }),
        },
        {
          path: "record",
          name: "Record",
          component: () => import("@/pages/record/RecordPage.vue"),
          meta: {
            titleKey: "recordPage.title",
            navKey: "record",
            navGroup: "traffic",
            operatorPriority: "primary",
          },
        },
        {
          path: "provider/new",
          name: "ProviderNew",
          component: () => import("@/pages/provider-edit/ProviderEditPage.vue"),
          meta: {
            titleKey: "providerEditPage.titleAdd",
            navKey: "providerNew",
            parentNavKey: "provider",
            navGroup: "resources",
            operatorPriority: "detail",
          },
        },
        {
          path: "provider/edit/:id",
          name: "ProviderEdit",
          component: () => import("@/pages/provider-edit/ProviderEditPage.vue"),
          meta: {
            titleKey: "providerEditPage.titleEdit",
            navKey: "providerEdit",
            parentNavKey: "provider",
            navGroup: "resources",
            operatorPriority: "detail",
          },
        },
        {
          path: "rate-card/new",
          name: "RateCardNew",
          component: () => import("@/pages/rate-card/RateCardNewPage.vue"),
          meta: {
            titleKey: "rateCardNewPage.title",
            navKey: "rateCardNew",
            parentNavKey: "rateCard",
            navGroup: "governance",
            operatorPriority: "detail",
          },
        },
        {
          path: "rate-card/legacy-schedule-check",
          name: "LegacyScheduleCheck",
          component: () => import("@/pages/rate-card/LegacyScheduleCheckPage.vue"),
          meta: {
            titleKey: "legacyScheduleCheck.title",
            navKey: "legacyScheduleCheck",
            parentNavKey: "rateCard",
            navGroup: "governance",
            operatorPriority: "detail",
          },
        },
        {
          path: "pricing-schedule/new",
          name: "PricingScheduleNew",
          component: () => import("@/pages/pricing-schedule/PricingScheduleNewPage.vue"),
          meta: {
            titleKey: "pricingSchedulePage.newTitle",
            navKey: "pricingScheduleNew",
            parentNavKey: "rateCard",
            navGroup: "governance",
            operatorPriority: "detail",
          },
        },
        {
          path: "pricing-schedule/:id/edit",
          name: "PricingScheduleEdit",
          component: () => import("@/pages/pricing-schedule/PricingScheduleEditPage.vue"),
          meta: {
            titleKey: "pricingSchedulePage.editTitle",
            navKey: "pricingScheduleEdit",
            parentNavKey: "rateCard",
            navGroup: "governance",
            operatorPriority: "detail",
          },
        },
        {
          path: "rate-card/edit/:id",
          name: "RateCardEdit",
          component: () => import("@/pages/rate-card/RateCardEditPage.vue"),
          meta: {
            titleKey: "rateCardEditPage.title",
            navKey: "rateCardEdit",
            parentNavKey: "rateCard",
            navGroup: "governance",
            operatorPriority: "detail",
          },
        },
        {
          path: "model/edit/:id",
          name: "ModelEdit",
          redirect: (to) => ({
            name: "Model",
            query: { ...to.query, edit: String(to.params.id) },
          }),
        },
      ],
    },
    {
      path: "/admin/settings",
      component: SettingsLayout,
      meta: { requiresAuth: true, requiresAdmin: true },
      children: [
        {
          path: "",
          name: "Settings",
          component: () => import("@/pages/settings/SettingsPage.vue"),
          meta: { titleKey: "settingsPage.title" },
        },
      ],
    },
    {
      path: "/login",
      component: LoginLayout,
      children: [
        {
          path: "",
          name: "Login",
          component: () => import("@/pages/login/LoginPage.vue"),
          meta: {
            titleKey: "loginPage.title",
          },
        },
      ],
    },
    {
      path: "/bootstrap",
      component: LoginLayout,
      children: [
        {
          path: "",
          name: "Bootstrap",
          component: () => import("@/pages/bootstrap/BootstrapPage.vue"),
          meta: {
            titleKey: "bootstrapPage.title",
          },
        },
      ],
    },
    {
      path: "/:pathMatch(.*)*",
      name: "NotFound",
      component: () => import("@/pages/NotFound.vue"),
    },
  ],
});

registerLoginNavigation(() => {
  if (router.currentRoute.value.name !== "Login") {
    void router.push({ name: "Login" });
  }
});

registerSubjectNavigation((_subject) => {
  const current = router.currentRoute.value;
  if (current.name === "Login") {
    void router.replace({ name: "Account" });
  } else if (current.matched.some((record) => record.meta.requiresAdmin)) {
    void router.replace({ name: "Account" });
  }
});

router.beforeEach(async (to, _from, next) => {
  const authStore = useAuthStore();
  const bootstrapState = await authStore.resolveBootstrapState(getBootstrapStatus);
  const requiresAuth = to.matched.some((record) => record.meta.requiresAuth);
  const requiresAdmin = to.matched.some((record) => record.meta.requiresAdmin);
  const routeKind: AuthRouteKind =
    to.name === "Bootstrap"
      ? "bootstrap"
      : to.name === "Login"
        ? "login"
        : requiresAuth
          ? "protected"
          : "public";
  const decision = decideAuthRoute({
    bootstrapState,
    routeKind,
    lifecycle: authStore.lifecycle,
  });

  if (decision === "bootstrap") {
    next({ name: "Bootstrap" });
    return;
  }
  if (decision === "login") {
    next({ name: "Login" });
    return;
  }
  if (decision === "account") {
    next({ name: "Account" });
    return;
  }
  if (decision === "restore") {
    const refreshed = await restoreSession();
    if (!refreshed) {
      if (routeKind === "login") {
        next();
      } else {
        next({ name: "Login" });
      }
      return;
    }
    if (!mayEnterAdminRoute(authStore.subject, requiresAdmin)) {
      next({ name: "Forbidden" });
      return;
    }
    if (routeKind === "protected") {
      next();
    } else {
      next({ name: "Account" });
    }
    return;
  }
  if (!mayEnterAdminRoute(authStore.subject, requiresAdmin)) {
    next({ name: "Forbidden" });
    return;
  }
  next();
});

export default router;
