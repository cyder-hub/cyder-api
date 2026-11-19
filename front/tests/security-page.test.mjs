import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  effectiveUserTotpState,
  reconcileUserTotpStatus,
} from "../src/pages/security/totpStatus.ts";

const ROOT = new URL("../", import.meta.url);

const source = (path) => readFile(new URL(path, ROOT), "utf8");

test("TOTP proof stays in the one-time reauth body and avoids auth replay", async () => {
  const auth = await source("src/services/auth.ts");
  assert.match(auth, /scope: "totp_manage", method: "totp", totp_code: currentTotpCode/);
  assert.match(auth, /\/api\/auth\/totp\/disable", \{ approval_ticket \}, noAuthRetry/);
  assert.doesNotMatch(auth, /X-Cyder-TOTP-Code|sensitiveTotpRequestConfig/);
});

test("auth service wires lifecycle endpoints and protects only current-code requests", async () => {
  const auth = await source("src/services/auth.ts");

  for (const endpoint of [
    "totp/enroll/start",
    "totp/enroll/confirm",
    "totp/replace/start",
    "totp/replace/confirm",
    "totp/disable",
  ]) {
    assert.match(auth, new RegExp(endpoint.replaceAll("/", "\\/")));
  }
  assert.match(auth, /scope: "change_password"[\s\S]*\/api\/me\/password/);
  assert.match(auth, /scope: "logout_all"[\s\S]*\/api\/auth\/logout_all/);
  assert.match(auth, /scope: "totp_manage"[\s\S]*approval_ticket/);
});

test("Security page exposes disabled, enabled, and unavailable actions in one operator section", async () => {
  const page = await source("src/pages/security/SecurityPage.vue");

  assert.match(page, /id="security"/);
  assert.doesNotMatch(page, /<PageHeader/);
  assert.match(page, /totpState === 'disabled'/);
  assert.match(page, /totpState === 'enabled'/);
  assert.match(page, /totpState === 'unavailable'/);
  assert.match(page, /openSetup\('enroll'\)/);
  assert.match(page, /openSetup\('replace'\)/);
  assert.match(page, /disableOpen = true/);
  assert.match(page, /:disabled="totpState === 'unavailable'"/);
  assert.match(page, /ChangePasswordDialog/);
  assert.doesNotMatch(page, /components\/manager/);
  assert.match(page, /LogoutAllDialog/);
});

test("Security page reconciles loaded status with refreshed cross-tab auth state", () => {
  const staleDisabled = { enabled: false };
  const staleEnabled = { enabled: true, enabled_at: 1_800_000_000 };

  assert.equal(
    effectiveUserTotpState("enabled", staleDisabled),
    "enabled",
  );
  assert.deepEqual(
    reconcileUserTotpStatus("enabled", staleDisabled),
    { enabled: true },
  );
  assert.deepEqual(
    reconcileUserTotpStatus("disabled", staleEnabled),
    { enabled: false },
  );
  assert.equal(
    reconcileUserTotpStatus("enabled", staleEnabled),
    staleEnabled,
  );
});

test("setup dialog renders a raw QR matrix without HTML injection and clears ephemeral material", async () => {
  const dialog = await source(
    "src/pages/security/components/TotpSetupDialog.vue",
  );
  const matrix = await source(
    "src/pages/security/components/TotpQrMatrix.vue",
  );

  assert.match(
    dialog,
    /encodeQR\(uri, "raw", \{[\s\S]*ecc: "medium",[\s\S]*border: 4/,
  );
  assert.doesNotMatch(dialog, /qr\/decode|qr\/dom|decodeQR|DOMParser|v-html/);
  assert.doesNotMatch(matrix, /v-html|DOMParser/);
  assert.match(matrix, /shape-rendering="crispEdges"/);
  const state = await source("src/pages/security/selfTotpSetupState.ts");
  assert.match(state, /manualSecret\.value = ""/);
  assert.match(state, /otpauthUri\.value = ""/);
  assert.match(state, /qrMatrix\.value = \[\]/);
  assert.match(state, /recoveryCodes\.value = \[\]/);
  assert.match(state, /onAccountScopeChange/);
  assert.match(state, /watchCredentialDialogVerification/);
  assert.match(dialog, /onBeforeRouteLeave\(\(\) => reset\(\)\)/);
  assert.match(dialog, /onBeforeUnmount\([\s\S]*disposeSetup\(\)/);
  assert.match(dialog, /<DialogContent/);
  assert.match(dialog, /@interact-outside\.prevent/);
  assert.match(dialog, /min-h-0 overflow-y-auto/);
});

test("recovery plaintext requires saved confirmation and download URLs are promptly revoked", async () => {
  const dialog = await source(
    "src/pages/security/components/TotpSetupDialog.vue",
  );

  assert.match(dialog, /<Checkbox v-model="recoveryCodesSaved"/);
  assert.match(dialog, /:disabled="!recoveryCodesSaved"/);
  assert.match(
    dialog,
    /stage\.value === "recovery_codes" && !recoveryCodesSaved\.value/,
  );
  assert.match(dialog, /new Blob\(/);
  assert.match(dialog, /URL\.createObjectURL/);
  assert.match(dialog, /URL\.revokeObjectURL/);
  assert.match(dialog, /setTimeout\(revokeDownloadUrl, 0\)/);
  assert.doesNotMatch(
    dialog,
    /localStorage|sessionStorage|console\.|v-html/,
  );
});

test("lost-device recovery shows new codes before navigation and requires saved confirmation", async () => {
  const form = await source("src/pages/login/components/LoginForm.vue");
  const state = await source(
    "src/pages/login/composables/useLoginForm.ts",
  );

  assert.match(state, /stage\.value = "recovery_codes"/);
  assert.match(state, /recoveryCodes\.value = \[\.\.\.result\.recovery_codes\]/);
  assert.match(state, /if \(!recoveryCodesSaved\.value\) return/);
  assert.match(form, /v-for="code in recoveryCodes"/);
  assert.match(form, /<Checkbox v-model="recoveryCodesSavedModel"/);
  assert.match(
    form,
    /stage === 'recovery_codes' && !recoveryCodesSaved/,
  );
  assert.match(form, /copyRecoveryCodes/);
  assert.match(form, /downloadRecoveryCodes/);
  assert.match(form, /URL\.revokeObjectURL/);
  assert.doesNotMatch(form, /localStorage|sessionStorage|console\./);
});

test("password and all-session dialogs collect TOTP only when enabled and fail closed when unavailable", async () => {
  const password = await source(
    "src/components/account/ChangePasswordDialog.vue",
  );
  const logoutAll = await source(
    "src/pages/security/components/LogoutAllDialog.vue",
  );

  for (const dialog of [password, logoutAll]) {
    assert.match(dialog, /totpState === "unavailable"|totpState === 'unavailable'|effectiveTotpState === "unavailable"|effectiveTotpState === 'unavailable'/);
    assert.match(dialog, /totpState === "enabled"|totpState === 'enabled'|effectiveTotpState === "enabled"|effectiveTotpState === 'enabled'/);
    assert.match(dialog, /totpCode\.value = ""/);
    assert.doesNotMatch(dialog, /localStorage|sessionStorage|console\./);
  }
  assert.match(
    password,
    /effectiveTotpState\.value === "enabled" \? totpCode\.value : undefined/,
  );
  assert.match(
    logoutAll,
    /props\.totpState === "enabled" \? totpCode\.value : undefined/,
  );
});

test("the six authenticator digits expose the first visible field for whole-code autofill", async () => {
  const field = await source("src/pages/login/components/TotpField.vue");
  for (const attr of [':for="inputId"', 'v-for="index in 6"', ":name=\"index === 1 ? 'totp' : undefined\"", ":autocomplete=\"index === 1 ? 'one-time-code' : 'off'\"", 'maxlength="6"']) {
    assert.ok(field.includes(attr), attr);
  }
});
