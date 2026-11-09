import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { access, mkdir, readFile, symlink } from 'node:fs/promises';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { Cdp, freePort, wait, delay } from '../../front/tests/browser/helpers/cdp.mjs';
import { atomicJson, root } from '../benchmark-baseline.mjs';

const business = url => /\/api\/(admin|me)(?:\/|$)/.test(new URL(url).pathname) && !url.includes('/performance-events');
const paths = { home: '/app/admin/dashboard', records: '/app/admin/record', 'admin-statistics': '/app/admin/usage-statistics', 'self-statistics': '/app/account/statistics' };

// Clock and observer run in the renderer. Polling/CDP wait time is outside the reported DOM stamp.
function instrument() {
  const clock = () => performance.timeOrigin + performance.now();
  const state = window.__baseline = { pending: 0, requests: [], active: true, armed: false, start: performance.timeOrigin, changed: clock(), ready: null, startIndex: 0 };
  const ready = () => {
    const path = location.pathname;
    const selector = path.endsWith('/dashboard') ? '[data-home-resource=providers]' : path.endsWith('/usage-statistics') ? '[data-usage-summary-value=requests]' : path.endsWith('/statistics') ? '[data-self-statistics-totals]' : path.endsWith('/record') ? '[data-record-scroll-root]' : null;
    if (!selector || !document.querySelector(selector) || document.querySelector('[data-slot=skeleton]') || document.querySelector('[role=alert]')) return false;
    if (state.detail && !document.querySelector('[role=dialog]')) return false;
    if (state.analysis && !document.querySelector('[data-usage-analysis]')) return false;
    return true;
  };
  let timer;
  const check = () => {
    clearTimeout(timer);
    if (!state.active) return;
    timer = setTimeout(() => {
      if (!state.pending && document.readyState === 'complete' && ready()) {
        state.ready = { start_epoch_ms: state.start, dom_epoch_ms: Math.max(state.changed, state.start), requests: state.requests.slice(state.startIndex) };
        state.active = false;
      } else check();
    }, 30);
  };
  const selected = url => { try { return /\/api\/(admin|me)(?:\/|$)/.test(new URL(url, location.href).pathname) && !String(url).includes('/performance-events'); } catch { return false; } };
  const begin = (url, method) => {
    if (!selected(url)) return null;
    const item = { path: new URL(url, location.href).pathname, method, start_epoch_ms: clock(), end_epoch_ms: null, status: null };
    state.requests.push(item); state.pending++; return item;
  };
  const end = (item, status) => { if (!item) return; item.end_epoch_ms = clock(); item.status = status; state.pending--; state.changed = clock(); check(); };
  const fetchOriginal = window.fetch;
  window.fetch = function (input, options) {
    const item = begin(typeof input === 'string' ? input : input.url, options?.method ?? 'GET');
    return fetchOriginal.apply(this, arguments).then(response => { end(item, response.status); return response; }, error => { end(item, 0); throw error; });
  };
  const open = XMLHttpRequest.prototype.open, send = XMLHttpRequest.prototype.send;
  XMLHttpRequest.prototype.open = function (method, url) { this.__baselineRequest = { method, url }; return open.apply(this, arguments); };
  XMLHttpRequest.prototype.send = function () { const item = begin(this.__baselineRequest?.url ?? '', this.__baselineRequest?.method ?? 'GET'); this.addEventListener('loadend', () => end(item, this.status), { once: true }); return send.apply(this, arguments); };
  document.addEventListener('click', () => {
    if (!state.armed) return;
    state.armed = false; state.active = true; state.ready = null; state.start = clock(); state.changed = state.start; state.startIndex = state.requests.length; check();
  }, true);
  new MutationObserver(() => { state.changed = clock(); check(); }).observe(document, { childList: true, subtree: true, attributes: true, characterData: true });
  document.addEventListener('readystatechange', check); check();
}

