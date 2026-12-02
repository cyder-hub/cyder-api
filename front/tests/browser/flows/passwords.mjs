import assert from "node:assert/strict";

export async function passwords({ app, page, actors, messages: m, report }) {
  for (const actor of actors) {
    const beforeAccess = app.ok(await app.api("POST", "/api/auth/login/password", { username: actor.name, password: actor.password }), "independent password test session").access_token;
    assert.equal((await app.api("GET", "/api/me", undefined, beforeAccess)).status, 200);
    const beforeKeys = app.ok(await app.api("GET", "/api/me/keys", undefined, beforeAccess), "owned Keys before password change");
    await page.viewport(actor.role === "user" ? 390 : 1440, actor.role === "user" ? 844 : 1000);
    await page.login(actor.name, actor.password);
    await page.navigate("/app/account/profile");
    await page.wait("!!document.querySelector('#security')", "personal password settings");
    await page.click("#security button", m.securityPage.password.action);
    await page.wait("document.querySelectorAll('[role=dialog] input[autocomplete=new-password]').length === 2", "own password dialog");
    await page.fill("[role=dialog] input[autocomplete=current-password]", actor.password);
    await page.eval("[...document.querySelectorAll('[role=dialog] input[autocomplete=new-password]')].forEach((node, index) => node.setAttribute('data-browser-password', String(index)))");
    const next = actor.password + " changed";
    await page.fill('[data-browser-password="0"]', next);
    await page.fill('[data-browser-password="1"]', next);
    const before = page.requests.length;
    await page.click("[role=dialog] button", m.rotatePassword.submit);
    await page.wait("!document.querySelector('[role=dialog]')", "password changed and dialog cleared");
    assert.equal(page.requests.slice(before).filter(({ method, url }) => method === "POST" && new URL(url).pathname === "/api/me/password").length, 1);
    assert.equal((await app.api("GET", "/api/me", undefined, beforeAccess)).status, 401, "other old browser session revoked");
    assert.equal((await app.api("POST", "/api/auth/login/password", { username: actor.name, password: actor.password })).status, 401);
    const access = app.ok(await app.api("POST", "/api/auth/login/password", { username: actor.name, password: next }), "new password authenticates").access_token;
    const afterKeys = app.ok(await app.api("GET", "/api/me/keys", undefined, access), "owned Keys after password change");
    assert.deepEqual(afterKeys, beforeKeys, "password change preserves subordinate Keys");
    actor.password = next; actor.access = access;
    await page.logout();
  }
  report.checks.push("all three identities change own password with one command; old password and independent old session rejected; own Keys preserved and dialog secrets cleared");
}
