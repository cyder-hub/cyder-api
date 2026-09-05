import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import { navItems } from "../src/router/nav-items.ts";

const ROOT = new URL("../", import.meta.url);

async function source(path) {
  return readFile(new URL(path, ROOT), "utf8");
}

async function messages(locale) {
  return JSON.parse(
    await source(`src/i18n/locales/${locale}/messages.json`),
  );
}

function getPath(value, path) {
  return path.split(".").reduce((current, key) => current?.[key], value);
}

const REQUIRED_COPY = [
  "portableConfigPage.title",
  "portableConfigPage.notBackup",
  "portableConfigPage.scope.includedDescription",
  "portableConfigPage.scope.excludedDescription",
  "portableConfigPage.scope.keyRuleDescription",
  "portableConfigPage.scope.resetRule",
  "portableConfigPage.preview.dependencies",
  "portableConfigPage.preview.resetGovernance",
  "portableConfigPage.preview.zeroCredit",
  "portableConfigPage.preview.noReveal",
  "portableConfigPage.import.confirmation",
  "portableConfigPage.restart.nextStep",
  "portableConfigPage.errors.semanticUnsupported",
];

test("Portable Config is a Governance route and does not restore retired system paths", async () => {
  const routeSource = await source("src/router/index.ts");
  const item = navItems.find((candidate) => candidate.path === "/portable-config");

  assert.ok(item);
  assert.equal(item.navKey, "portableConfig");
  assert.equal(item.section, "governance");
  assert.match(routeSource, /path:\s*"portable-config"[\s\S]*name:\s*"PortableConfig"/);
  assert.match(routeSource, /titleKey:\s*"portableConfigPage\.title"/);
  assert.match(routeSource, /navGroup:\s*"governance"/);
  assert.equal(routeSource.includes("system/portable"), false);
  assert.equal(navItems.some((candidate) => candidate.path === "/system/portable"), false);
});

test("Portable Config page wires the fixed safe workflow and lifecycle cleanup", async () => {
  const page = await source("src/pages/portable-config/PortableConfigPage.vue");

  for (const marker of [
    "usePortableConfigStore",
    "store.setFile",
    "store.inspectFile",
    "store.previewImport",
    "store.applyImport",
    "savePortableConfigPackage",
    "onBeforeRouteLeave",
    "onBeforeUnmount",
    "store.resetForAuthChange",
    "UNTRUSTED_METADATA",
    "portableConfigPage.preview.willImportLabel",
    "portableConfigPage.preview.skippedExistingLabel",
    "portableConfigPage.preview.skippedExpiredLabel",
    "portableConfigPage.preview.detailsTitle",
    "portableConfigPage.preview.detailsDescription",
    "portableConfigPage.preview.downstreamKeysTitle",
    "portableConfigPage.preview.resetGovernance",
    "portableConfigPage.preview.zeroCredit",
    "portableConfigPage.preview.noReveal",
  ]) {
    assert.match(page, new RegExp(marker.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")), marker);
  }

  assert.match(page, /:disabled="!store\.canApply"/);
  assert.match(page, /@update:model-value="handleApplyAcknowledgement"/);
  assert.match(page, /store\.setApplyAcknowledged\(value === true\)/);
  assert.match(page, /store\.restartRequired/);
  assert.match(page, /restart\.noAction/);
  assert.match(page, /sm:|lg:/);
});

test("Portable Config page keeps sensitive package material out of rendered UI and browser persistence", async () => {
  const page = await source("src/pages/portable-config/PortableConfigPage.vue");

  assert.doesNotMatch(page, /localStorage|sessionStorage|indexedDB|indexedDB/i);
  assert.doesNotMatch(page, /v-html|DOMParser|console\./);
  assert.doesNotMatch(page, /store\.preview\.(manifest_id|package_digest|plan_fingerprint)/);
  assert.doesNotMatch(page, /store\.inspection\.digest/);
  assert.doesNotMatch(page, /type=["']text["']/);
  assert.doesNotMatch(page, /restart\s*\(|shutdown\s*\(/i);
  assert.match(page, /type="password"/);
});

test("Portable Config page has complete operator copy in both locales", async () => {
  for (const locale of ["en", "zh"]) {
    const messagesForLocale = await messages(locale);
    for (const key of REQUIRED_COPY) {
      const value = getPath(messagesForLocale, key);
      assert.equal(typeof value, "string", `${locale}.${key} exists`);
      assert.notEqual(value.trim(), "", `${locale}.${key} is not empty`);
    }
    for (const key of [
      "portableConfigPage.steps.inspect",
      "portableConfigPage.steps.preview",
      "portableConfigPage.steps.apply",
      "portableConfigPage.steps.restart",
      "portableConfigPage.compatibility.PRESERVED",
      "portableConfigPage.compatibility.MAPPED",
      "portableConfigPage.compatibility.RESET_WITH_WARNING",
      "portableConfigPage.compatibility.BLOCKED",
      "sidebar.portableConfig",
    ]) {
      assert.equal(typeof getPath(messagesForLocale, key), "string", `${locale}.${key} exists`);
    }
  }
});