class Page extends Cdp {
  constructor(...args) {
    super(...args); this.network = new Map();
    const receive = this.ws.onmessage;
    this.ws.onmessage = event => {
      receive(event);
      const { method, params } = JSON.parse(event.data);
      if (method === 'Network.requestWillBeSent' && business(params.request.url)) {
        let body;
        try { body = params.request.postData ? JSON.parse(params.request.postData) : null; } catch { body = null; }
        this.network.set(params.requestId, { id: params.requestId, path: new URL(params.request.url).pathname, method: params.request.method, body, start_s: params.timestamp, response_s: null, end_s: null, status: null });
      }
      const item = this.network.get(params?.requestId);
      if (!item) return;
      if (method === 'Network.responseReceived') { item.response_s = params.timestamp; item.status = params.response.status; }
      if (method === 'Network.loadingFinished') item.end_s = params.timestamp;
      if (method === 'Network.loadingFailed') { item.end_s = params.timestamp; item.failed = true; }
    };
  }
  async measured() {
    await this.wait('Boolean(window.__baseline?.ready)', 'required data and stable DOM');
    const value = await this.eval('window.__baseline.ready');
    assert.ok(value.dom_epoch_ms >= value.start_epoch_ms);
    assert.ok(value.requests.every(x => x.status === 200), 'all workload reads must succeed');
    assert.equal(await this.eval('document.documentElement.scrollWidth <= innerWidth + 1'), true);
    return value;
  }
  async navigate(path) {
    const before = await this.eval('performance.timeOrigin');
    await super.navigate(path);
    await this.wait(`performance.timeOrigin !== ${before} && location.pathname === ${JSON.stringify(new URL(this.base + path).pathname)}`, 'new benchmark document');
  }
  async point(selector, text) {
    let point, previous;
    await wait(async () => {
      point = await this.eval(`(() => {const n=[...document.querySelectorAll(${JSON.stringify(selector)})].find(n=>!n.disabled && n.getClientRects().length && ${text === undefined ? 'true' : `n.textContent.includes(${JSON.stringify(text)})`});if(!n)return null;n.scrollIntoView({block:'center',behavior:'instant'});const r=n.getBoundingClientRect(),x=r.left+r.width/2,y=r.top+r.height/2,hit=document.elementFromPoint(x,y);return{x,y,reachable:hit===n||n.contains(hit)};})()`);
      const stable = point?.reachable && previous?.reachable && Math.abs(point.x - previous.x) < .5 && Math.abs(point.y - previous.y) < .5;
      previous = point; return stable;
    }, `benchmark target ${selector}`);
    return { x: point.x, y: point.y };
  }
  async press(point) { for (const type of ['mouseMoved', 'mousePressed', 'mouseReleased']) await this.send('Input.dispatchMouseEvent', { type, ...point, ...(type === 'mouseMoved' ? {} : { button: 'left', clickCount: 1 }) }); }
  async hover(selector, text) { await this.send('Input.dispatchMouseEvent', { type: 'mouseMoved', ...await this.point(selector, text) }); }
  async arm({ detail = false, analysis = false } = {}) {
    await this.eval(`Object.assign(window.__baseline,{active:false,armed:true,ready:null,detail:${detail},analysis:${analysis}})`);
  }
}

async function stop(process, browser = false) {
  if (!process || process.exitCode !== null || process.signalCode !== null) return;
  const exited = new Promise(resolve => process.once('exit', resolve));
  process.kill('SIGTERM');
  let timer; await Promise.race([exited, new Promise(resolve => { timer = setTimeout(resolve, browser ? 5000 : 20000); })]); clearTimeout(timer);
  if (process.exitCode === null && process.signalCode === null) { process.kill('SIGKILL'); await exited; }
  if (!browser) assert.equal(process.exitCode, 0, 'benchmark host must drain persistence');
}

