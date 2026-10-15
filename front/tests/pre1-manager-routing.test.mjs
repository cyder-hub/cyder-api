import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { mayEnterAdminRoute } from "../src/router/auth-state.ts";
import { managementPageOperations, mayEnterManagementRoute, mayPerformUserOperation, permittedManagementItems } from "../src/router/management-permissions.ts";
import { navItems } from "../src/router/nav-items.ts";
import { RouteName } from "../src/router/route-names.ts";
import { acceptAccountSubject, clearAccountSubject } from "../src/services/accountScope.ts";
import { createProtectedManagerRequestGate, ManagerAuthorizationRequiredError } from "../src/services/httpAuthRefresh.ts";
import { createGroupMemberPicker } from "../src/pages/user-group/memberPickerState.ts";
import { createGroupMembershipState } from "../src/pages/user-group/membershipState.ts";

const subject = (role, user_id = 42) => ({ role, user_id, username: `account_${user_id}`, nickname: "Fixture", is_enabled: true });
const deferred = () => { let resolve; const promise = new Promise((r) => { resolve = r; }); return { promise, resolve }; };
const self = ["SELF_ACCOUNT", "SELF_KEYS", "SELF_PASSWORD", "SELF_TOTP"];
const management = ["PROVIDER_MANAGEMENT", "MODEL_MANAGEMENT", "REQUEST_PATCH_MANAGEMENT", "PRICING_MANAGEMENT", "GROUP_MANAGEMENT", "OPERATIONS_READ", "OPERATIONS_EVENT_MANAGE", "DIAGNOSTICS_EXECUTE", "DIAGNOSTICS_SETTINGS_READ", "SECRET_REVEAL", "OPERATION_AUDIT_READ"];
const admin = ["USER_MANAGEMENT", "USER_ROLE_CHANGE", "USER_TOTP_CLEAR", "WALLET_MANAGEMENT", "KEY_POLICY_MANAGEMENT", "DIAGNOSTICS_SETTINGS_WRITE", "SYSTEM_GOVERNANCE"];

test("all 23 fixed operation permissions preserve administrator and ordinary User boundaries", () => {
  const operations = [...self, ...management, ...admin, "UNCLASSIFIED"];
  assert.equal(operations.length, 23);
  for (const role of ["admin", "manager", "user"]) {
    for (const op of operations) {
      const expected = self.includes(op) || (role !== "user" && management.includes(op)) || (role === "admin" && admin.includes(op));
      assert.equal(mayPerformUserOperation(subject(role), op), expected, `${role}/${op}`);
      assert.equal(mayPerformUserOperation({ ...subject(role), is_enabled: false }, op), false);
      assert.equal(mayPerformUserOperation(null, op), false);
    }
  }
  assert.equal(mayEnterAdminRoute(subject("manager"), true), false);
  assert.equal(mayPerformUserOperation(subject("invented"), "SELF_TOTP"), false);
});

test("every registered management destination has a fixed permission; unknown routes stay closed", async () => {
  const source = await readFile(new URL("../src/router/index.ts", import.meta.url), "utf8");
  const section = source.slice(source.indexOf('path: "/admin"'), source.indexOf('path: "/login"'));
  const names = new Set([...section.matchAll(/name: RouteName\.(\w+)/g)].map((m) => RouteName[m[1]]));
  assert.equal(names.size, 28);
  assert.deepEqual([...names].sort(), Object.keys(managementPageOperations).sort());
  for (const name of names) {
    assert.equal(mayEnterManagementRoute(subject("admin"), true, name), true);
    assert.equal(mayEnterManagementRoute(subject("user"), true, name), false);
    assert.equal(mayEnterManagementRoute(subject("manager"), true, name), ![RouteName.User, RouteName.UserDetail, RouteName.PortableConfig, RouteName.Security, RouteName.OperationsSettings].includes(name));
  }
  for (const name of [undefined, "Unregistered", "toString", Symbol("route")]) assert.equal(mayEnterManagementRoute(subject("admin"), true, name), false);
  assert.equal(mayEnterManagementRoute(subject("user"), false, RouteName.Account), true);
});

test("manager navigation includes its groups and excludes account management, wallet and Keys", () => {
  const names = permittedManagementItems(navItems, subject("manager")).map((x) => x.name);
  assert.deepEqual(names, [RouteName.Dashboard, RouteName.OperationAudit, RouteName.OperationsEvents, RouteName.Record, RouteName.UsageStatistics, RouteName.Provider, RouteName.UserGroups, RouteName.RateCard]);
  assert.equal(permittedManagementItems(navItems, subject("admin")).length, 9);
  assert.deepEqual(permittedManagementItems(navItems, subject("user")), []);
  assert.deepEqual(permittedManagementItems(navItems, null), []);
});

