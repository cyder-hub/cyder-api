import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { createPinia, setActivePinia } from "pinia";
import { useAuthStore } from "../src/store/authStore.ts";
import {
  approvalRequestConfig,
  registerManagerReauthPresenter,
  runWithManagerReauth,
  runWithSecretGovernanceReauth,
} from "../src/services/managerReauth.ts";

const ROOT = new URL("../", import.meta.url);
const source = (path) => readFile(new URL(path, ROOT), "utf8");

function functionSource(contents, name) {
  const start = contents.indexOf(`export function ${name}`);
  assert.notEqual(start, -1, `${name} must exist`);
  const next = contents.indexOf("\nexport function ", start + 1);
  return contents.slice(start, next === -1 ? contents.length : next);
}

test("User Key and Provider business services carry no password or TOTP proof", async () => {
  const [users, providers] = await Promise.all([
    source("src/services/users.ts"),
    source("src/services/providers.ts"),
  ]);

  for (const name of [
    "issueUserKey",
    "rotateUserKey",
    "setUserKeySecret",
    "revealUserKey",
    "revokeUserKey",
  ]) {
    const body = users.slice(users.indexOf(`export const ${name}`), users.indexOf(";", users.indexOf(`export const ${name}`)) + 1);
    assert.doesNotMatch(body, /totp|password|sensitiveTotpRequestConfig/i);
  }

  const reveal = functionSource(providers, "revealProviderCredential");
  assert.doesNotMatch(reveal, /totp|password|sensitiveTotpRequestConfig/i);
  assert.doesNotMatch(
    `${users}\n${providers}`,
    /X-Cyder-TOTP-Code|totp_code|[?&]totp/i,
  );
});

