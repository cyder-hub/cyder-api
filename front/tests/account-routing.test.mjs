import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import { decideAuthRoute, mayEnterAdminRoute } from "../src/router/auth-state.ts";

const root = new URL("../", import.meta.url);
const read = (path) => readFile(new URL(path, root), "utf8");
const admin = { user_id: 1, username: "admin", nickname: "Admin", role: "admin", is_enabled: true };
const user = { user_id: 2, username: "alice", nickname: "Alice", role: "user", is_enabled: true };

test("all authenticated logins enter Account; administrator guards remain exact", () => {
  for (const routeKind of ["login", "bootstrap"]) {
    assert.equal(decideAuthRoute({ bootstrapState: "ready", routeKind, lifecycle: "authenticated" }), "account");
  }
  assert.equal(decideAuthRoute({ bootstrapState: "ready", routeKind: "protected", lifecycle: "unknown" }), "restore");
  assert.equal(mayEnterAdminRoute(admin, true), true);
  assert.equal(mayEnterAdminRoute(user, true), false);
  assert.equal(mayEnterAdminRoute({ ...admin, is_enabled: false }, true), false);
  assert.equal(mayEnterAdminRoute(user, false), true);
});

test("the browser base, menu, shared shell, and personal routes keep ordinary users outside management", async () => {
  const [vite, router, menu, account, login, loginForm, shell, accountLayout, selfService, selfHomeService, app, passwordDialog] = await Promise.all([
    read("vite.config.ts"),
    read("src/router/index.ts"),
    read("src/components/account/IdentityMenu.vue"),
    read("src/pages/account/AccountPage.vue"),
    read("src/pages/login/LoginPage.vue"),
    read("src/pages/login/components/LoginForm.vue"),
    read("src/layouts/ConsoleShell.vue"),
    read("src/layouts/AccountLayout.vue"),
    read("src/services/self.ts"),
    read("src/services/selfHome.ts"),
    read("src/App.vue"),
    read("src/components/account/ChangePasswordDialog.vue"),
  ]);
  assert.match(vite, /base: '\/app\/'/);
  assert.match(vite, /'\/api':/);
  assert.match(router, /path: "\/account"/);
  for (const child of ["statistics", "credit", "records", "models", "keys", "profile"]) {
    assert.match(router, new RegExp(`path: "${child}"`));
  }
  assert.match(router, /path: "credit",\s*redirect: \{ name: RouteName.Account \}/);
  assert.doesNotMatch(router, /SelfCreditPage|RouteName.SelfCredit/);
  assert.match(router, /name: RouteName.AccountProfile/);
  assert.match(router, /path: "\/admin"[\s\S]*requiresManagement: true/);
  assert.match(router, /name: RouteName.User,[\s\S]*?requiresAdmin: true/);
  assert.match(router, /mayEnterManagementRoute\(authStore\.subject, requiresManagement, to\.name\)/);
  assert.match(router, /name: RouteName.Forbidden/);
  assert.match(shell, /mayEnterManagementRoute\(auth\.subject, true, RouteName\.Dashboard\)/);
  assert.match(shell, /name: RouteName.Dashboard/);
  assert.match(menu, /name: RouteName.AccountProfile/);
  assert.match(login, /onSuccess: \(\) => router\.replace\(\{ name: RouteName.Account \}\)/);
  assert.match(loginForm, /autocomplete="username"/);
  assert.match(account, /auth\.subject\?\.username/);
  assert.doesNotMatch(account, /\/api\/admin|listUsers|listUserKeys|getUserPlan|getTotpStatus/);
  assert.doesNotMatch(shell, /app-page-actions/);
  assert.match(shell, /data-console-switch/);
  assert.match(shell, /<Sheet v-model:open="isMobileNavOpen">/);
  assert.match(accountLayout, /<ConsoleShell :items="selfNavItems"/);
  assert.doesNotMatch(shell + accountLayout + selfService, /\/api\/admin|ManagerReauthDialog/);
  assert.match(selfService, /"\.\/selfHome"/);
  assert.match(selfHomeService, /\/api\/me\/overview/);
  assert.match(app, /:key="accountGeneration"/);
  assert.match(app, /accountVerificationState/);
  assert.match(passwordDialog, /onAccountVerificationChange/);
  assert.match(passwordDialog, /if \(state\.pending\) closeForScopeChange\(\)/);
});
