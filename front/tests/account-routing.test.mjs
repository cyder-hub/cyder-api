import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import { decideAuthRoute, mayEnterAdminRoute } from "../src/router/auth-state.ts";

const root = new URL("../", import.meta.url);
const read = (path) => readFile(new URL(path, root), "utf8");
const admin = { user_id: 1, username: "admin", nickname: "Admin", role: "admin", is_enabled: true };
const user = { user_id: 2, username: "alice", nickname: "Alice", role: "user", is_enabled: true };

test("all authenticated logins enter Account; only enabled admins pass manager routes", () => {
  for (const routeKind of ["login", "bootstrap"]) {
    assert.equal(decideAuthRoute({ bootstrapState: "ready", routeKind, lifecycle: "authenticated" }), "account");
  }
  assert.equal(decideAuthRoute({ bootstrapState: "ready", routeKind: "protected", lifecycle: "unknown" }), "restore");
  assert.equal(mayEnterAdminRoute(admin, true), true);
  assert.equal(mayEnterAdminRoute(user, true), false);
  assert.equal(mayEnterAdminRoute({ ...admin, is_enabled: false }, true), false);
  assert.equal(mayEnterAdminRoute(user, false), true);
});

test("the browser base, menu, and personal page keep ordinary users outside management", async () => {
  const [vite, router, menu, account, login, loginForm] = await Promise.all([
    read("vite.config.ts"),
    read("src/router/index.ts"),
    read("src/components/account/IdentityMenu.vue"),
    read("src/pages/account/AccountPage.vue"),
    read("src/pages/login/LoginPage.vue"),
    read("src/pages/login/components/LoginForm.vue"),
  ]);
  assert.match(vite, /base: '\/app\/'/);
  assert.match(vite, /'\/api':/);
  assert.match(router, /path: "\/account"/);
  assert.match(router, /path: "\/admin"[\s\S]*requiresAdmin: true/);
  assert.match(router, /name: "Forbidden"/);
  assert.match(menu, /auth\.subject\?\.role === 'admin'/);
  assert.match(menu, /name: 'Dashboard'/);
  assert.match(login, /onSuccess: \(\) => router\.replace\(\{ name: "Account" \}\)/);
  assert.match(loginForm, /autocomplete="username"/);
  assert.match(account, /auth\.subject\?\.username/);
  assert.doesNotMatch(account, /\/api\/admin|listUsers|listUserKeys|getUserPlan|getTotpStatus/);
});
