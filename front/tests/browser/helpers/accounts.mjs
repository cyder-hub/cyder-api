export async function nativeAccounts(app, { managerBalanceMicros = 1_000_000 } = {}) {
  const password = "Native independent browser administrator password";
  const admin = app.ok(await app.api("POST", "/api/auth/bootstrap", { password }), "native admin");
  const access = { admin: admin.access_token };
  const actors = { admin: { username: "admin", password, user_id: admin.subject.user_id } };
  const approval = async scope => app.ok(await app.api("POST", "/api/auth/reauth", { scope, method: "password", password }, access.admin), scope).approval_ticket;
  for (const role of ["manager", "user"]) {
    const username = `native${role}`;
    const created = app.ok(await app.api("POST", "/api/admin/user", { username, nickname: username, currency_code: "USD", opening_balance_micros: role === "manager" ? managerBalanceMicros : 1_000_000, approval_ticket: await approval("user_create") }, access.admin), `native ${role}`);
    if (role === "manager") app.ok(await app.api("POST", `/api/admin/user/${created.user.id}/role`, { role, expected_revision: created.user.revision, expected_credential_revision: created.user.credential_revision, approval_ticket: await approval("user_role_change") }, access.admin), "fixed manager");
    actors[role] = { username, password: created.password, user_id: created.user.id };
    access[role] = app.ok(await app.api("POST", "/api/auth/login/password", { username, password: created.password }), `${role} login`).access_token;
  }
  return { actors, access };
}