test("the actual request gate rejects manager User and Key dispatch while allowing narrow membership operations", async () => {
  clearAccountSubject();
  acceptAccountSubject(subject("manager"));
  const gate = createProtectedManagerRequestGate({ getAccessToken: () => "synthetic", getLifecycle: () => "authenticated", getRole: () => "manager", getEnabled: () => true, restoreSession: async () => true });
  for (const url of ["/api/admin/user", "/api/admin/user?limit=25", "/api/admin/user/42", "/api/admin/user/defaults", "/api/admin/user/42/keys", "/api/admin/user/42/wallet", "/api/admin/user/42/plan", "/api/admin/user/42/role", "/api/admin/user-key-policy"]) {
    await assert.rejects(gate({ url }), ManagerAuthorizationRequiredError);
  }
  for (const [url, method] of [["/api/admin/user-groups/users?limit=25", "get"], ["/api/admin/user/42/groups", "get"], ["/api/admin/user/42/groups", "put"], ["/api/admin/provider", "post"]]) {
    const request = await gate({ url, method });
    assert.equal(request.headers.Authorization, "Bearer synthetic");
  }
  await assert.rejects(gate({ url: "/api/admin/user/42/groups", method: "delete" }), ManagerAuthorizationRequiredError);
  clearAccountSubject();
});

test("the paged member selector includes self and all roles using only the narrow DTO", async () => {
  clearAccountSubject(); acceptAccountSubject(subject("manager"));
  const items = [subject("manager"), subject("admin", 1), subject("user", 43)].map((x) => ({ ...x, group_ids: [] }));
  const calls = [];
  const picker = createGroupMemberPicker(async (limit, offset) => { calls.push([limit, offset]); return { items, total: 30 }; });
  await picker.load();
  picker.select("42"); assert.equal(picker.selected.value.role, "manager");
  picker.select("43"); assert.equal(picker.selected.value.role, "user");
  picker.select("1"); assert.equal(picker.selected.value.role, "admin");
  picker.select("999"); assert.equal(picker.selected.value, null);
  await picker.load(2);
  assert.deepEqual(calls, [[25, 0], [25, 25]]);
  assert.equal(picker.selected.value, null);
  picker.dispose(); clearAccountSubject();
});

test("role changes abort pending member reads and discard late results", async () => {
  clearAccountSubject(); acceptAccountSubject(subject("manager"));
  const pending = deferred(); let signal;
  const picker = createGroupMemberPicker(async (_limit, _offset, current) => { signal = current; return pending.promise; });
  const loading = picker.load();
  acceptAccountSubject(subject("user"));
  assert.equal(signal.aborted, true);
  pending.resolve({ items: [{ ...subject("admin"), group_ids: [] }], total: 1 });
  await loading;
  assert.deepEqual(picker.items.value, []); assert.equal(picker.selected.value, null);
  picker.dispose(); clearAccountSubject();
});

function membershipHarness(overrides = {}) {
  clearAccountSubject(); acceptAccountSubject(subject("manager"));
  let target = 42; const writes = []; const notices = [];
  const state = createGroupMembershipState(() => target, {
    membership: async (id) => ({ user_id: id, group_ids: [1] }),
    groups: async () => [],
    patch: async (...args) => { writes.push(args); return { user_id: args[0], group_ids: args[1] }; },
    confirm: async () => true, notify: (x) => notices.push(x), ...overrides,
  });
  return { state, writes, notices, target: (id) => { target = id; state.reset(); }, dispose: () => { state.dispose(); clearAccountSubject(); } };
}

test("membership commands freeze the owner and actual group additions/removals without changing its role", async () => {
  const h = membershipHarness();
  await h.state.load(); h.state.selected.value = [2, 3]; await h.state.save();
  assert.deepEqual(h.writes, [[42, [2, 3], [1]]]);
  assert.deepEqual(h.notices, ["saved"]);
  assert.deepEqual(Object.keys(h.state.membership.value).sort(), ["group_ids", "user_id"]);
  h.dispose();
});

