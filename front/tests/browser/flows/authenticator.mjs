import assert from "node:assert/strict";
import { totp } from "../helpers/nativeConsole.mjs";

export async function authenticator({ app, page, actors, messages }) {
  const dialog = '[data-slot=dialog-content]';
  const otp = `${dialog} input[autocomplete=one-time-code]`;
  const input = `document.querySelector(${JSON.stringify(otp)})`;
  const slots = `[...document.querySelectorAll('${dialog} input[data-otp-index]')]`;
  const codeValue = `${slots}.map(node => node.value).join('')`;
  const buttons = `${dialog} button`;
  const security = messages.securityPage;

  async function assertCodeCentered() {
    const centered = await page.eval(`(() => {
      const center = node => { const r = node.getBoundingClientRect(); return r.left + r.width / 2; };
      const digits = ${slots};
      const middle = (center(digits[0]) + center(digits[5])) / 2;
      return Math.abs(middle - center(digits[0].closest('[role=dialog]'))) < 2
        && Math.abs(middle - center(digits[0].labels[0])) < 2;
    })()`);
    assert.ok(centered, "code and its label share the dialog center");
  }

  for (const actor of actors) {
    await page.viewport(actor.role === "user" ? 390 : 1440, actor.role === "user" ? 844 : 1000);
    await page.login(actor.name, actor.password);
    await page.navigate("/app/account/profile");
    await page.wait("Boolean(document.querySelector('#security'))", "personal security");
    await page.click("#security button", security.totp.enable);
    await page.wait(`Boolean(document.querySelector('${dialog} input[type=password]'))`, "authenticator password");
    await page.fill(`${dialog} input[type=password]`, actor.password);
    await page.click(buttons, security.setup.continue);
    await page.wait(`Boolean(${input})`, "authenticator setup");
    const secret = await page.eval(`document.querySelector('${dialog} code').textContent.trim()`);
    assert.match(secret, /^[A-Z2-7]+$/);
    assert.equal(await page.eval(`${slots}.length === 6 && ${input}.labels.length === 1 && ${slots}.every(node => {
      const rect = node.getBoundingClientRect();
      const style = getComputedStyle(node);
      return rect.width === 28 && rect.height === rect.width && parseFloat(style.borderRadius) > 0 && style.opacity === '1';
    })`), true, "six compact, visible editors");
    await assertCodeCentered();

    await page.click(otp);
    for (const text of "012") await page.send("Input.insertText", { text });
    await page.wait(`${codeValue} === '012'`, "typing advances through the digits");
    await page.eval("window.dispatchEvent(new Event('focus'))");
    await page.wait(`${codeValue} === '012' && Boolean(document.querySelector('${dialog} code'))`, "same-account focus restores setup");
    await page.click(otp);
    await page.eval(`navigator.clipboard.writeText('001 234')`);
    await page.send("Input.dispatchKeyEvent", { type: "rawKeyDown", key: "v", code: "KeyV", modifiers: 2, windowsVirtualKeyCode: 86 });
    await page.send("Input.dispatchKeyEvent", { type: "keyUp", key: "v", code: "KeyV", modifiers: 2, windowsVirtualKeyCode: 86 });
    await page.wait(`${codeValue} === '001234'`, "formatted paste preserves leading zeros");
    await page.fill(otp, totp(secret));
    await page.click(buttons, security.setup.confirm);
    await page.wait(`document.querySelectorAll('${dialog} li').length === 10`, "one-time recovery codes");
    await page.click(`${dialog} [role=checkbox]`);
    await page.click(buttons, security.setup.finish);
    await page.wait(`!document.querySelector('${dialog}')`, "saved recovery dismissal");

    await page.click("#security button", security.totp.disable);
    await page.wait(`Boolean(${input})`, "authenticator disable code");
    await page.eval("Promise.all(document.querySelector('[role=dialog]').getAnimations().map(animation => animation.finished))");
    await assertCodeCentered();
    assert.equal(await page.eval(`(() => {
      const dialog = ${input}.closest('[role=dialog]');
      const [cancel, submit] = [...dialog.querySelectorAll('[data-slot=dialog-footer] button')].map(button => button.getBoundingClientRect());
      const box = dialog.getBoundingClientRect();
      return Math.abs(cancel.top - submit.top) < 2 && Math.abs((cancel.left + submit.right) - (box.left + box.right)) < 4;
    })()`), true, "actions share a centered row");
    await page.click(otp);
    for (const text of "012") await page.send("Input.insertText", { text });
    for (const type of ["mousePressed", "mouseReleased"]) {
      await page.send("Input.dispatchMouseEvent", { type, x: 2, y: 2, button: "left", clickCount: 1 });
    }
    await page.wait(`${codeValue} === '012' && ${input}.closest('[role=dialog]').dataset.state === 'open'`, "backdrop preserves disable draft");
    const code = totp(secret, 1);
    await page.eval(`${input}.value = ${JSON.stringify(code)}; ${input}.dispatchEvent(new Event('change', { bubbles: true }))`);
    await page.click(buttons, security.disable.action);
    await page.wait(`!![...document.querySelectorAll('#security button')].find(node => node.textContent.trim() === ${JSON.stringify(security.totp.enable)})`, "authenticator disabled");
    assert.equal(await page.eval(`document.body.innerText.includes(${JSON.stringify(secret)})`), false);
    assert.equal(app.log().includes(secret), false);
    await page.logout();
  }
}
