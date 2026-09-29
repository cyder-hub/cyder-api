import type { Component } from "vue";
import {
  BadgeDollarSign,
  ChartNoAxesCombined,
  ClipboardList,
  UsersRound,
  LayoutDashboard,
  Server,
} from "lucide-vue-next";

type NavItem = {
  path: string;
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

export const navItems: NavItem[] = [
  {
    path: "/admin/dashboard",
    navKey: "dashboard",
    i18nKey: "sidebar.dashboard",
    icon: LayoutDashboard,
    section: "operations",
  },
  {
    path: "/admin/record",
    navKey: "record",
    i18nKey: "sidebar.record",
    icon: ClipboardList,
    section: "traffic",
  },
  {
    path: "/admin/usage-statistics",
    navKey: "usageStatistics",
    i18nKey: "sidebar.usageStatistics",
    icon: ChartNoAxesCombined,
    section: "traffic",
  },
  {
    path: "/admin/provider",
    navKey: "provider",
    i18nKey: "sidebar.provider",
    icon: Server,
    section: "resources",
  },
  {
    path: "/admin/user",
    navKey: "user",
    i18nKey: "userPage.title",
    icon: UsersRound,
    section: "resources",
  },
  {
    path: "/admin/rate-card",
    navKey: "rateCard",
    i18nKey: "sidebar.rateCard",
    icon: BadgeDollarSign,
    section: "governance",
  },
];
