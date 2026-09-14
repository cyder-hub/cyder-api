import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import { navItems } from "../src/router/nav-items.ts";

const ROOT = new URL("../", import.meta.url);

async function source(path) {
  return readFile(new URL(path, ROOT), "utf8");
}

async function messages(locale) {
  return JSON.parse(await source(`src/i18n/locales/${locale}/messages.json`));
}

function getPath(value, path) {
  return path.split(".").reduce((current, key) => current?.[key], value);
}

const REQUIRED_COPY = [
  "portableConfigPage.notBackup",
  "portableConfigPage.inspect.warningDescription",
  "portableConfigPage.preview.dependencies",
  "portableConfigPage.preview.resetGovernance",
  "portableConfigPage.preview.zeroCredit",
  "portableConfigPage.preview.noReveal",
  "portableConfigPage.import.confirmation",
  "portableConfigPage.restart.nextStep",
  "portableConfigPage.errors.unsupportedVersion",
  "portableConfigPage.errors.semanticUnsupported",
];

test("Portable Config redirects to independent Settings and does not restore retired system paths", async () => {
  const routeSource = await source("src/router/index.ts");
  const item = navItems.find((candidate) => candidate.path === "/portable-config");

  assert.equal(item, undefined);
  assert.match(routeSource, /path:\s*"portable-config"[\s\S]*name:\s*"PortableConfig"/);
  assert.match(routeSource, /name:\s*"PortableConfig"[\s\S]*redirect:\s*\{ name:\s*"Settings"/);
  assert.equal(routeSource.includes("system/portable"), false);
  assert.equal(navItems.some((candidate) => candidate.path === "/system/portable"), false);
});

test("the mounted Settings section wires status, explicit confirmation, and lifecycle cleanup", async () => {
  const page = await source("src/pages/settings/components/PortableConfigSettingsSection.vue");
  const settings = await source("src/pages/settings/SettingsPage.vue");

  assert.match(settings, /<PortableConfigSettingsSection\s*\/>/);
  for (const marker of [
    "usePortableConfigStore",
    "store.setFile",
    "store.inspectFile",
    "store.previewImport",
    "store.applyImport",
    "store.loadStatus",
    "savePortableConfigPackage",
    "onMounted",
    "onBeforeUnmount",
    "store.resetForAuthChange",
    "PORTABLE_CONFIG_ERROR_CODES.UNSUPPORTED_VERSION",
    "data-testid=\"portable-config-settings\"",
    "data-testid=\"portable-restart-required\"",
    "portableConfigPage.inspect.warningDescription",
    "store.preview.key_plan.will_import",
    "store.preview.key_plan.skipped_existing",
    "store.preview.key_plan.skipped_expired",
    "portableConfigPage.preview.detailsTitle",
    "portableConfigPage.preview.resetGovernance",
    "portableConfigPage.preview.zeroCredit",
    "portableConfigPage.preview.noReveal",
  ]) {
    assert.match(page, new RegExp(marker.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")), marker);
  }

  for (const module of [
    "PROVIDER_CONNECTIVITY",
    "PHYSICAL_MODEL",
    "LOGICAL_MODEL",
    "REQUEST_PATCH",
    "COST_CONFIGURATION",
    "DOWNSTREAM_API_KEY",
  ]) {
    assert.match(page, new RegExp(`key: "${module}"`));
  }
  assert.match(page, /:disabled="!store\.canApply"/);
  assert.match(page, /id="portable-config-import-passphrase"[\s\S]{0,200}:disabled="store\.isBusy"/);
  assert.match(page, /id="portable-config-import-confirm"[\s\S]{0,200}:disabled="store\.isBusy"/);
  assert.match(page, /@update:model-value="onAcknowledgement"/);
  assert.match(page, /store\.setApplyAcknowledged\(value === true\)/);
  assert.doesNotMatch(page, /store\.setApplyAcknowledged\(true\)/);
  assert.match(page, /Apply confirmation deliberately remains false/);
  assert.match(page, /viewSequence/);
  assert.match(page, /sequence !== viewSequence/);
  assert.match(page, /sm:|lg:/);
});

test("the mounted Settings section keeps package secrets and plan identities out of rendered UI", async () => {
  const page = await source("src/pages/settings/components/PortableConfigSettingsSection.vue");

  assert.doesNotMatch(page, /localStorage|sessionStorage|indexedDB/i);
  assert.doesNotMatch(page, /v-html|DOMParser|console\./);
  assert.doesNotMatch(page, /store\.preview\.(manifest_id|package_digest|plan_fingerprint)/);
  assert.doesNotMatch(page, /store\.inspection\.digest/);
  assert.doesNotMatch(page, /restart\s*\(|shutdown\s*\(/i);
  assert.match(page, /type="password"/);
});

test("retired unmounted page is removed and living frontend/OpenAPI contracts are V2-only", async () => {
  await assert.rejects(source("src/pages/portable-config/PortableConfigPage.vue"), /ENOENT/);
  const types = await source("src/services/types/portableConfig.ts");
  const openapi = await source("../docs/openapi/manager-portable-config.openapi.yaml");

  assert.doesNotMatch(types, /source_selections|model_bindings|promotions/);
  assert.match(openapi, /resource_schema_version:\s*\{ type: integer, const: 2 \}/);
  assert.match(openapi, /resource_schema:\s*\{ type: integer, const: 2 \}/);
  assert.doesNotMatch(openapi, /Resource V1\/V2|enum:\s*\[1, 2\]|source_selections|model_bindings|promotions/);
});

test("Portable Config has complete operator copy in both locales", async () => {
  for (const locale of ["en", "zh"]) {
    const messagesForLocale = await messages(locale);
    for (const key of REQUIRED_COPY) {
      const value = getPath(messagesForLocale, key);
      assert.equal(typeof value, "string", `${locale}.${key} exists`);
      assert.notEqual(value.trim(), "", `${locale}.${key} is not empty`);
    }
    assert.match(getPath(messagesForLocale, "portableConfigPage.errors.unsupportedVersion"), /Resource V2/);
    for (const key of [
      "portableConfigPage.compatibility.PRESERVED",
      "portableConfigPage.compatibility.MAPPED",
      "portableConfigPage.compatibility.RESET_WITH_WARNING",
      "portableConfigPage.compatibility.BLOCKED",
    ]) {
      assert.equal(typeof getPath(messagesForLocale, key), "string", `${locale}.${key} exists`);
    }
  }
});
