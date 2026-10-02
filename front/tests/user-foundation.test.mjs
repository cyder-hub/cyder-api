import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import {
  USERNAME_PATTERN, USER_PAGE_SIZE, buildUserUpdate,
  exactUsernameMatch, parseOptionalPositiveInteger, userSearchParams, validatedDefaultCurrency,
} from "../src/pages/user/userState.ts";

const read = (path) => readFile(new URL(path, import.meta.url), "utf8");

test("username follows the exact immutable User grammar", () => {
  for (const value of ["a", "user_01", "x".repeat(64)]) assert.equal(USERNAME_PATTERN.test(value), true);
  for (const value of ["", "User", " user", "user ", "u.ser", "界", "x".repeat(65)]) assert.equal(USERNAME_PATTERN.test(value), false);
  assert.deepEqual(buildUserUpdate({ revision: 8, nickname: "Ops", isEnabled: false, rpm: "", concurrency: "5" }), {
    expected_revision: 8, nickname: "Ops", is_enabled: false, rate_limit_rpm: null, max_concurrent_requests: 5,
  });
});

test("blank limits are unlimited while zero and malformed values are rejected", () => {
  assert.equal(parseOptionalPositiveInteger(""), null);
  assert.equal(parseOptionalPositiveInteger("1"), 1);
  for (const value of ["0", "-1", " 1", "1 ", "1.5", "1e3", "2147483648"]) assert.throws(() => parseOptionalPositiveInteger(value));
});

test("search uses server pagination and never converts Key search to a User ID", () => {
  assert.deepEqual(userSearchParams("name", "alice", 2), { name: "alice", limit: USER_PAGE_SIZE, offset: 2 * USER_PAGE_SIZE });
  assert.deepEqual(userSearchParams("prefix", " cyder ", 0), { key_prefix: "cyder", limit: USER_PAGE_SIZE, offset: 0 });
  assert.deepEqual(userSearchParams("last4", "1234", 1), { key_last4: "1234", limit: USER_PAGE_SIZE, offset: USER_PAGE_SIZE });
});

test("server default currency is required and uncertain create recovery matches immutable usernames exactly", () => {
  assert.equal(validatedDefaultCurrency("USD"), "USD");
  assert.equal(validatedDefaultCurrency("CNY"), "CNY");
  for (const value of [null, undefined, "", "EUR", "cny"]) assert.throws(() => validatedDefaultCurrency(value));
  const users = [{ id: 1, username: "alice2" }, { id: 2, username: "alice" }];
  assert.equal(exactUsernameMatch(users, "alice")?.id, 2);
  assert.equal(exactUsernameMatch(users, "ali"), null);
});

test("User credential commands use their own approval scopes, body tickets, CAS and no auth replay", async () => {
  const [service, page, detail, result, types] = await Promise.all([
    read("../src/services/users.ts"), read("../src/pages/user/UserPage.vue"),
    read("../src/pages/user/UserDetailPage.vue"), read("../src/pages/user/OneTimeUserPasswordDialog.vue"),
    read("../src/services/types/users.ts"),
  ]);
  assert.match(service, /runWithManagerReauth\("user_create"[\s\S]*approval_ticket: ticket[\s\S]*noCredentialReplay/);
  assert.match(service, /runWithManagerReauth\("user_password_reset"[\s\S]*expected_credential_revision: expectedCredentialRevision, approval_ticket: ticket[\s\S]*noCredentialReplay/);
  assert.match(service, /runWithManagerReauth\("user_role_change"[\s\S]*\/role[\s\S]*\.\.\.expected, role, approval_ticket: ticket[\s\S]*noCredentialReplay/);
  assert.match(service, /runWithManagerReauth\("user_totp_clear"[\s\S]*\/totp\/clear[\s\S]*\.\.\.expected, approval_ticket: ticket[\s\S]*noCredentialReplay/);
  assert.match(types, /interface ExpectedUserSecurityRevisions[\s\S]*expected_revision: number;[\s\S]*expected_credential_revision: number;/);
  assert.match(types, /interface UserSecurityMutationResult[\s\S]*role: "manager" \| "user";[\s\S]*changed: boolean;/);
  assert.match(service, /getUserDefaults[\s\S]*\/defaults/);
  assert.match(types, /role: "admin" \| "manager" \| "user";[\s\S]*has_password: boolean;[\s\S]*credential_revision: number/);
  assert.match(page, /validatedDefaultCurrency\(\(await getUserDefaults\(\)\)\.default_currency\)/);
  assert.match(page, /createUncertain\.value = true;[\s\S]*await checkCreateOutcome\(\)/);
  assert.match(page, /:disabled="saving \|\| !currency \|\| createUncertain"/);
  assert.match(detail, /resetUserPassword\(target\.id, target\.credential_revision\)/);
  assert.match(detail, /await reloadUser\(\)/);
  assert.match(detail, /v-if="user\.role !== 'admin'"/);
  assert.match(result, /navigator\.clipboard\.writeText\(props\.password\)/);
  assert.match(page, /issuedPassword\.value = null/);
  assert.match(detail, /issuedPassword\.value = null/);
  assert.doesNotMatch(`${page}\n${detail}`, /toastController\.(?:success|error)\([^\n]*password/i);
});

test("current User management surfaces use owner-scoped endpoints and omit Key consumption", async () => {
  const [service, page, detail, keyDialog, router] = await Promise.all([
    read("../src/services/users.ts"), read("../src/pages/user/UserPage.vue"), read("../src/pages/user/UserDetailPage.vue"),
    read("../src/pages/user/UserKeyDialog.vue"), read("../src/router/index.ts"),
  ]);
  assert.match(service, /\$\{keyPath\(userId, keyId\)\}\/revoke/);
  assert.match(service, /runWithSecretGovernanceReauth/);
  assert.match(service, /_skipAuthRetry: true/);
  assert.match(service, /\/keys\/\$\{keyId\}\/owner/);
  assert.match(page, /getUserKeyOwner/);
  assert.match(detail, /newCreditOperationId/);
  assert.match(detail, /onBeforeRouteLeave/);
  assert.match(detail, /getUserPlan/);
  assert.match(detail, /UserKeyDialog/);
  assert.doesNotMatch(detail + keyDialog, /apiKeyConsumption|ApiKeyConsumptionPanel|quota_daily|quota_monthly|KeyRuntimeSnapshot/);
  assert.match(router, /path: "api_key",\s*redirect: \(to\) => \(\{ name: RouteName.User, query: to.query \}\)/);
});
