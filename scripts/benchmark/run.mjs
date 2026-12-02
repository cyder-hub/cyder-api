#!/usr/bin/env node
import { spawn } from 'node:child_process';
import { createHash, randomUUID } from 'node:crypto';
import { mkdir, mkdtemp, readFile, realpath, rename, rm, writeFile } from 'node:fs/promises';
import { cpus, platform, release, totalmem } from 'node:os';
import { dirname, isAbsolute, join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

export const root = resolve(dirname(fileURLToPath(import.meta.url)), '../..');
export const groups = ['transform', 'pricing-evidence', 'records-statistics', 'wallet-admission', 'gateway-artifact', 'frontend'];
const modes = ['valuation-only', 'wallet-only', 'cost-only', 'wallet-and-cost'];
const currencies = ['usd', 'cny'];
const backends = ['sqlite', 'postgres'];
const concurrency = [1, 8, 32];

export function scenarios() {
  const result = [];
  const add = (group, id, parameters, sampling) => result.push({ id: `${group}/${id}`, group, parameters, sampling });
  const pure = bytes => ({ kind: 'batch', warmup: 5, samples: 30, operations: bytes === 1024 ? 1000 : bytes === 65536 ? 100 : 10 });
  const read = { kind: 'read', first_read: true, warmup: 3, samples: 30, operations: 1 };
  const write = { kind: 'operation', rounds: 3, warmup: 100, samples: 1000, operations: 1 };
  const pairs = {
    1024: ['openai-anthropic', 'anthropic-openai'],
    65536: ['openai-openai', 'responses-responses', 'anthropic-anthropic', 'gemini-gemini', 'openai-anthropic', 'anthropic-gemini', 'gemini-responses', 'responses-openai'],
    1048576: ['openai-anthropic', 'anthropic-openai'],
  };
  for (const [size, directions] of Object.entries(pairs)) for (const direction of directions) for (const phase of ['request', 'response', 'stream']) {
    const bytes = Number(size); const [from, to] = direction.split('-');
    add('transform', `bytes-${bytes}/${direction}/${phase}`, { bytes, from, to, phase }, pure(bytes));
  }
  for (const bytes of [1024, 65536, 1048576]) for (const policy of ['off', 'miss', 'hit']) {
    add('transform', `bytes-${bytes}/sensitive-${policy}/request`, { bytes, from: 'openai', to: 'openai', phase: 'request', sensitive: policy }, pure(bytes));
  }
  for (const mode of modes) for (const card of currencies) for (const wallet of currencies) for (const tools of [0, 1, 8]) {
    add('pricing-evidence', `rating/mode-${mode}/card-${card}/wallet-${wallet}/tools-${tools}`, { action: 'rating', mode, card, wallet, tools }, { ...pure(1024) });
  }
  for (const db of backends) for (const mode of modes) for (const tools of mode === 'wallet-and-cost' ? [0, 1, 8] : [1]) {
    add('pricing-evidence', `write/db-${db}/mode-${mode}/card-usd/wallet-cny/tools-${tools}`, { action: 'write', db, mode, card: 'usd', wallet: 'cny', tools }, write);
  }
  const core = ['records.page.first', 'records.detail.tools-0', 'records.detail.tools-1', 'records.detail.tools-8', 'admin.current.request', 'admin.current.component', 'admin.models.provider-requests-desc', 'admin.analysis.request', 'self.current', 'self.models.physical-requests'];
  const extra = ['records.filter.user-key', 'records.filter.provider-model', 'records.filter.logical', 'records.filter.error', 'records.filter.tool-model', 'records.page.second', 'admin.models.provider-requests-asc', 'admin.models.physical-tokens', 'admin.models.logical-pricing', 'admin.models.provider-cost', 'admin.models.provider-wallet', 'self.models.physical-tokens', 'self.models.logical-wallet'];
  const representative = ['admin.context', 'admin.overview', 'admin.resolve-range', 'admin.today', 'admin.lifetime', 'admin.previous', ...['user', 'key', 'provider', 'physical', 'primary', 'logical'].map(kind => `admin.options.${kind}`), ...['physical', 'logical', 'api_key', 'operation'].map(kind => `self.context.${kind}`), 'self.today', 'self.lifetime', 'self.resolve', 'self.previous', 'self.records.first', 'self.records.next', 'parallel.current-analysis'];
  for (const db of backends) for (const count of [1000, 10000, 50000]) for (const name of [...core, ...(count === 10000 ? [...extra, ...representative] : [])]) {
    add('records-statistics', `db-${db}/n-${count}/${name}`, { db, count, case: name }, read);
  }
  for (const action of ['wallet', 'admission']) for (const backend of action === 'wallet' ? backends : ['memory', 'redis']) for (const distribution of ['hot', 'spread']) for (const c of concurrency) {
    const name = action === 'wallet' ? 'request-debit' : 'acquire-release';
    add('wallet-admission', `${action}/${backend}/${distribution}/c-${c}/${name}`, { action, backend, distribution, concurrency: c, case: name }, write);
  }
  for (const backend of backends) for (const [action, name] of [['adjustment', 'manual'], ['plan', 'fixed-grant'], ['plan', 'top-up-to']]) {
    add('wallet-admission', `${action}/${backend}/spread/c-1/${name}`, { action, backend, distribution: 'spread', concurrency: 1, case: name }, write);
  }
  const gateway = (protocol, db, store, admission, c, name) => add('gateway-artifact', `${protocol}/db-${db}/store-${store}/admission-${admission}/c-${c}/${name}`, { protocol, db, store, admission, concurrency: c, case: name, response_text_bytes: 65536, stream_chunks: 32 }, write);
  for (const c of concurrency) for (const name of ['success-nonstream', 'success-stream']) gateway('openai', 'sqlite', 'local', 'memory', c, name);
  for (const protocol of ['responses', 'anthropic', 'gemini']) for (const name of ['success-nonstream', 'success-stream']) gateway(protocol, 'sqlite', 'local', 'memory', 8, name);
  for (const [db, store, admission] of [['postgres', 'local', 'memory'], ['sqlite', 'local', 'redis'], ['sqlite', 's3', 'memory']]) for (const name of ['success-nonstream', 'success-stream']) gateway('openai', db, store, admission, 8, name);
  for (const name of ['upstream-error', 'client-cancel']) gateway('openai', 'sqlite', 'local', 'memory', 8, name);
  const pages = { home: ['enter'], records: ['enter', 'filter', 'page', 'detail'], 'admin-statistics': ['enter', 'component', 'group', 'sort', 'analysis'], 'self-statistics': ['enter', 'model', 'key', 'reset'] };
  for (const viewport of ['1440x1000', '390x844']) for (const [page, actions] of Object.entries(pages)) for (const action of actions) {
    add('frontend', `viewport-${viewport}/${page}.${action}`, { viewport, page, action, db: 'sqlite', count: 10000, store: 'local', admission: 'memory' }, { kind: 'dom-action', warmup: 5, samples: 30, operations: 1 });
  }
  result.sort((a, b) => a.id < b.id ? -1 : a.id > b.id ? 1 : 0);
  if (new Set(result.map(x => x.id)).size !== result.length) throw new Error('duplicate scenario ID');
  return result;
}

export function parseArgs(args) {
  const value = { group: 'all', check: false, output: null };
  const seen = new Set();
  for (let i = 0; i < args.length; i++) {
    const arg = args[i];
    if (!['--group', '--check', '--output'].includes(arg) || seen.has(arg)) throw new Error(`invalid or repeated argument: ${arg}`);
    seen.add(arg);
    if (arg === '--check') value.check = true;
    else {
      const next = args[++i];
      if (!next || next.startsWith('--')) throw new Error(`missing value: ${arg}`);
      value[arg.slice(2)] = next;
    }
  }
  if (value.group !== 'all' && !groups.includes(value.group)) throw new Error(`unknown group: ${value.group}`);
  if (!value.output) throw new Error('--output is required');
  value.output = resolve(value.output);
  const rel = relative(root, value.output);
  if (!rel || rel.startsWith('..') || isAbsolute(rel)) throw new Error('output must be a child of this repository');
  const under = directory => value.output === directory || value.output.startsWith(`${directory}/`);
  if (value.check && !under(join(root, '.tmp/benchmark-check'))) throw new Error('check output must be under .tmp/benchmark-check/');
  if (!value.check && !under(join(root, '.tmp/benchmark-runs'))) throw new Error('baseline output must be under .tmp/benchmark-runs/');
  return value;
}

export function jobsFor(selected) {
  const jobs = new Map();
  for (const scenario of selected) {
    const p = scenario.parameters;
    const key = scenario.group === 'transform' ? 'transform' : scenario.group === 'pricing-evidence' && p.action === 'rating' ? 'rating' : scenario.group === 'records-statistics' ? `records-${p.db}-${p.count}` : scenario.group === 'frontend' ? `frontend-${p.viewport}` : scenario.id.replaceAll('/', '_');
    if (!jobs.has(key)) jobs.set(key, { key, group: scenario.group, scenarios: [] });
    jobs.get(key).scenarios.push(scenario);
  }
  return [...jobs.values()];
}

export async function atomicJson(path, value) {
  await mkdir(dirname(path), { recursive: true });
  await writeFile(`${path}.tmp`, `${JSON.stringify(value, null, 2)}\n`, { mode: 0o600 });
  await rename(`${path}.tmp`, path);
}

export function validateSampling(scene, result, check) {
  const recipe = scene.sampling;
  const samples = result.samples ?? result.rounds?.flatMap(round => round.samples ?? []) ?? [];
  const total = check ? 1 : recipe.kind === 'read' ? 34 : recipe.kind === 'operation' ? 3300 : 35;
  if (samples.length !== total) throw new Error(`invalid sample count: ${scene.id}`);
  const phases = check ? { sample: 1 } : recipe.kind === 'read' ? { first_read: 1, warmup: 3, sample: 30 } : recipe.kind === 'operation' ? { warmup: 300, sample: 3000 } : { warmup: 5, sample: 30 };
  for (const [phase, count] of Object.entries(phases)) if (samples.filter(sample => sample.phase === phase).length !== count) throw new Error(`invalid sample phases: ${scene.id}`);
  for (const sample of samples) {
    const elapsed = sample[recipe.kind === 'dom-action' ? 'elapsed_ms' : 'elapsed_ns'];
    if (typeof elapsed !== 'number' || !Number.isFinite(elapsed) || elapsed < 0) throw new Error(`invalid sample duration: ${scene.id}`);
    if (recipe.kind !== 'dom-action' && sample.operations !== (check ? 1 : recipe.operations)) throw new Error(`invalid operation count: ${scene.id}`);
  }
  if (recipe.kind === 'operation') for (let round = 0; round < (check ? 1 : 3); round++) {
    const actual = samples.filter(sample => sample.round === round);
    if (actual.length !== (check ? 1 : 1100) || actual.filter(sample => sample.phase === 'sample').length !== (check ? 1 : 1000)) throw new Error(`invalid round samples: ${scene.id}`);
  }
}

async function command(program, args, options = {}) {
  return new Promise((resolveCommand, reject) => {
    const child = spawn(program, args, { cwd: root, env: process.env, ...options, stdio: ['ignore', 'pipe', 'pipe'] });
    let stdout = ''; let stderr = '';
    child.stdout.on('data', chunk => { stdout += chunk; });
    child.stderr.on('data', chunk => { stderr += chunk; });
    child.once('error', reject);
    child.once('close', (code, signal) => resolveCommand({ code, signal, stdout, stderr }));
  });
}

export async function compileBenchmark(log, execute = command) {
  const build = await execute('cargo', ['bench', '--locked', '-p', 'cyder-api', '--features', 'test-support', '--bench', 'baseline', '--no-run', '--message-format=json']);
  await writeFile(log, build.stderr);
  if (build.code !== 0) throw new Error('release benchmark build failed; see build.stderr.log');
  const artifacts = build.stdout.split('\n').flatMap(line => { try { const x = JSON.parse(line); return x.reason === 'compiler-artifact' && x.target.name === 'baseline' && x.executable ? [x] : []; } catch { return []; } });
  const artifact = artifacts.at(-1);
  if (!artifact) throw new Error('cargo did not report the baseline executable');
  return artifact;
}

export function checkShard(scene) {
  const p = scene.parameters;
  return scene.group === 'records-statistics' && p.db === 'postgres' && p.count === 50000 ? 'postgres-50000' : 'remaining';
}

export async function saveManifest(output, runRoot, manifest, all) {
  const runId = manifest.run_id;
  const selected = manifest.scenarios;
  const manifestPath = join(runRoot, 'manifest.json');
  await atomicJson(manifestPath, manifest);
  await atomicJson(join(output, 'latest-run.json'), { run_id: runId, run_kind: manifest.run_kind, manifest: relative(output, manifestPath), status: manifest.status });
  let previous;
  try { previous = JSON.parse(await readFile(join(output, 'manifest.json'), 'utf8')); } catch { previous = null; }
  const catalogHash = createHash('sha256').update(JSON.stringify(all)).digest('hex');
  const compatible = previous?.run_kind === manifest.run_kind && previous.scenario_sha256 === catalogHash && (!manifest.source || previous.source_code_sha256 === manifest.source.worktree_code_sha256);
  const states = new Map(compatible ? previous.scenarios?.map(x => [x.id, x]) : []);
  const groupStates = new Map(compatible ? previous.groups?.map(x => [x.group, x]) : []);
  for (const scenario of manifest.scenarios) states.set(scenario.id, { id: scenario.id, group: scenario.group, status: scenario.status, run_id: runId, manifest: relative(output, manifestPath), result: scenario.result ? relative(output, join(runRoot, scenario.result)) : null });
  for (const group of new Set(selected.map(x => x.group))) {
    const items = manifest.scenarios.filter(x => x.group === group);
    const jobs = manifest.jobs.filter(x => x.group === group);
    const expectedJobs = jobsFor(selected.filter(x => x.group === group)).length;
    const status = items.every(x => x.status === 'completed') && jobs.length === expectedJobs && jobs.every(x => x.exit_code === 0 && !x.signal) ? 'completed' : manifest.status;
    const groupPath = join(output, group, runId, 'manifest.json');
    if (groupPath !== manifestPath) await atomicJson(groupPath, { ...manifest, group, expected_ids: items.map(x => x.id), scenarios: items.map(x => ({ ...x, result: x.result ? relative(dirname(groupPath), join(runRoot, x.result)) : null })), jobs: jobs.map(x => ({ ...x, results: relative(dirname(groupPath), join(runRoot, x.results)) })), status });
    await atomicJson(join(output, group, 'latest-run.json'), { run_id: runId, run_kind: manifest.run_kind, status, manifest: relative(join(output, group), groupPath) });
    groupStates.set(group, { group, status, run_id: runId, manifest: relative(output, groupPath) });
  }
  const collected = all.map(x => states.get(x.id) ?? { id: x.id, group: x.group, status: 'not_completed', manifest: null, result: null });
  const collectedGroups = groups.map(group => groupStates.get(group) ?? { group, status: 'not_completed', manifest: null });
  await atomicJson(join(output, 'manifest.json'), { run_kind: manifest.run_kind, source_code_sha256: manifest.source?.worktree_code_sha256 ?? previous?.source_code_sha256 ?? null, scenario_sha256: catalogHash, expected_ids: all.map(x => x.id), status: collectedGroups.every(x => x.status === 'completed') ? 'completed' : 'incomplete', groups: collectedGroups, scenarios: collected });
}

export async function run(options, hooks = {}) {
  const all = scenarios();
  const selected = all.filter(x => (options.group === 'all' || x.group === options.group) && (!options.shard || checkShard(x) === options.shard));
  const runId = options.runId ?? `${new Date().toISOString().replaceAll(/[:.]/g, '-')}-${randomUUID().slice(0, 8)}`;
  const runRoot = join(options.output, options.group === 'all' ? 'runs' : options.group, runId);
  const started = Date.now();
  // Validate existing ancestors before mkdir can follow an output symlink.
  let ancestor = options.output;
  while (true) {
    try { if (await realpath(ancestor) !== ancestor) throw new Error('output must not traverse a symlink'); break; }
    catch (error) { if (error.code !== 'ENOENT') throw error; ancestor = dirname(ancestor); }
  }
  await mkdir(runRoot, { recursive: true, mode: 0o700 });
  if (await realpath(options.output) !== options.output) throw new Error('output must not traverse a symlink');
  const execute = hooks.command ?? command;
  const manifest = {
    run_id: runId, run_kind: options.check ? 'check' : 'baseline', group: options.group,
    started_at: new Date(started).toISOString(), status: 'preparing',
    anchor_ms: options.anchorMs ?? Math.floor(started / 1000) * 1000,
    source: null, resources: {}, environment: { os: `${platform()} ${release()}`, cpu: cpus()[0]?.model ?? null, logical_cpus: cpus().length, ram_bytes: totalmem(), node: process.version, profile: 'release', timezone: 'Asia/Shanghai' },
    measurement_limits: { million_scale: 'SKIPPED_NOT_REQUIRED', historical_comparison: false, performance_thresholds: false, missing_metrics: null, frontend_completion: 'DOM; not screen paint' },
    expected_ids: selected.map(x => x.id),
    scenarios: selected.map(x => ({ ...x, status: 'not_completed', result: null })), jobs: [],
  };
  const manifestPath = join(runRoot, options.shard ? options.shard + '.json' : 'manifest.json');
  const save = () => options.shard ? atomicJson(manifestPath, manifest) : saveManifest(options.output, runRoot, manifest, all);
  await save();
  try {
    const git = await execute('git', ['rev-parse', 'HEAD']);
    if (git.code !== 0) throw new Error('git source identity unavailable');
    const dirty = await execute('git', ['status', '--porcelain', '--untracked-files=normal']);
    if (dirty.code !== 0) throw new Error('git dirty state unavailable');
    const contract = await readFile(join(root, 'benchmarks/contract.md'));
    const listing = await execute('git', ['ls-files', '--cached', '--others', '--exclude-standard', '-z']);
    if (listing.code !== 0) throw new Error('source file identity unavailable');
    const paths = [...new Set(listing.stdout.split('\0'))].filter(path => /^(?:Cargo\.(?:toml|lock)$|crates\/|server\/|front\/(?:src\/|public\/|build\/|tests\/browser\/helpers\/|package(?:-lock)?\.json$|[^/]*config[^/]*$|index\.html$)|scripts\/benchmark\/|benchmarks\/contract\.md$)/.test(path)).sort();
    const sourceHash = createHash('sha256'); let hashedFiles = 0;
    for (const path of paths) { try { const bytes = await readFile(join(root, path)); sourceHash.update(path).update('\0').update(bytes); hashedFiles++; } catch (error) { if (error.code !== 'ENOENT') throw error; } }
    manifest.environment.release_profile = { opt_level: 3, debug: false, harness: false, features: ['test-support'], command: 'cargo bench --locked -p cyder-api --features test-support --bench baseline --no-run' };
    manifest.source = { commit: git.stdout.trim(), dirty: Boolean(dirty.stdout.trim()), worktree_code_sha256: sourceHash.digest('hex'), hashed_source_files: hashedFiles, contract_sha256: createHash('sha256').update(contract).digest('hex'), scenario_sha256: createHash('sha256').update(JSON.stringify(all)).digest('hex') };
    if (options.prebuilt) Object.assign(manifest.environment, options.prebuilt.toolchain);
    for (const program of [...(options.prebuilt ? [] : ['rustc', 'cargo']), ...(selected.some(x => x.parameters.db === 'postgres' || x.parameters.backend === 'postgres' || x.parameters.admission === 'redis' || x.parameters.backend === 'redis' || x.parameters.store === 's3') ? ['docker'] : [])]) {
      const probe = await execute(program, ['--version']);
      if (probe.code !== 0) throw new Error(`missing dependency: ${program}`);
      manifest.environment[program] = probe.stdout.trim();
    }
    for (const [needed, variable] of [
      [selected.some(x => x.parameters.db === 'postgres' || x.parameters.backend === 'postgres'), 'CYDER_TEST_POSTGRES_URL'],
      [selected.some(x => x.parameters.admission === 'redis' || x.parameters.backend === 'redis'), 'CYDER_TEST_REDIS_URL'],
      [selected.some(x => x.parameters.store === 's3'), 'CYDER_S3_CONFORMANCE_ENDPOINT'],
      [selected.some(x => x.parameters.store === 's3'), 'CYDER_S3_CONFORMANCE_ACCESS_KEY_ID'],
      [selected.some(x => x.parameters.store === 's3'), 'CYDER_S3_CONFORMANCE_SECRET_ACCESS_KEY'],
    ]) if (needed && !process.env[variable]) throw new Error(`missing isolated resource: ${variable}`);
    for (const [name, variable, defaultPort] of [['postgres', 'CYDER_TEST_POSTGRES_URL', 5432], ['redis', 'CYDER_TEST_REDIS_URL', 6379], ['minio', 'CYDER_S3_CONFORMANCE_ENDPOINT', 9000]]) {
      if (!process.env[variable]) continue;
      const url = new URL(process.env[variable]);
      if (!['127.0.0.1', 'localhost', '[::1]'].includes(url.hostname)) throw new Error('benchmark resources must be loopback fixtures');
      if (name === 'redis' && url.pathname !== '/15') throw new Error('benchmark Redis requires isolated database 15');
      const containers = await execute('docker', ['ps', '--filter', `publish=${url.port || defaultPort}`, '--format', '{{.ID}}']);
      const ids = containers.stdout.trim().split('\n').filter(id => /^[a-f0-9]{12,64}$/.test(id));
      const format = '{"container_id":"{{.Id}}","image_id":"{{.Image}}","image":"{{.Config.Image}}","memory_limit_bytes":{{.HostConfig.Memory}},"nano_cpu_limit":{{.HostConfig.NanoCpus}},"pids_limit":{{json .HostConfig.PidsLimit}},"tmpfs":{{json .HostConfig.Tmpfs}}}';
      let metadata = null;
      if (containers.code === 0 && ids.length === 1) {
        const inspect = await execute('docker', ['inspect', '--format', format, ids[0]]);
        try { if (inspect.code === 0) metadata = JSON.parse(inspect.stdout); } catch {}
      }
      manifest.resources[name] = { container: metadata, database_process_peak_memory: null, note: metadata ? 'Zero container limits mean Docker imposes no explicit limit; they are not measured resource use.' : 'No unique Docker container could be attributed to the loopback port.' };
    }
    const buildStart = Date.now();
    const artifact = options.prebuilt ?? await compileBenchmark(join(runRoot, 'build.stderr.log'), execute);
    const executable = artifact.executable;
    manifest.environment.cargo_artifact_profile = artifact.profile ?? null;
    if (!hooks.command) {
      const binary = await readFile(executable);
      manifest.build = { executable_sha256: createHash('sha256').update(binary).digest('hex'), executable_bytes: binary.length };
      if (options.prebuilt && manifest.build.executable_sha256 !== options.prebuilt.sha256) throw new Error('prebuilt executable digest mismatch');
    }
    if (!options.prebuilt) manifest.build_ms = Date.now() - buildStart;
    if (selected.some(x => x.group === 'frontend')) {
      const built = await execute('npm', ['--prefix', 'front', 'run', 'build']);
      await writeFile(join(runRoot, 'frontend-build.log'), built.stdout + built.stderr);
      if (built.code !== 0) throw new Error('frontend production build failed');
    }
    manifest.status = 'running'; await save();
    for (const job of jobsFor(selected)) {
      const directory = join(options.output, job.group, runId, job.key); await mkdir(directory, { recursive: true });
      if (await realpath(directory) !== directory) throw new Error('job output must not traverse a symlink');
      await mkdir(join(root, '.tmp'), { recursive: true, mode: 0o700 });
      const privateRoot = await mkdtemp(join(root, '.tmp', 'benchmark-private-'));
      const input = { ...job, run_kind: manifest.run_kind, output: directory, private_root: privateRoot, anchor_ms: manifest.anchor_ms, timezone: 'Asia/Shanghai' };
      const inputPath = join(directory, 'input.json'); await atomicJson(inputPath, input);
      const jobStart = Date.now();
      let execution;
      try {
        execution = await (hooks.job ?? (async () => job.group === 'frontend'
          ? command('node', ['scripts/benchmark/frontend.mjs', executable, inputPath])
          : command(executable, ['--job', inputPath]))) (job, inputPath);
      } finally { await rm(privateRoot, { recursive: true, force: true }); }
      // Child diagnostics may include library connection errors. Only sanitized result JSON is retained.
      const resultPath = join(directory, 'results.json');
      let results;
      try { results = JSON.parse(await readFile(resultPath, 'utf8')); }
      catch {
        results = { scenarios: [], failure: { kind: 'missing_result', exit_code: execution.code, signal: execution.signal } };
        await atomicJson(resultPath, results);
      }
      let journal = [];
      try { journal = (await readFile(join(directory, 'active-samples.jsonl'), 'utf8')).split('\n').flatMap(line => { try { return [JSON.parse(line)]; } catch { return []; } }); } catch {}
      for (const scene of job.scenarios) {
        if (results.scenarios.some(result => result.id === scene.id)) continue;
        const samples = journal.filter(entry => entry.id === scene.id).map(entry => entry.sample);
        if (samples.length) results.scenarios.push({ id: scene.id, status: execution.signal ? 'cancelled' : 'failed', samples, failure: { kind: 'interrupted_partial_samples' } });
      }
      if (journal.length) await atomicJson(resultPath, results);
      const expected = new Set(job.scenarios.map(x => x.id));
      if (!Array.isArray(results.scenarios) || results.scenarios.some(x => !expected.delete(x.id))) throw new Error(`invalid or duplicate child results: ${job.key}`);
      for (const result of results.scenarios) if (result.status === 'completed') validateSampling(job.scenarios.find(scene => scene.id === result.id), result, options.check);
      for (const scenario of job.scenarios) {
        const item = manifest.scenarios.find(x => x.id === scenario.id);
        const actual = results.scenarios.find(x => x.id === scenario.id);
        item.status = actual?.status ?? (execution.signal ? 'cancelled' : execution.code ? 'failed' : 'not_completed');
        item.result = relative(runRoot, resultPath);
        if (!actual) item.failure = results.failure ?? { kind: 'missing_scenario', exit_code: execution.code };
      }
      manifest.jobs.push({ key: job.key, group: job.group, elapsed_ms: Date.now() - jobStart, exit_code: execution.code, signal: execution.signal, results: relative(runRoot, resultPath) });
      await save();
      process.stdout.write(`${job.key}: ${execution.code === 0 ? 'finished' : 'failed'}\n`);
    }
    manifest.status = manifest.scenarios.every(x => x.status === 'completed') && manifest.jobs.every(x => x.exit_code === 0 && !x.signal) ? 'completed' : 'incomplete';
  } catch (error) {
    manifest.status = 'failed';
    // Errors here contain our own labels, never child stderr or connection strings.
    manifest.failure = { message: String(error.message).replace(/(?:postgres|redis|https?):\/\/\S+/g, '[redacted resource]') };
  } finally {
    manifest.elapsed_ms = Date.now() - started;
    manifest.finished_at = new Date().toISOString();
    await save();
  }
  return { manifest, manifestPath, exitCode: manifest.status === 'completed' ? 0 : 1 };
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    const result = await run(parseArgs(process.argv.slice(2)));
    process.stdout.write(`${relative(root, result.manifestPath)}: ${result.manifest.status}\n`);
    process.exitCode = result.exitCode;
  } catch (error) { process.stderr.write(`${error.message}\n`); process.exitCode = 2; }
}