async function chrome(directory, base, artifacts, viewport) {
  const port = await freePort();
  const child = spawn(process.env.CHROME_BIN || '/usr/bin/google-chrome', ['--headless=new', '--disable-gpu', '--disable-dev-shm-usage', '--disable-background-networking', '--no-first-run', '--no-default-browser-check', `--remote-debugging-port=${port}`, `--user-data-dir=${directory}`, '--lang=en-US', 'about:blank'], { stdio: 'ignore' });
  let version, page, browser;
  try {
    await wait(async () => { try { version = await (await fetch(`http://127.0.0.1:${port}/json/version`)).json(); return !!version.webSocketDebuggerUrl; } catch { return false; } }, 'benchmark Chrome');
    browser = new Cdp(version.webSocketDebuggerUrl, base, artifacts);
    const target = await (await fetch(`http://127.0.0.1:${port}/json/new?about:blank`, { method: 'PUT' })).json();
    page = new Page(target.webSocketDebuggerUrl, base, artifacts);
    for (const method of ['Page.enable', 'Runtime.enable', 'Network.enable', 'Performance.enable']) await page.send(method);
    await page.send('Emulation.setTimezoneOverride', { timezoneId: 'Asia/Shanghai' });
    await page.viewport(...viewport);
    await page.send('Page.addScriptToEvaluateOnNewDocument', { source: `(${instrument.toString()})();` });
    return { child, browser, page, version: version.Browser, async close() { page.close(); try { await browser.send('Browser.close'); } catch {} browser.close(); await stop(child, true); } };
  } catch (error) { page?.close(); browser?.close(); await stop(child, true); throw error; }
}

function statistics(samples) {
  const values = samples.filter(x => x.phase === 'sample').map(x => x.elapsed_ms).sort((a, b) => a - b);
  return { unit: 'ms_to_stable_DOM', samples: values.length, min: values[0] ?? null, median: values.length ? (values[Math.floor((values.length - 1) / 2)] + values[Math.floor(values.length / 2)]) / 2 : null, max: values.at(-1) ?? null, screen_paint_measured: false };
}
async function metrics(page) { return Object.fromEntries((await page.send('Performance.getMetrics')).metrics.map(x => [x.name, x.value])); }
export function differences(before, after) {
  // Navigation changes the document counters; those snapshots cannot form an action delta.
  const sameDocument = before.NavigationStart !== undefined && before.NavigationStart === after.NavigationStart;
  return Object.fromEntries(['TaskDuration', 'ScriptDuration', 'LayoutDuration', 'RecalcStyleDuration'].map(key => [key, sameDocument && before[key] !== undefined && after[key] >= before[key] ? (after[key] - before[key]) * 1000 : null]));
}