test("active Provider and User key commands carry a scoped one-use approval", async () => {
  const [provider, providers, users] = await Promise.all([
    source("src/pages/provider-edit/components/ProviderCredentialList.vue"),
    source("src/services/providers.ts"),
    source("src/services/users.ts"),
  ]);

  assert.match(
    provider,
    /runWithSecretGovernanceReauth\(\(ticket\) =>[\s\S]*?revealProviderCredential\([\s\S]*?ticket/,
  );
  assert.match(providers, /revealProviderCredential\([\s\S]*approvalRequestConfig\(approvalTicket\)/);
  for (const name of ["issueUserKey", "updateUserKey", "rotateUserKey", "setUserKeySecret", "revealUserKey", "revokeUserKey"]) {
    const body = users.slice(users.indexOf(`export const ${name}`), users.indexOf(";", users.indexOf(`export const ${name}`)) + 1);
    assert.match(body, /approvalRequestConfig\(ticket\)/);
  }

  for (const mutation of [
    "createProviderCredential",
    "updateProviderCredential",
    "deleteProviderCredential",
  ]) {
    const call = provider.match(
      new RegExp(`${mutation}\\([\\s\\S]*?\\n\\s*\\)`),
    )?.[0];
    assert.ok(call, `${mutation} call must remain present`);
    assert.doesNotMatch(call, /runWithSecretGovernanceReauth|totp/i);
  }
});

test("the action gate consumes each ticket once and never replays a command", async () => {
  setActivePinia(createPinia());
  const store = useAuthStore();
  store.setAuthenticated("test-access", { user_id: 1, username: "admin", nickname: "Admin", role: "admin", is_enabled: true });
  const expires = Math.ceil(Date.now() / 1000) + 60;
  store.setReauth({ scope: "secret_governance", method: "password", approval_ticket: "first", verified_until: expires });
  let calls = 0;
  const first = await runWithSecretGovernanceReauth(async (ticket) => {
    calls += 1;
    return approvalRequestConfig(ticket);
  });
  assert.equal(first.headers["X-Cyder-Approval"], "first");
  assert.equal(first._skipAuthRetry, true);
  assert.equal(store.reauth, null);
  const unregister = registerManagerReauthPresenter(async () => {
    store.setReauth({ scope: "secret_governance", method: "password", approval_ticket: "second", verified_until: expires });
    return true;
  });
  const failure = new Error("response lost");
  try {
    await assert.rejects(runWithSecretGovernanceReauth(async (ticket) => {
      calls += 1;
      assert.equal(ticket, "second");
      throw failure;
    }), (error) => error === failure);
    assert.equal(calls, 2);
    assert.equal(store.reauth, null);
  } finally {
    unregister();
  }
});

test("create and reset require separate one-use approvals and do not retry a lost response", async () => {
  setActivePinia(createPinia());
  const store = useAuthStore();
  store.setAuthenticated("test-access", { user_id: 1, username: "admin", nickname: "Admin", role: "admin", is_enabled: true });
  const scopes = [];
  const unregister = registerManagerReauthPresenter(async (scope) => {
    scopes.push(scope);
    store.setReauth({ scope, method: "password", approval_ticket: `ticket-${scopes.length}`, verified_until: Math.ceil(Date.now() / 1000) + 60 });
    return true;
  });
  try {
    let dispatches = 0;
    const lost = new Error("response lost");
    await assert.rejects(runWithManagerReauth("user_create", async (ticket) => { dispatches++; assert.equal(ticket, "ticket-1"); throw lost; }), (error) => error === lost);
    assert.equal(dispatches, 1);
    assert.equal(store.reauth, null);
    const resetTicket = await runWithManagerReauth("user_password_reset", async (ticket) => ticket);
    assert.equal(resetTicket, "ticket-2");
    assert.deepEqual(scopes, ["user_create", "user_password_reset"]);
    assert.equal(store.reauth, null);
  } finally { unregister(); }
});

test("the global dialog stays above business modals, enforces state-selected credentials, and clears every exit", async () => {
  const [dialog, dialogContent, layout, auth] = await Promise.all([
    source("src/components/manager/ManagerReauthDialog.vue"),
    source("src/components/ui/dialog/DialogContent.vue"),
    source("src/layouts/DefaultLayout.vue"),
    source("src/services/auth.ts"),
  ]);

  assert.match(layout, /<ManagerReauthDialog/);
  assert.match(dialogContent, /overlayClass\?: HTMLAttributes\["class"\]/);
  assert.match(dialogContent, /DialogLayer/);
  assert.match(dialogContent, /dialogLayerClasses\[props\.layer\]\.content/);
  assert.match(dialogContent, /data-modal-layer/);
  assert.match(dialog, /layer="system"/);
  assert.match(dialog, /registerManagerReauthPresenter\(present\)/);
  assert.match(dialog, /const route = useRoute\(\)/);
  assert.match(
    dialog,
    /\(\) => route\.fullPath,[\s\S]*if \(resolvePrompt\) finish\(false\)/,
  );
  assert.match(
    dialog,
    /authStore\.totpState === "enabled"[\s\S]*method: "totp"[\s\S]*method: "password"/,
  );
  assert.match(dialog, /authStore\.totpState !== "unavailable"/);
  assert.match(dialog, /password\.value = ""/);
  assert.match(dialog, /totpCode\.value = ""/);
  assert.match(dialog, /authStore\.setReauth\(reauth\)/);
  assert.match(dialog, /code === 1410/);
  assert.doesNotMatch(dialog, /announceAuthorizationChanged|recoverAccess\(/);
  assert.match(auth, /auth\/reauth/);
  assert.match(auth, /auth\/reauth[\s\S]*noAuthRetry/);
  assert.doesNotMatch(
    `${dialog}\n${layout}`,
    /localStorage|sessionStorage|console\./,
  );
});

test("nested and system modal layers stay above the base Drawer", async () => {
  const [layers, drawer, detail] = await Promise.all([
    source("src/components/ui/dialog/layers.ts"),
    source("src/components/ui/drawer/DrawerContent.vue"),
    source("src/pages/user/UserDetailPage.vue"),
  ]);

  assert.match(layers, /base:[\s\S]*overlay: "z-50"[\s\S]*content: "z-\[51\]"/);
  assert.match(layers, /nested:[\s\S]*overlay: "z-\[60\]"[\s\S]*content: "z-\[61\]"/);
  assert.match(layers, /system:[\s\S]*overlay: "z-\[200\]"[\s\S]*content: "z-\[201\]"/);
  assert.match(drawer, /dialogLayerClasses\[props\.layer\]\.overlay/);
  assert.match(drawer, /dialogLayerClasses\[props\.layer\]\.content/);
  assert.match(detail, /<DialogContent layer="nested"/);
});

test("popup primitives use a layer above Dialog and Drawer content", async () => {
  const [layers, select, popover, dropdown, subDropdown, content] = await Promise.all([
    source("src/components/ui/dialog/layers.ts"),
    source("src/components/ui/select/SelectContent.vue"),
    source("src/components/ui/popover/PopoverContent.vue"),
    source("src/components/ui/dropdown-menu/DropdownMenuContent.vue"),
    source("src/components/ui/dropdown-menu/DropdownMenuSubContent.vue"),
    source("src/components/ui/dialog/DialogContent.vue"),
  ]);

  assert.match(layers, /dialogPopupLayerClass = "z-\[70\]"/);
  for (const primitive of [select, popover, dropdown, subDropdown]) {
    assert.match(primitive, /dialogPopupLayerClass/);
  }
  assert.match(content, /hasOpenPopupLayer\(document\)/);
});

test("high-risk auth commands use scoped one-time approval tickets", async () => {
  const [auth, passwordDialog, logoutAllDialog] = await Promise.all([
    source("src/services/auth.ts"),
    source("src/components/account/ChangePasswordDialog.vue"),
    source("src/pages/security/components/LogoutAllDialog.vue"),
  ]);

  assert.match(auth, /scope: "change_password"[\s\S]*\/api\/me\/password/);
  assert.match(auth, /scope: "logout_all"[\s\S]*\/api\/auth\/logout_all", \{ approval_ticket \}, noAuthRetry/);
  assert.doesNotMatch(auth, /X-Cyder-TOTP-Code|sensitiveTotpRequestConfig/);
  assert.match(passwordDialog, /effectiveTotpState\.value === "enabled"/);
  assert.match(logoutAllDialog, /<PasswordField/);
  assert.match(logoutAllDialog, /totpState === "disabled" && currentPassword\.value\.length === 0/);
  assert.match(logoutAllDialog, /totpState === "enabled"/);
  assert.match(logoutAllDialog, /currentPassword\.value = ""/);
  assert.match(logoutAllDialog, /totpCode\.value = ""/);
});
