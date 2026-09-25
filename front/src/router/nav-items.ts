import type { Component } from "vue";
import {
  BadgeDollarSign,
  ChartNoAxesCombined,
  ClipboardList,
  KeyRound,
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
    path: "/dashboard",
    navKey: "dashboard",
    i18nKey: "sidebar.dashboard",
    icon: LayoutDashboard,
    section: "operations",
  },
  {
    path: "/record",
    navKey: "record",
    i18nKey: "sidebar.record",
    icon: ClipboardList,
    section: "traffic",
  },
  {
    path: "/usage-statistics",
    navKey: "usageStatistics",
    i18nKey: "sidebar.usageStatistics",
    icon: ChartNoAxesCombined,
    section: "traffic",
  },
  {
    path: "/provider",
    navKey: "provider",
    i18nKey: "sidebar.provider",
    icon: Server,
    section: "resources",
  },
  {
    path: "/api_key",
    navKey: "apiKey",
    i18nKey: "sidebar.apiKey",
    icon: KeyRound,
    section: "resources",
  },
  {
    path: "/rate-card",
    navKey: "rateCard",
    i18nKey: "sidebar.rateCard",
    icon: BadgeDollarSign,
    section: "governance",
  },
];
