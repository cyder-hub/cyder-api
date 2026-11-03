import assert from 'node:assert/strict';
import { database, delay, wait } from './productionConsole.mjs';

export async function providerDetailNavigation(app,page,actors,access,messages,provider) {
 let browserAccess=null;
 const capture=event=>{const value=JSON.parse(event.data);if(value.method==='Network.requestWillBeSent'){const headers=value.params.request.headers;browserAccess=headers.Authorization?.replace(/^Bearer /,'')??headers.authorization?.replace(/^Bearer /,'')??browserAccess;}};
 page.ws.addEventListener('message',capture);
 const pid=provider.id,path=`/app/admin/provider/${pid}`,edits=[];
 const ensureDetail=async()=>page.wait(`location.pathname===${JSON.stringify(path)}&&!!document.querySelector('#base')`,'navigation details');
 await page.logout();await page.login(actors.manager.username,actors.manager.password);
 for(const width of [320,390,768,1440]) {
  await page.viewport(width,900);await page.navigate('/app/admin/provider');
  await page.wait(`!![...document.querySelectorAll('button')].find(node=>node.textContent.trim()===${JSON.stringify(provider.name)})`,'list names');
  const visible=width<768?'article':'tbody tr';
  await page.eval(`(()=>{const row=[...document.querySelectorAll(${JSON.stringify(visible)})].find(node=>node.textContent.includes(${JSON.stringify(provider.name)}));row.setAttribute('data-nav-provider','');})()`);
  const before=await page.eval('location.href');
  await page.click('[data-nav-provider] button',messages.providerPage.balance.unqueried);
  await page.wait("!!document.querySelector('[role=dialog][data-state=open]')",'balance still opens Dialog');assert.equal(await page.eval('location.href'),before);
  await page.send('Input.dispatchKeyEvent',{type:'keyDown',key:'Escape',code:'Escape',windowsVirtualKeyCode:27});await page.send('Input.dispatchKeyEvent',{type:'keyUp',key:'Escape',code:'Escape',windowsVirtualKeyCode:27});await page.wait("!document.querySelector('[role=dialog]')",'balance dialog closes');
  await page.click('[data-nav-provider] button',provider.name);await ensureDetail();
  await page.navigate('/app/admin/provider');await page.wait(`document.body.textContent.includes(${JSON.stringify(provider.name)})`,'list explicit View');
  await page.eval(`(()=>{const row=[...document.querySelectorAll(${JSON.stringify(visible)})].find(node=>node.textContent.includes(${JSON.stringify(provider.name)}));row.setAttribute('data-nav-provider','');})()`);
  await page.click('[data-nav-provider] button',messages.common.view);await ensureDetail();
  assert.equal(await page.eval('document.documentElement.scrollWidth<=innerWidth'),true);
 }
 await page.viewport(1440,1000);
 // Original More/Edit deep link has no return marker.
 await page.navigate('/app/admin/provider');await page.wait(`document.body.textContent.includes(${JSON.stringify(provider.name)})`,'edit menu');
 await page.eval(`(()=>{const row=[...document.querySelectorAll('tbody tr')].find(node=>node.textContent.includes(${JSON.stringify(provider.name)}));row.setAttribute('data-nav-provider','');})()`);
 await page.click('[data-nav-provider] button[aria-label="More"]');await page.click('[role=menuitem]',messages.common.edit);
 await page.wait(`location.pathname==='/app/admin/provider/edit/${pid}'&&!!document.querySelector('#provider-name')`,'original edit menu');assert.equal(await page.eval('location.search'),'');
 await page.click('button',messages.providerEditPage.buttonBackToList);await page.wait("location.pathname==='/app/admin/provider'",'old editor return list');
 // Fixed marker keeps current ID and saving leaves the editor open.
 await page.navigate(path);await ensureDetail();await page.click(`a[href="/app/admin/provider/edit/${pid}?from=detail"]`);
 await page.wait("!!document.querySelector('#provider-name')",'editor from detail');
 await page.fill('#provider-name',provider.name+' saved');
 const beforeWrite=page.requests.length;await page.click('button',messages.providerEditPage.buttonUpdateBaseInfo);
 await wait(()=>page.requests.slice(beforeWrite).some(r=>r.method==='PUT'&&new URL(r.url).pathname===`/api/admin/provider/${pid}`),'actual editor save');
 await page.wait(`document.body.textContent.includes(${JSON.stringify(messages.providerEditPage.alert.baseInfoUpdateSuccess)}) || ![...document.querySelectorAll('button')].some(node=>node.textContent.trim()===${JSON.stringify(messages.common.saving)})`,'save finishes');
 const saved=app.ok(await app.api('GET',`/api/admin/provider/${pid}/detail`,undefined,access.manager),'saved return fixture');assert.equal(saved.provider.name,provider.name+' saved');
 assert.equal(await page.eval('location.pathname'),`/app/admin/provider/edit/${pid}`);edits.push('save-stays-editor');
 await page.click('button',messages.providerDetail.backToDetail);await ensureDetail();assert.equal(await page.eval("document.querySelector('#base').textContent.includes(' saved')"),true);edits.push('detail-return');
 for(const from of ['', '?from=https%3A%2F%2Fevil.invalid%2F', '?from=detail&from=evil']) {
  await page.navigate(`/app/admin/provider/edit/${pid}${from}`);await page.wait("!!document.querySelector('#provider-name')",'direct or malicious editor origin');
  await page.click('button',messages.providerEditPage.buttonBackToList);await page.wait("location.pathname==='/app/admin/provider'",'safe return list');edits.push(from||'direct');
 }
 // Read actual appended audit facts, then click their actual management projections.
 const records=database(app.dbPath,String.raw`import sqlite3,json,sys
c=sqlite3.connect(sys.argv[1]);pid=int(sys.argv[2]);rows=[]
for kind,where,anchor in [('PROVIDER','target_id=?',''),('PROVIDER_CREDENTIAL','target_id IN (SELECT id FROM provider_credential WHERE provider_id=?)','#credentials'),('REQUEST_PATCH','target_id IN (SELECT id FROM request_patch_variant WHERE provider_id=?)','#request-patch')]:
 r=c.execute('SELECT CAST(id AS TEXT),detail_json FROM operation_audit WHERE target_kind=? AND '+where+' ORDER BY occurred_at DESC,id DESC LIMIT 1',(kind,pid)).fetchone();assert r is not None;rows.append({'kind':kind,'id':r[0],'saved':r[1],'anchor':anchor})
print(json.dumps(rows));c.close()`,[String(pid)]);
 for(const record of records) {
  await page.navigate(`/app/admin/operation-records?operation_id=${record.id}`);
  const href=path+record.anchor;await page.wait(`!!document.querySelector(${JSON.stringify(`[data-audit-detail] a[href="${href}"]`)})`,'audit fixed resource link');await page.click(`[data-audit-detail] a[href="${href}"]`);await ensureDetail();assert.equal(await page.eval('location.hash'),record.anchor);
  if(record.anchor)await page.wait(`(()=>{const section=document.querySelector(${JSON.stringify(record.anchor)}),root=document.querySelector('[data-page-scroll-root]');return section&&root&&section.getBoundingClientRect().top<root.getBoundingClientRect().bottom&&(section.getBoundingClientRect().top<root.getBoundingClientRect().top+150||root.scrollTop+root.clientHeight>=root.scrollHeight-2)})()`,'known section positioned after load');
 }
 const reads=page.requests.filter(r=>new URL(r.url).pathname===`/api/admin/provider/${pid}/detail`).length;
 await page.eval("document.querySelector('[data-page-scroll-root]').scrollTop=0;location.hash='unrecognized'");await delay(150);
 assert.equal(page.requests.filter(r=>new URL(r.url).pathname===`/api/admin/provider/${pid}/detail`).length,reads);assert.equal(await page.eval("document.querySelector('[data-page-scroll-root]').scrollTop"),0);
 for(const width of [390,1440]) {
  await page.viewport(width,900);await page.navigate('/app/admin/provider/runtime');
  await page.wait("!!document.querySelector('[data-provider-runtime] a[href^=\"/app/admin/provider/\"]')",'runtime real saved signals');
  const href=await page.eval("[...document.querySelectorAll('[data-provider-runtime] a[href^=\"/app/admin/provider/\"]')].find(node=>node.getClientRects().length)?.getAttribute('href')");assert.ok(href);
  await page.click(`[data-provider-runtime] a[href="${href}"]`);await page.wait(`location.pathname===${JSON.stringify(href)}&&!!document.querySelector('#base')`,'runtime name reads detail');
  if(width===1440){await page.navigate('/app/admin/provider/runtime');await page.wait("!!document.querySelector('[data-provider-runtime] tbody tr')",'runtime row');const runtimeId=await page.eval("document.querySelector('[data-provider-runtime] tbody tr td').textContent.trim()");await page.click('[data-provider-runtime] tbody tr');await page.wait(`location.pathname==='/app/admin/provider/${runtimeId}'`,'runtime row detail once');
   await page.navigate('/app/admin/provider/runtime');await page.wait("!!document.querySelector('[data-provider-runtime] tbody tr')",'runtime inner links');await page.click('[data-provider-runtime] tbody tr a[href^="/app/admin/record"]');await page.wait("location.pathname==='/app/admin/record'",'inner Records wins without row navigation');await delay(150);assert.equal(await page.eval('location.pathname'),'/app/admin/record');}
 }
 const originals=database(app.dbPath,String.raw`import sqlite3,json,sys
c=sqlite3.connect(sys.argv[1]);print(json.dumps([c.execute('SELECT detail_json FROM operation_audit WHERE id=?',(r['id'],)).fetchone()[0] for r in json.loads(sys.argv[2])]));c.close()`,[JSON.stringify(records)]);assert.deepEqual(originals,records.map(r=>r.saved));
 assert.ok(!page.requests.some(r=>/reveal/.test(new URL(r.url).pathname)));
 assert.ok(browserAccess);app.ok(await app.api('POST','/api/auth/logout',{},browserAccess),'invalidate actual browser session');page.ws.removeEventListener('message',capture);browserAccess=null;await page.navigate(path);await page.wait("location.pathname==='/app/login'",'invalidated browser session redirects login');assert.equal(await page.eval("!!document.querySelector('#base') || document.body.textContent.includes('Synthetic detail A')"),false);
 return {widths:[320,390,768,1440],edits,audit:records.map(({kind,id,anchor})=>({kind,id,href:path+anchor})),expired_session:'real-session-revoked-no-cached-detail',runtime:['mobile-link','desktop-link','desktop-row','inner-records']};
}
