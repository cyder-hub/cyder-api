import { RouteName } from "@/router/route-names";
import { createRouter, createWebHistory } from "vue-router";
import DefaultLayout from "@/layouts/DefaultLayout.vue";
import LoginLayout from "@/layouts/LoginLayout.vue";
import SettingsLayout from "@/layouts/SettingsLayout.vue";
import AccountLayout from "@/layouts/AccountLayout.vue";
import { useAuthStore } from "@/store/authStore";
import { getBootstrapStatus, restoreSession } from "@/services/auth";
import { registerLoginNavigation, registerSubjectNavigation } from "@/services/authRuntime";
import { decideAuthRoute, mayEnterAdminRoute, type AuthRouteKind } from "./auth-state";
import { mayEnterManagementRoute } from "./management-permissions";

const router = createRouter({
  history: createWebHistory(import.meta.env.BASE_URL),
  routes: [
    { path: "/", redirect: { name: RouteName.Account } },
    {
      path: "/account",
      component: AccountLayout,
      meta: { requiresAuth: true },
      children: [
        {
          path: "",
          name: RouteName.Account,
          component: () => import("@/pages/account-home/SelfHomePage.vue"),
          meta: { titleKey: "selfConsole.home", navKey: "selfHome" },
        },
        {
          path: "credit",
          name: RouteName.SelfCredit,
          component: () => import("@/pages/account-credit/SelfCreditPage.vue"),
          meta: { titleKey: "selfConsole.credit", navKey: "selfCredit" },
        },
        {
          path: "statistics",
          name: RouteName.SelfStatistics,
          component: () => import("@/pages/account-statistics/SelfStatisticsPage.vue"),
          meta: { titleKey: "selfConsole.statistics", navKey: "selfStatistics" },
        },
        {
          path: "records",
          name: RouteName.SelfRecords,
          component: () => import("@/pages/account-record/SelfRecordPage.vue"),
          meta: { titleKey: "selfConsole.records", navKey: "selfRecords" },
        },
        {
          path: "models",
          name: RouteName.SelfModels,
          component: () => import("@/pages/account-model/SelfModelPage.vue"),
          meta: { titleKey: "selfConsole.models", navKey: "selfModels" },
        },
        {
          path: "keys",
          name: RouteName.SelfKeys,
          component: () => import("@/pages/account-key/SelfKeyPage.vue"),
          meta: { titleKey: "selfConsole.keys", navKey: "selfKeys" },
        },
        {
          path: "sensitive-content",
          name: RouteName.SelfSensitiveContent,
          component: () => import("@/pages/account-sensitive-content/SelfSensitiveContentPage.vue"),
          meta: { titleKey: "sensitiveContent.title", navKey: "selfSensitiveContent" },
        },
        {
          path: "profile",
          name: RouteName.AccountProfile,
          component: () => import("@/pages/account/AccountPage.vue"),
          meta: { titleKey: "account.title", navKey: "profile" },
        },
      ],
    },
    {
      path: "/forbidden",
      component: AccountLayout,
      meta: { requiresAuth: true },
      children: [{
        path: "",
        name: RouteName.Forbidden,
        component: () => import("@/pages/account/ForbiddenPage.vue"),
      }],
    },
    {
      path: "/admin",
      component: DefaultLayout,
      meta: { requiresAuth: true, requiresManagement: true },
      children: [
        {
          path: "",
          redirect: { name: RouteName.Dashboard },
        },
        {
          path: "operation-records",
          name: RouteName.OperationAudit,
          component: () => import("@/pages/operation-audit/OperationAuditPage.vue"),
          meta: { titleKey: "operationAudit.title", navKey: "operationAudit", navGroup: "operations", operatorPriority: "primary" },
        },
        {
          path: "/operations/events",
          name: RouteName.OperationsEvents,
          component: () => import("@/pages/operations/OperationsEventsPage.vue"),
          meta: { titleKey: "operationsEvents.title", navKey: "operationsEvents", navGroup: "operations", operatorPriority: "primary" },
        },
        {
          path: "/operations/events/:id",
          name: RouteName.OperationsEventDetail,
          component: () => import("@/pages/operations/OperationsEventsPage.vue"),
          meta: { titleKey: "operationsEvents.title", navKey: "operationsEvents", navGroup: "operations", operatorPriority: "primary" },
        },
        {
          path: "dashboard",
          name: RouteName.Dashboard,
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
          name: RouteName.UsageStatistics,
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
          name: RouteName.User,
          component: () => import("@/pages/user/UserPage.vue"),
          meta: {
            requiresAdmin: true,
            titleKey: "userPage.title",
            navKey: "user",
            navGroup: "resources",
            operatorPriority: "secondary",
          },
        },
        {
          path: "user/:id",
          name: RouteName.UserDetail,
          component: () => import("@/pages/user/UserDetailPage.vue"),
          meta: {
            requiresAdmin: true,
            titleKey: "userPage.detail",
            navKey: "userDetail",
            parentNavKey: "user",
            navGroup: "resources",
            operatorPriority: "detail",
          },
        },
        {
          path: "user-groups",
          name: RouteName.UserGroups,
          component: () => import("@/pages/user-group/UserGroupPage.vue"),
          meta: {
            titleKey: "userGroups.title",
            navKey: "userGroups",
            navGroup: "resources",
            operatorPriority: "secondary",
          },
        },
        {
          path: "api_key",
          redirect: (to) => ({ name: RouteName.User, query: to.query }),
        },
        {
          path: "rate-card",
          name: RouteName.RateCard,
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
          name: RouteName.PricingAdjustment,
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
          name: RouteName.PricingSchedule,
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
          name: RouteName.Security,
          meta: { requiresAdmin: true },
          redirect: { name: RouteName.Settings, hash: "#security" },
        },
        {
          path: "portable-config",
          name: RouteName.PortableConfig,
          meta: { requiresAdmin: true },
          redirect: { name: RouteName.Settings, hash: "#portable-config" },
        },
        {
          path: "provider",
          name: RouteName.Provider,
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
          name: RouteName.Model,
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
          name: RouteName.LogicalModel,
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
          name: RouteName.ProviderRuntime,
          redirect: { name: RouteName.Dashboard, hash: "#runtime" },
        },
        {
          path: "cost",
          name: RouteName.Cost,
          redirect: (to) => ({ name: RouteName.UsageStatistics, query: to.query }),
        },
        {
          path: "fx-rate",
          name: RouteName.FxRate,
          redirect: (to) => ({
            name: RouteName.Settings,
            query: to.query,
            hash: "#fx-rate",
          }),
        },
        {
          path: "record",
          name: RouteName.Record,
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
          name: RouteName.ProviderNew,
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
          name: RouteName.ProviderEdit,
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
          name: RouteName.RateCardNew,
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
          name: RouteName.LegacyScheduleCheck,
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
          name: RouteName.PricingScheduleNew,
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
          name: RouteName.PricingScheduleEdit,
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
          name: RouteName.RateCardEdit,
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
          name: RouteName.ModelEdit,
          redirect: (to) => ({
            name: RouteName.Model,
            query: { ...to.query, edit: String(to.params.id) },
          }),
        },
      ],
    },
    {
      path: "/admin/settings",
      component: SettingsLayout,
      meta: { requiresAuth: true, requiresManagement: true },
      children: [
        {
          path: "",
          name: RouteName.Settings,
          component: () => import("@/pages/settings/SettingsPage.vue"),
          meta: { titleKey: "settingsPage.title" },
        },
        {
          path: "notifications",
          name: RouteName.OperationsSettings,
          component: () => import("@/pages/operations/OperationsSettingsPage.vue"),
          meta: { titleKey: "operationsSettings.title" },
        },
      ],
    },
    {
      path: "/login",
      component: LoginLayout,
      children: [
        {
          path: "",
          name: RouteName.Login,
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
          name: RouteName.Bootstrap,
          component: () => import("@/pages/bootstrap/BootstrapPage.vue"),
          meta: {
            titleKey: "bootstrapPage.title",
          },
        },
      ],
    },
    {
      path: "/:pathMatch(.*)*",
      name: RouteName.NotFound,
      component: () => import("@/pages/NotFound.vue"),
    },
  ],
});