async function prepare(page, scenario, fixture, host, messages) {
  const { page: name, action } = scenario.parameters;
  const navigation = paths[name];
  if (action === 'enter') {
    await page.send('Page.navigate', { url: 'about:blank' });
    await page.wait('location.href === "about:blank"', 'blank preparation');
    return { navigation, point: null };
  }
  const range = fixture.time.current;
  const query = name === 'records' ? `?received_at_from=${range.start_ms}&received_at_to=${range.end_ms}${action === 'detail' ? `&filter_request_id=${host.detail_request_id}` : ''}` : '';
  await page.navigate(navigation + query); await page.measured();
  if (name === 'admin-statistics') { await page.select('[data-statistics-time-select]', messages.adminStatistics.presets.LAST_SEVEN_DAYS); await settled(page); }
  if (name === 'self-statistics') { await page.select('[data-self-statistics-period]', messages.selfStatistics.presets.LAST_SEVEN_DAYS); await settled(page); }
  if (name === 'records') {
    if (action === 'page') return { point: await page.point('[data-table-pagination] [data-slot=pagination-next]') };
    if (action === 'detail') return { point: await page.point(`[data-record-id="${host.detail_request_id}"]`), detail: true };
    await page.click('[data-record-filter=model_id] button');
    await page.hover('[data-slot=dropdown-menu-sub-trigger]', 'Benchmark Provider 0');
    return { point: await page.point('[role=menuitem]', fixture.entities.models[host.selected_model_index].name) };
  }
  if (name === 'admin-statistics') {
    if (action === 'component') return { point: await page.point('[data-usage-filters] button', messages.adminStatistics.views.COMPONENT) };
    if (action === 'group') return { point: await page.point('[data-statistics-models] button', messages.adminStatistics.groupKinds.PHYSICAL) };
    if (action === 'sort') return { point: await page.point('[data-statistics-models] button', messages.adminStatistics.orders.TOTAL_TOKENS) };
    assert.equal(await page.eval('!!document.querySelector("[data-usage-analysis]")'), false);
    return { point: await page.point('[data-usage-performance] button', messages.adminStatistics.performance.expand), analysis: true };
  }
  const selectModel = async () => {
    await page.click('[data-self-filter=MODEL]');
    await page.hover('[data-record-model-kind=PHYSICAL]');
    await page.wait('!!document.querySelector("[data-record-provider]")', 'owned model provider');
    await page.hover('[data-record-provider]');
    const model = fixture.entities.models[host.selected_model_index];
    return page.point(`[data-record-model-option="PHYSICAL:${model.id}"]`);
  };
  const selectKey = async () => {
    await page.click('[data-self-filter=API_KEY]');
    const key = fixture.entities.users[host.selected_user_index].keys[0];
    return page.point(`[data-self-option="${key.id}"]`);
  };
  if (action === 'model') return { point: await selectModel() };
  if (action === 'key') return { point: await selectKey() };
  await page.press(await selectModel()); await settled(page);
  await page.press(await selectKey()); await settled(page);
  return { point: await page.point('[data-self-reset]') };
}

async function settled(page) {
  await page.wait('window.__baseline?.pending===0 && !document.querySelector("[data-slot=skeleton]") && !document.querySelector("[role=alert]")', 'prepared read completes');
  await delay(40);
}