test("switching the target or login account during confirmation never sends the old membership command", async () => {
  for (const change of ["target", "account"]) {
    const confirmation = deferred();
    const h = membershipHarness({ confirm: () => confirmation.promise });
    await h.state.load(); h.state.selected.value = [2];
    const saving = h.state.save();
    if (change === "target") { h.target(43); await h.state.load(); }
    else acceptAccountSubject(subject("manager", 77));
    confirmation.resolve(true); await saving;
    assert.deepEqual(h.writes, []); assert.deepEqual(h.notices, []);
    h.dispose();
  }
});

test("a membership conflict reloads current memberships and requires another confirmation instead of replaying", async () => {
  let writes = 0; let reads = 0; let confirmations = 0;
  const h = membershipHarness({
    membership: async (id) => ({ user_id: id, group_ids: ++reads === 1 ? [1] : [1,4] }),
    confirm: async () => { confirmations += 1; return true; },
    patch: async () => { writes += 1; throw { response: { status: 409 } }; },
  });
  await h.state.load(); h.state.selected.value = [3]; await h.state.save();
  assert.equal(writes, 1); assert.equal(confirmations, 1); assert.equal(reads, 2);
  assert.deepEqual(h.state.membership.value.group_ids, [1,4]); assert.equal(h.state.open.value, false);
  assert.deepEqual(h.notices, ["conflict"]);
  h.dispose();
});

test("account switches erase a pending membership result and notifications", async () => {
  const result = deferred(); let started;
  const h = membershipHarness({ patch: (...args) => { started = args; return result.promise; } });
  await h.state.load(); h.state.selected.value = [2];
  const saving = h.state.save(); await Promise.resolve();
  assert.deepEqual(started, [42, [2], [1]]);
  acceptAccountSubject(subject("manager", 77));
  result.resolve({ user_id: 42, group_ids: [2] }); await saving;
  assert.equal(h.state.membership.value, null); assert.deepEqual(h.notices, []);
  h.dispose();
});

test("membership deltas use the opened set and preserve a concurrent addition", async () => {
  const h=membershipHarness();
  await h.state.load(); h.state.beginEdit();
  h.state.selected.value=[1,2];
  h.state.membership.value={user_id:42,group_ids:[1,3]};
  await h.state.save();
  assert.deepEqual(h.writes,[[42,[2],[]]]);
  h.dispose();
});


test("phase1 two membership editors submit independent deltas and accept the final server set", async () => {
  clearAccountSubject(); acceptAccountSubject(subject("manager"));
  const members = new Set([1]); const writes = [];
  const deps = {
    membership: async id => ({ user_id: id, group_ids: [...members].sort() }), groups: async () => [],
    confirm: async () => true, notify: () => {},
    patch: async (id, add, remove) => {
      writes.push([id, add, remove]);
      for (const value of remove) members.delete(value);
      for (const value of add) members.add(value);
      return { user_id: id, group_ids: [...members].sort() };
    },
  };
  const a = createGroupMembershipState(() => 42, deps), b = createGroupMembershipState(() => 42, deps);
  await Promise.all([a.load(), b.load()]); a.beginEdit(); b.beginEdit();
  a.selected.value = [1, 2]; b.selected.value = [3];
  await a.save(); await b.save();
  assert.deepEqual(writes, [[42, [2], []], [42, [3], [1]]]);
  assert.deepEqual(b.membership.value.group_ids, [2, 3]);
  assert.deepEqual(b.selected.value, [2, 3]);
  b.beginEdit(); b.selected.value = [2, 3, 4]; await b.save();
  assert.deepEqual(writes.at(-1), [42, [4], []]);
  a.dispose(); b.dispose(); clearAccountSubject();
});

test("phase1 failed membership save keeps the opened baseline and pending selection for explicit retry", async () => {
  let fail = true;
  const h = membershipHarness({ patch: async (id, add, remove) => {
    h.writes.push([id, add, remove]);
    if (fail) throw { response: { status: 503 } };
    return { user_id: id, group_ids: [2, 3] };
  } });
  await h.state.load(); h.state.beginEdit(); h.state.selected.value = [2]; await h.state.save();
  assert.equal(h.state.open.value, true);
  assert.deepEqual(h.state.membership.value.group_ids, [1]);
  assert.deepEqual(h.state.selected.value, [2]);
  fail = false; await h.state.save();
  assert.deepEqual(h.writes, [[42, [2], [1]], [42, [2], [1]]]);
  assert.deepEqual(h.state.selected.value, [2, 3]);
  assert.deepEqual(h.notices, ["failed", "saved"]);
  h.dispose();
});