registerLoginNavigation(() => {
  if (router.currentRoute.value.name !== RouteName.Login) {
    void router.push({ name: RouteName.Login });
  }
});

registerSubjectNavigation((_subject) => {
  const current = router.currentRoute.value;
  if (current.name === RouteName.Login) {
    void router.replace({ name: RouteName.Account });
  } else if (current.matched.some((record) => record.meta.requiresManagement)) {
    void router.replace({ name: RouteName.Account });
  }
});

router.beforeEach(async (to, _from, next) => {
  const authStore = useAuthStore();
  const bootstrapState = await authStore.resolveBootstrapState(getBootstrapStatus);
  const requiresAuth = to.matched.some((record) => record.meta.requiresAuth);
  const requiresAdmin = to.matched.some((record) => record.meta.requiresAdmin);
  const requiresManagement = to.matched.some((record) => record.meta.requiresManagement);
  const permitted = () => mayEnterAdminRoute(authStore.subject, requiresAdmin)
    && mayEnterManagementRoute(authStore.subject, requiresManagement, to.name);
  const routeKind: AuthRouteKind =
    to.name === RouteName.Bootstrap
      ? "bootstrap"
      : to.name === RouteName.Login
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
    next({ name: RouteName.Bootstrap });
    return;
  }
  if (decision === "login") {
    next({ name: RouteName.Login });
    return;
  }
  if (decision === "account") {
    next({ name: RouteName.Account });
    return;
  }
  if (decision === "restore") {
    const refreshed = await restoreSession();
    if (!refreshed) {
      if (routeKind === "login") {
        next();
      } else {
        next({ name: RouteName.Login });
      }
      return;
    }
    if (!permitted()) {
      next({ name: RouteName.Forbidden });
      return;
    }
    if (routeKind === "protected") {
      next();
    } else {
      next({ name: RouteName.Account });
    }
    return;
  }
  if (!permitted()) {
    next({ name: RouteName.Forbidden });
    return;
  }
  next();
});

export default router;