export async function run(executable, inputPath) {
  const input = JSON.parse(await readFile(inputPath, 'utf8'));
  assert.equal(input.group, 'frontend'); assert.ok(['check', 'baseline'].includes(input.run_kind));
  const results = [], browsers = [];
  let server, active, activeSamples = [];
  const save = () => atomicJson(join(input.output, 'results.json'), { run_kind: input.run_kind, scenarios: results, active_id: active });
  try {
    await access(join(root, 'front/dist/index.html'));
    await symlink(join(root, 'front/dist'), join(input.private_root, 'public'));
    server = spawn(executable, ['--job', resolve(inputPath)], { cwd: input.private_root, env: process.env, stdio: 'ignore' });
    let connection;
    await wait(async () => {
      if (server.exitCode !== null || server.signalCode !== null) throw new Error('frontend benchmark host exited');
      try { connection = JSON.parse(await readFile(join(input.private_root, 'connection.json'), 'utf8')); return (await fetch(connection.base + '/api/ready')).status === 200; } catch { return false; }
    }, 'seeded frontend host', 600000);
    const fixture = JSON.parse(await readFile(join(input.output, 'fixture.json'), 'utf8'));
    const host = JSON.parse(await readFile(join(input.output, 'host.json'), 'utf8'));
    const messages = JSON.parse(await readFile(join(root, 'front/src/i18n/locales/en/messages.json'), 'utf8'));
    const viewport = input.scenarios[0].parameters.viewport.split('x').map(Number);
    for (const identity of ['admin', 'user']) {
      const directory = join(input.private_root, `chrome-${identity}`); await mkdir(directory);
      const browser = await chrome(directory, connection.base, input.output, viewport); browsers.push(browser);
      await browser.page.login(connection[`${identity}_username`], connection.password);
    }
    for (const scenario of input.scenarios) {
      active = scenario.id; await save();
      const page = browsers[scenario.parameters.page === 'self-statistics' ? 1 : 0].page;
      const samples = activeSamples = [];
      for (let index = 0, warmup = input.run_kind === 'check' ? 0 : 5, count = input.run_kind === 'check' ? 1 : 35; index < count; index++) {
        const preparation = performance.now(), networkBefore = page.network.size;
        const action = await prepare(page, scenario, fixture, host, messages);
        const prepare_ms = performance.now() - preparation;
        const preparation_reads = page.network.size - networkBefore;
        const metricsBefore = await metrics(page), requestsBefore = new Set(page.network.keys());
        const started = process.hrtime.bigint();
        if (action.navigation) await page.navigate(action.navigation);
        else { await page.arm(action); await page.press(action.point); }
        const observed = await page.measured();
        const driver_ms = Number(process.hrtime.bigint() - started) / 1e6;
        const metricsAfter = await metrics(page);
        const network = [...page.network].filter(([id]) => !requestsBefore.has(id)).map(([, value]) => value);
        assert.ok(observed.requests.length > 0, 'each action must trigger actual reads');
        assert.ok(network.every(x => x.status === 200 && !x.failed), 'native HTTP reads succeed');
        samples.push({ index, phase: index < warmup ? 'warmup' : 'sample', status: 'success', elapsed_ms: observed.dom_epoch_ms - observed.start_epoch_ms, start_epoch_ms: observed.start_epoch_ms, dom_epoch_ms: observed.dom_epoch_ms, driver_wait_ms: driver_ms, prepare_ms, preparation_reads, requests: observed.requests, network, browser_processing_ms: differences(metricsBefore, metricsAfter), browser_metrics_before: metricsBefore, browser_metrics_after: metricsAfter, database_sql_us: null });
      }
      results.push({ id: scenario.id, status: 'completed', samples, summary: statistics(samples), environment: { browser: browsers[0].version, viewport, production_build: true, independent_identities: true, instrumentation: 'XHR/fetch completion and DOM mutation stamps; no paint measurement', action_trigger: 'navigation start or final native pointer click; menu/options preparation excluded', unavailable: { database_process_memory: null, per_action_allocation_count: null } } });
      active = null; await save();
      process.stdout.write(`${scenario.id}: completed\n`);
    }
  } catch (error) {
    for (const scenario of input.scenarios) if (!results.some(x => x.id === scenario.id)) results.push({ id: scenario.id, status: scenario.id === active ? 'failed' : 'not_completed', samples: scenario.id === active ? activeSamples : [], failure: { kind: 'browser_correctness_or_execution_failure', message: String(error.message).slice(0, 300) } });
    await save(); throw error;
  } finally {
    try { for (const browser of browsers.reverse()) await browser.close(); } finally { await stop(server); }
  }
  const backend = JSON.parse(await readFile(join(input.output, 'server-performance.json'), 'utf8'));
  for (const result of results) for (const sample of result.samples) {
    const events = backend.events.filter(event => event.utc_ms >= sample.start_epoch_ms && event.utc_ms <= sample.dom_epoch_ms && event.kind === 'REQUEST');
    sample.server_events = events;
    const sql = events.filter(x => typeof x.sql_duration_us === 'number');
    sample.database_sql_us = sql.length ? sql.reduce((sum, event) => sum + event.sql_duration_us, 0) : null;
    sample.database_measurement_limits = { is_cpu_time: false, phases_may_overlap: true, matching: 'sequential action wall interval; unmatched observations stay unavailable' };
  }
  const hostResult = JSON.parse(await readFile(join(input.output, 'results.json'), 'utf8'));
  assert.equal(hostResult.host_shutdown?.graceful, true);
  await atomicJson(join(input.output, 'results.json'), { ...hostResult, run_kind: input.run_kind, scenarios: results, resource_cleanup: { native_host_exited: true, browser_parents_exited: true } });
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try { await run(process.argv[2], process.argv[3]); } catch { process.stderr.write('frontend benchmark failed; sanitized scene results retained\n'); process.exitCode = 1; }
}
