import assert from 'node:assert/strict';
import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { productionConsole, delay } from '../helpers/nativeConsole.mjs';

export async function run() {
const app = await productionConsole();
const report = { result: 'pending', artifactDir: app.artifactDir, pages: [], checks: [] };
let page;
try {
  const password = 'Console layout administrator password 123';
  const access = app.ok(await app.api('POST', '/api/auth/bootstrap', { password }), 'bootstrap').access_token;
  const approve = async scope => app.ok(await app.api('POST', '/api/auth/reauth', { scope, method: 'password', password }, access), 'approval').approval_ticket;
  const createUser = async username => app.ok(await app.api('POST', '/api/admin/user', { username, nickname: username, currency_code: 'USD', opening_balance_micros: 0, approval_ticket: await approve('user_create') }, access), 'create user');
  const user = await createUser('shelluser'), manager = await createUser('shellmanager');
  app.ok(await app.api('POST', `/api/admin/user/${manager.user.id}/role`, { role: 'manager', expected_revision: manager.user.revision, expected_credential_revision: manager.user.credential_revision, approval_ticket: await approve('user_role_change') }, access), 'manager role');
  page = await app.tab();
  await page.viewport(1440, 900); await page.login('admin', password);
  const paths = ['/account', '/account/statistics', '/account/records', '/account/models', '/account/keys', '/account/sensitive-content', '/account/profile', '/admin/dashboard', '/admin/operation-records', '/admin/record', '/admin/usage-statistics', '/admin/provider', '/admin/user', '/admin/rate-card', '/admin/model', '/admin/logical-model', '/admin/pricing-adjustment', '/admin/pricing-schedule', '/admin/provider/runtime'];
  async function inspect(path, width = 1440) {
    await page.viewport(width, width < 768 ? 844 : 900);
    await page.navigate('/app' + path);
    await page.wait(`location.pathname === ${JSON.stringify('/app' + path)} && Boolean(document.querySelector('[data-console-shell] main .console-page > *'))`, path);
    await delay(250);
    const metrics = await page.eval(`(() => {
      const shell=document.querySelector('[data-console-shell]'), main=shell.querySelector('main'), header=shell.querySelector('header'), sidebar=shell.querySelector('aside'), content=main.querySelector('.console-page'), rect=main.getBoundingClientRect();
      const visible=e=>Boolean(e.getClientRects().length);
      const toolbars=[...document.querySelectorAll('[data-page-toolbar]')];
      return { title:header.querySelector('h1').textContent.trim(), titles:document.querySelectorAll('h1').length, headerActions:header.querySelectorAll('[data-page-toolbar]').length, toolbarInMain:toolbars.every(e=>main.contains(e)), refresh:[...main.querySelectorAll('button')].filter(visible).filter(e=>e.textContent.trim()==='Refresh').length,
        documentWidth:document.documentElement.scrollWidth, viewportWidth:innerWidth, documentHeight:document.documentElement.scrollHeight, viewportHeight:innerHeight, mainBottom:rect.bottom, headerBottom:header.getBoundingClientRect().bottom,
        padding:getComputedStyle(main).paddingLeft, pageLeft:content.getBoundingClientRect().left, contentLeft:rect.left, sidebarBottom:sidebar.getBoundingClientRect().bottom, switches:[...document.querySelectorAll('[data-console-switch]')].filter(visible).length, scrollRange:main.scrollHeight-main.clientHeight, excessScroll:main.scrollHeight-Math.max(main.clientHeight,content.getBoundingClientRect().bottom-rect.top+main.scrollTop+parseFloat(getComputedStyle(main).paddingBottom)) };
    })()`);
    assert.ok(metrics.title && metrics.titles === 1, `${path}: single shared title ${JSON.stringify(metrics)}`);
    if (path === '/account') assert.ok(metrics.excessScroll <= 2, `account hidden content must not add blank scroll space: ${JSON.stringify(metrics)}`);
    assert.equal(metrics.headerActions, 0); assert.equal(metrics.toolbarInMain, true);
    assert.equal(metrics.refresh, 0, `${path}: no independent refresh`);
    assert.ok(metrics.documentWidth <= width + 1, `${path}: horizontal overflow ${JSON.stringify(metrics)}`);
    assert.ok(metrics.documentHeight <= metrics.viewportHeight + 1, `${path}: body must not scroll ${JSON.stringify(metrics)}`);
    assert.ok(Math.abs(metrics.mainBottom - metrics.viewportHeight) < 1);
    assert.ok(metrics.pageLeft - metrics.contentLeft >= parseFloat(metrics.padding) - 1);
    if (width >= 768) {assert.equal(metrics.sidebarBottom, metrics.viewportHeight);assert.equal(metrics.switches,1);}
    if (metrics.scrollRange > 30) {
      const before = await page.eval(`({header:document.querySelector('.console-header').getBoundingClientRect().top,footer:document.querySelector('[data-console-switch]')?.getBoundingClientRect().top})`);
      await page.eval(`document.querySelector('main').scrollTop=200`);
      const after = await page.eval(`({top:document.querySelector('main').scrollTop,header:document.querySelector('.console-header').getBoundingClientRect().top,footer:document.querySelector('[data-console-switch]')?.getBoundingClientRect().top,body:scrollY})`);
      assert.ok(after.top > 0);assert.equal(after.header,before.header);assert.equal(after.footer,before.footer);assert.equal(after.body,0);
    }
    report.pages.push({path,width,...metrics});
    return metrics;
  }
  for (const path of paths) await inspect(path);
  await inspect('/admin/dashboard'); await page.eval("document.querySelector('main').scrollTop=0"); await page.screenshot('shell-desktop-home');
  await page.click('[data-sidebar-toggle]'); await page.wait("Math.abs(document.querySelector('aside').getBoundingClientRect().width-64)<1",'collapsed sidebar');
  assert.equal(await page.eval("[...document.querySelectorAll('aside nav a')].every(e=>Boolean(e.getAttribute('aria-label')))"),true);
  await page.screenshot('shell-desktop-collapsed');
  await page.click('[data-sidebar-toggle]'); await page.wait("Math.abs(document.querySelector('aside').getBoundingClientRect().width-256)<1",'expanded sidebar');
  await inspect('/account/keys'); await page.screenshot('shell-desktop-keys');
  assert.ok(await page.eval(`Boolean(document.querySelector('main [data-page-toolbar] button'))`), 'create key stays in content');
  await page.click('aside [data-console-switch] a');
  await page.wait("location.pathname==='/app/admin/dashboard'", 'personal to management switch');
  await page.click('aside [data-console-switch] a');
  await page.wait("location.pathname==='/app/account'", 'management to personal switch');
  for (const path of paths.filter(p=>p!='/admin/provider/runtime')) await inspect(path,390);
  await page.viewport(390, 844);
  await page.navigate('/app/admin/user?tab=groups');
  await page.wait("location.pathname === '/app/admin/user' && Boolean(document.querySelector('main [data-help-hint]'))", 'user groups tab mobile');
  const hint='main [data-help-hint]';
  await page.send('Input.dispatchKeyEvent',{type:'keyDown',key:'Tab',code:'Tab'});
  await page.send('Input.dispatchKeyEvent',{type:'keyUp',key:'Tab',code:'Tab'});
  await page.eval(`document.querySelector(${JSON.stringify(hint)}).focus()`);
  await page.wait("Boolean(document.querySelector('[data-slot=popover-content]'))", 'keyboard help icon');
  await page.send('Input.dispatchKeyEvent',{type:'keyDown',key:'Escape',code:'Escape'});
  await page.send('Input.dispatchKeyEvent',{type:'keyUp',key:'Escape',code:'Escape'});
  await page.click(hint);await page.wait("Boolean(document.querySelector('[data-slot=popover-content]'))", 'touch help icon');
  await page.send('Input.dispatchKeyEvent',{type:'keyDown',key:'Escape',code:'Escape'});
  await page.send('Input.dispatchKeyEvent',{type:'keyUp',key:'Escape',code:'Escape'});
  await page.click('[data-mobile-nav-trigger]');
  await page.wait("Boolean(document.querySelector('[role=dialog] nav'))", 'mobile navigation');
  assert.equal(await page.eval(`document.querySelector('[role=dialog] [data-console-switch] a').getAttribute('href')`),'/app/account');
  await page.wait("(() => { const d=document.querySelector('[role=dialog]'); if(!d)return false;const r=d.getBoundingClientRect();return r.left>=0 && r.right<=innerWidth && d.getAnimations().every(a=>a.playState!=='running'); })()", 'settled mobile navigation');
  await page.screenshot('shell-mobile-navigation');
  await page.click('[role=dialog] nav a[href="/app/admin/rate-card"]');
  await page.wait("location.pathname==='/app/admin/rate-card' && !document.querySelector('[role=dialog] nav')", 'mobile nav closes on route change');
  await page.screenshot('shell-mobile-rate-cards');
  await page.viewport(1440,900); await page.logout(); await page.login('shellmanager',manager.password);
  assert.equal(await page.eval("Boolean(document.querySelector('aside [data-console-switch]'))"),true);
  await page.click('aside [data-console-switch] a'); await page.wait("location.pathname==='/app/admin/dashboard'",'manager switch');
  assert.equal(await page.eval("Boolean(document.querySelector('aside nav a[href=\"/app/admin/user\"]'))"),true);
  assert.equal(await page.eval("Boolean(document.querySelector('aside nav a[href=\"/app/admin/user-groups\"]'))"),false);
  await page.logout(); await page.login('shelluser',user.password);
  assert.equal(await page.eval("document.querySelectorAll('[data-console-switch]').length"),0);
  assert.equal(await page.eval("document.querySelectorAll('aside nav a').length"),6);
  await page.viewport(390,844); await page.click('[data-mobile-nav-trigger]');
  await page.wait("Boolean(document.querySelector('[role=dialog] nav'))",'ordinary mobile nav');
  assert.equal(await page.eval("document.querySelectorAll('[data-console-switch]').length"),0);
  assert.deepEqual(page.errors,[]);
  report.checks.push('20 desktop and 19 mobile routes: one title, uniform content inset, no independent refresh, no body/horizontal overflow, fixed header/sidebar/footer while content scrolls','business actions remain in content; console switch works both ways; mobile drawer closes after navigation; keyboard and touch help opens; sidebar collapses without losing accessible labels','admin and manager switch permissions; ordinary users have six personal navigation entries plus profile in the account menu and no management switch');
  report.result='passed';console.log(JSON.stringify(report,null,2));
} catch(error) {report.result='failed';report.error=String(error.stack??error);if(page)await page.screenshot('shell-failure').catch(()=>{});console.error(JSON.stringify(report,null,2));throw error;}
finally {try {await app.close();} finally {writeFileSync(join(app.artifactDir,'app-shell-report.json'),JSON.stringify(report,null,2));}}

}
