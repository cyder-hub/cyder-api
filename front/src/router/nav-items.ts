import type { Component } from "vue";
import {
  Activity,
  ArrowRightLeft,
  BadgeDollarSign,
  BadgePercent,
  ChartNoAxesCombined,
  ClipboardList,
  KeyRound,
  LayoutDashboard,
  Network,
  PackageOpen,
  Server,
  ShieldCheck,
  RefreshCw,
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
    path: "/provider/runtime",
    navKey: "providerRuntime",
    i18nKey: "sidebar.providerRuntime",
    icon: Activity,
    section: "operations",
  },
  {
    path: "/cost",
    navKey: "cost",
    i18nKey: "sidebar.cost",
    icon: ChartNoAxesCombined,
    section: "operations",
  },
  {
    path: "/fx-rate",
    navKey: "fxRate",
    i18nKey: "sidebar.fxRate",
    icon: RefreshCw,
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
    path: "/provider",
    navKey: "provider",
    i18nKey: "sidebar.provider",
    icon: Server,
    section: "resources",
  },
  {
    path: "/model",
    navKey: "model",
    i18nKey: "sidebar.model",
    icon: ArrowRightLeft,
    section: "resources",
  },
  {
    path: "/logical-model",
    navKey: "logicalModel",
    i18nKey: "sidebar.logicalModel",
    icon: Network,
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
  {
    path: "/pricing-adjustment",
    navKey: "pricingAdjustment",
    i18nKey: "sidebar.pricingAdjustment",
    icon: BadgePercent,
    section: "governance",
  },
  {
    path: "/security",
    navKey: "security",
    i18nKey: "sidebar.security",
    icon: ShieldCheck,
    section: "governance",
  },
  {
    path: "/portable-config",
    navKey: "portableConfig",
    i18nKey: "sidebar.portableConfig",
    icon: PackageOpen,
    section: "governance",
  },
];
