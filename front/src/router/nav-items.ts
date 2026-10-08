import type { Component } from "vue";
import {
  BadgeDollarSign,
  ChartNoAxesCombined,
  ClipboardList,
  UsersRound,
  LayoutDashboard,
  KeyRound,
  House,
  Server,
  ShieldCheck,
  Bell,
} from "lucide-vue-next";
import { RouteName } from "./route-names.ts";

export type NavItem = {
  name: RouteName;
  i18nKey: string;
  icon: Component;
  navKey: string;
  section: NavSection;
};

export type NavSection = "operations" | "traffic" | "resources" | "governance";

export const navSectionOrder: NavSection[] = [
  "operations",
  "traffic",
  "resources",
  "governance",
];

export const selfNavItems: NavItem[] = [
  { name: RouteName.Account, navKey: "selfHome", i18nKey: "selfConsole.home", icon: House, section: "operations" },
  { name: RouteName.SelfStatistics, navKey: "selfStatistics", i18nKey: "selfConsole.statistics", icon: ChartNoAxesCombined, section: "operations" },
  { name: RouteName.SelfCredit, navKey: "selfCredit", i18nKey: "selfConsole.credit", icon: BadgeDollarSign, section: "operations" },
  { name: RouteName.SelfRecords, navKey: "selfRecords", i18nKey: "selfConsole.records", icon: ClipboardList, section: "operations" },
  { name: RouteName.SelfModels, navKey: "selfModels", i18nKey: "selfConsole.models", icon: Server, section: "operations" },
  { name: RouteName.SelfKeys, navKey: "selfKeys", i18nKey: "selfConsole.keys", icon: KeyRound, section: "operations" },
  { name: RouteName.SelfSensitiveContent, navKey: "selfSensitiveContent", i18nKey: "sensitiveContent.title", icon: ShieldCheck, section: "operations" },
];

export const navItems: NavItem[] = [
  {
    name: RouteName.Dashboard,
    navKey: "dashboard",
    i18nKey: "sidebar.dashboard",
    icon: LayoutDashboard,
    section: "operations",
  },
  {
    name: RouteName.OperationAudit,
    navKey: "operationAudit",
    i18nKey: "operationAudit.title",
    icon: ShieldCheck,
    section: "operations",
  },
  {
    name: RouteName.OperationsEvents,
    navKey: "operationsEvents",
    i18nKey: "operationsEvents.title",
    icon: Bell,
    section: "operations",
  },
  {
    name: RouteName.Record,
    navKey: "record",
    i18nKey: "sidebar.record",
    icon: ClipboardList,
    section: "traffic",
  },
  {
    name: RouteName.UsageStatistics,
    navKey: "usageStatistics",
    i18nKey: "sidebar.usageStatistics",
    icon: ChartNoAxesCombined,
    section: "traffic",
  },
  {
    name: RouteName.Provider,
    navKey: "provider",
    i18nKey: "sidebar.provider",
    icon: Server,
    section: "resources",
  },
  {
    name: RouteName.User,
    navKey: "user",
    i18nKey: "userPage.title",
    icon: UsersRound,
    section: "resources",
  },
  {
    name: RouteName.UserGroups,
    navKey: "userGroups",
    i18nKey: "userGroups.title",
    icon: UsersRound,
    section: "resources",
  },
  {
    name: RouteName.RateCard,
    navKey: "rateCard",
    i18nKey: "sidebar.rateCard",
    icon: BadgeDollarSign,
    section: "governance",
  },
];
