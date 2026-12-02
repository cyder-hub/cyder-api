import test from 'node:test';
import assert from 'node:assert/strict';
import { access, mkdtemp, readFile, readdir, mkdir, symlink, rm, writeFile } from 'node:fs/promises';
import { join, relative } from 'node:path';
import { root, scenarios, jobsFor, parseArgs, run, atomicJson, checkShard } from '../../scripts/benchmark/run.mjs';
import { verify } from '../../scripts/benchmark/ci.mjs';
import { createHash } from 'node:crypto';
import { execFileSync } from 'node:child_process';
import { differences } from '../../scripts/benchmark/frontend.mjs';
import { pathToFileURL } from 'node:url';

test('browser processing deltas require one document and a monotonic counter', () => {
  assert.equal(differences({NavigationStart:1,TaskDuration:.1},{NavigationStart:2,TaskDuration:.2}).TaskDuration,null);
  assert.equal(differences({NavigationStart:1,TaskDuration:.2},{NavigationStart:1,TaskDuration:.1}).TaskDuration,null);
  assert.ok(Math.abs(differences({NavigationStart:1,TaskDuration:.1},{NavigationStart:1,TaskDuration:.2}).TaskDuration-100)<1e-9);
  assert.equal(differences({},{TaskDuration:.2}).TaskDuration,null);
});

test('benchmark recipes produce the closed 315-scenario union with fixed operation counts', () => {
  const first = scenarios();
  assert.deepEqual(first, scenarios());
  assert.equal(first.length, 315);
  assert.equal(new Set(first.map(s => s.id)).size, 315);
  assert.deepEqual(Object.fromEntries(['transform', 'pricing-evidence', 'records-statistics', 'wallet-admission', 'gateway-artifact', 'frontend'].map(g => [g, first.filter(s => s.group === g).length])), {
    transform: 45, 'pricing-evidence': 60, 'records-statistics': 132, 'wallet-admission': 30, 'gateway-artifact': 20, frontend: 28,
  });
  const ids = new Set(first.map(s => s.id));
  assert.ok(ids.has('records-statistics/db-postgres/n-50000/records.detail.tools-8'));
  assert.ok(!ids.has('records-statistics/db-postgres/n-50000/records.filter.error'));
  assert.ok(ids.has('gateway-artifact/openai/db-sqlite/store-s3/admission-memory/c-8/success-stream'));
  assert.ok(!ids.has('gateway-artifact/gemini/db-postgres/store-s3/admission-redis/c-32/client-cancel'));
  for (const s of first) {
    assert.ok(!s.id.includes('check') && !s.id.includes('anchor') && !s.id.includes('1000000'));
    if (s.sampling.kind === 'operation') assert.deepEqual(s.sampling, { kind: 'operation', rounds: 3, warmup: 100, samples: 1000, operations: 1 });
    if (s.sampling.kind === 'read') assert.deepEqual(s.sampling, { kind: 'read', first_read: true, warmup: 3, samples: 30, operations: 1 });
  }
  assert.equal(jobsFor(first).flatMap(j => j.scenarios).length, 315);
  for (const job of jobsFor(first)) {
    if (job.group === 'records-statistics') assert.equal(new Set(job.scenarios.map(s => `${s.parameters.db}/${s.parameters.count}`)).size, 1);
  }
});

test('benchmark arguments reject unknown groups, repeated flags and cross-kind output paths', () => {
  const check = relative(process.cwd(), join(root, '.tmp/benchmark-check'));
  const baseline = relative(process.cwd(), join(root, '.tmp/benchmark-runs'));
  for (const args of [[], ['--group', 'typo', '--output', check, '--check'], ['--check', '--check', '--output', check], ['--check', '--output', baseline], ['--output', check], ['--check', '--output', join(root, '..')], ['--output', baseline, '--extra'], ['--group', '--check', '--output', check]]) assert.throws(() => parseArgs(args));
  assert.equal(parseArgs(['--check', '--output', check]).check, true);
  assert.equal(parseArgs(['--group', 'transform', '--output', baseline]).group, 'transform');
  for (const output of ['target/benchmark-check', 'benchmarks/baseline', '.tmp/connection-examples']) {
    assert.throws(() => parseArgs(['--check', '--output', join(root, output)]));
    assert.throws(() => parseArgs(['--output', join(root, output)]));
  }
});

async function temporaryRun(callback) {
  await mkdir(join(root, '.tmp'), { recursive: true });
  const directory = await mkdtemp(join(root, '.tmp/benchmark-runner-test-'));
  try { return await callback(directory); } finally { await rm(directory, { recursive: true, force: true }); }
}
test('CI joins only the two matching checks and requires each raw sample', async () => temporaryRun(async output => {
  const all = scenarios(), runId = 'ci-42-1', anchor = 1700000000000, digest = '1'.repeat(64);
  const source = { commit: 'abc', dirty: false, scenario_sha256: createHash('sha256').update(JSON.stringify(all)).digest('hex') };
  const runRoot = join(output, 'runs', runId);
  let firstRaw;
  for (const shard of ['postgres-50000', 'remaining']) {
    const selected = all.filter(s => checkShard(s) === shard);
    assert.equal(selected.length, shard === 'remaining' ? 305 : 10);
    const manifest = { run_id: runId, run_kind: 'check', anchor_ms: anchor, source, build: { executable_sha256: digest },
      started_at: new Date(anchor).toISOString(), finished_at: new Date(anchor + 1000).toISOString(),
      status: 'completed', expected_ids: selected.map(s => s.id), scenarios: [], jobs: [] };
    for (const job of jobsFor(selected)) {
      const path = join(output, job.group, runId, job.key, 'results.json');
      firstRaw ??= path;
      const results = relative(runRoot, path);
      manifest.jobs.push({ key: job.key, group: job.group, results, exit_code: 0 });
      await atomicJson(path, { scenarios: job.scenarios.map(s => ({ id: s.id, status: 'completed',
        samples: [{ phase: 'sample', operations: 1, round: 0, elapsed_ms: 1, elapsed_ns: 1 }] })) });
      for (const s of job.scenarios) manifest.scenarios.push({ id: s.id, status: 'completed', result: results });
    }
    manifest.scenarios.sort((a, b) => a.id < b.id ? -1 : 1);
    await atomicJson(join(runRoot, shard + '.json'), manifest);
  }
  assert.equal(await verify(output, runId, anchor, 'abc', digest), true);
  const merged = JSON.parse(await readFile(join(output, 'manifest.json')));
  assert.equal(merged.status, 'completed');
  assert.equal(merged.groups.length, 6);
  for (const item of merged.scenarios) await access(join(output, item.result));
  const raw = JSON.parse(await readFile(firstRaw));
  raw.scenarios.pop();
  await atomicJson(firstRaw, raw);
  assert.equal(await verify(output, runId, anchor, 'abc', digest), false);
  assert.equal(JSON.parse(await readFile(join(output, 'manifest.json'))).status, 'incomplete');
  const file = join(runRoot, 'remaining.json'), remaining = JSON.parse(await readFile(file));
  remaining.scenarios[1] = remaining.scenarios[0];
  await atomicJson(file, remaining);
  await verify(output, runId, anchor, 'abc', digest);
  assert.match(JSON.parse(await readFile(join(runRoot, 'manifest.json'))).failures.remaining, /duplicate/);
}));

test('CI build entry point packages the Cargo executable and its digest', async () => temporaryRun(async directory => {
  const executable = join(directory, 'fake-baseline');
  await writeFile(executable, 'synthetic release binary');
  const cargo = join(directory, 'cargo');
  await writeFile(cargo, '#!/bin/sh\nif [ "$1" = "--version" ]; then echo fixture-toolchain; else echo "$FIXTURE_ARTIFACT"; fi\n', { mode: 0o700 });
  await symlink(cargo, join(directory, 'rustc'));
  const fixture = { reason: 'compiler-artifact', target: { name: 'baseline' }, executable, profile: { opt_level: '3' } };
  execFileSync(process.execPath, [join(root, 'scripts/benchmark/ci.mjs'), 'build'], {
    env: { ...process.env, RUNNER_TEMP: directory, PATH: directory + ':' + process.env.PATH, FIXTURE_ARTIFACT: JSON.stringify(fixture) },
  });
  const build = JSON.parse(await readFile(join(directory, 'benchmark-bin/build.json')));
  assert.deepEqual(build.profile, fixture.profile);
  assert.equal(build.sha256, createHash('sha256').update(await readFile(join(directory, 'benchmark-bin/baseline'))).digest('hex'));
}));

function commandStub({ missing = false } = {}) {
  return async (program, args) => {
    const command = [program, ...args].join(' ');
    if (missing && command.includes('rustc')) return { code: 127, stdout: '', stderr: 'dependency missing' };
    if (command.includes('rev-parse')) return { code: 0, stdout: 'synthetic-commit\n', stderr: '' };
    if (command.includes('status')) return { code: 0, stdout: ' M synthetic\n', stderr: '' };
    if (command.includes('cargo bench')) return { code: 0, stdout: JSON.stringify({ reason: 'compiler-artifact', target: { name: 'baseline' }, executable: '/synthetic/test-only-benchmark' }), stderr: '' };
    return { code: 0, stdout: 'synthetic test tool', stderr: '' };
  };
}

test('benchmark dependency failure retains the full selected manifest and never launches a workload', async () => temporaryRun(async output => {
  const result = await run({ group: 'transform', check: true, output }, { command: commandStub({ missing: true }), job: () => assert.fail('workload must not launch') });
  assert.equal(result.exitCode, 1);
  const saved = JSON.parse(await readFile(result.manifestPath, 'utf8'));
  assert.equal(saved.run_kind, 'check'); assert.equal(saved.status, 'failed');
  assert.equal(saved.expected_ids.length, 45);
  assert.ok(saved.scenarios.every(x => x.status === 'not_completed'));
  assert.match(saved.failure.message, /missing dependency: rustc/);
}));

test('benchmark retains partial samples and failed or missing scenario states without inventing completions', async () => temporaryRun(async output => {
  const result = await run({ group: 'transform', check: true, output }, {
    command: commandStub(),
    job: async (job, inputPath) => {
      const input = JSON.parse(await readFile(inputPath, 'utf8'));
      assert.equal(input.run_kind, 'check');
      assert.equal(input.scenarios.length, 45);
      await atomicJson(join(input.output, 'results.json'), { scenarios: [{ id: job.scenarios[0].id, status: 'completed', samples: [{ phase: 'sample', status: 'success', elapsed_ns: 123, operations: 1 }] }] });
      return { code: 1, signal: null };
    },
  });
  assert.equal(result.exitCode, 1); assert.equal(result.manifest.status, 'incomplete');
  assert.equal(result.manifest.scenarios.filter(x => x.status === 'completed').length, 1);
  assert.equal(result.manifest.scenarios.filter(x => x.status === 'failed').length, 44);
  const raw = JSON.parse(await readFile(join(result.manifestPath, '..', result.manifest.scenarios[0].result), 'utf8'));
  assert.equal(raw.scenarios[0].samples[0].elapsed_ns, 123);
}));

test('benchmark writes a missing-result failure artifact even when a child exits before JSON output', async () => temporaryRun(async output => {
  const result = await run({ group: 'transform', check: true, output }, { command: commandStub(), job: async () => ({ code: null, signal: 'SIGTERM' }) });
  assert.equal(result.exitCode, 1);
  assert.ok(result.manifest.scenarios.every(x => x.status === 'cancelled'));
  const raw = JSON.parse(await readFile(join(result.manifestPath, '..', result.manifest.scenarios[0].result), 'utf8'));
  assert.equal(raw.failure.kind, 'missing_result');
}));

test('benchmark removes its private job directory after a launch error and retains unselected scenario states', async () => temporaryRun(async output => {
  let privateRoot;
  let inputAnchor;
  const result = await run({ group: 'transform', check: true, output }, {
    command: commandStub(),
    job: async (_job, inputPath) => {
      const input = JSON.parse(await readFile(inputPath, 'utf8'));
      privateRoot = input.private_root;
      inputAnchor = input.anchor_ms;
      assert.ok(inputAnchor > 0 && inputAnchor % 1000 === 0 && inputAnchor <= Date.now());
      await writeFile(join(privateRoot, 'synthetic-private-canary'), 'synthetic');
      throw new Error('synthetic launch error');
    },
  });
  assert.equal(result.exitCode, 1);
  assert.equal(result.manifest.anchor_ms, inputAnchor);
  await assert.rejects(access(privateRoot), { code: 'ENOENT' });
  const index = JSON.parse(await readFile(join(output, 'manifest.json'), 'utf8'));
  assert.equal(index.expected_ids.length, 315);
  assert.ok(index.scenarios.every(x => x.status === 'not_completed'));
  assert.equal(result.manifest.failure.message, 'synthetic launch error');
}));


test('benchmark rejects a completed label without the required raw samples', async () => temporaryRun(async output => {
  const result = await run({ group: 'transform', check: true, output }, {
    command: commandStub(),
    job: async (job, inputPath) => {
      const input = JSON.parse(await readFile(inputPath, 'utf8'));
      await atomicJson(join(input.output, 'results.json'), { scenarios: [{ id: job.scenarios[0].id, status: 'completed', samples: [] }] });
      return { code: 0, signal: null };
    },
  });
  assert.equal(result.exitCode, 1);
  assert.match(result.manifest.failure.message, /invalid sample count/);
  assert.ok(result.manifest.scenarios.every(scene => scene.status === 'not_completed'));
}));


test('benchmark retains the native sample journal after termination before result JSON', async () => temporaryRun(async output => {
  const result = await run({ group: 'transform', check: true, output }, {
    command: commandStub(),
    job: async (job, inputPath) => {
      const input = JSON.parse(await readFile(inputPath, 'utf8'));
      await writeFile(join(input.output, 'active-samples.jsonl'), JSON.stringify({id:job.scenarios[0].id,sample:{phase:'sample',status:'success',operations:1,elapsed_ns:123}})+'\n'+'{"truncated":');
      return {code:null,signal:'SIGTERM'};
    },
  });
  assert.equal(result.exitCode,1);
  const scene=result.manifest.scenarios[0];assert.equal(scene.status,'cancelled');
  const raw=JSON.parse(await readFile(join(result.manifestPath,'..',scene.result),'utf8'));
  assert.equal(raw.scenarios[0].samples[0].elapsed_ns,123);
  assert.equal(raw.scenarios[0].failure.kind,'interrupted_partial_samples');
}));


test('benchmark rejects an output symlink before creating anything in its target', async () => temporaryRun(async directory => {
  const target=join(directory,'unmodified-target');await mkdir(target);
  const link=join(directory,'output-link');await symlink(target,link);
  await assert.rejects(run({group:'transform',check:true,output:join(link,'nested')},{command:commandStub()}),/symlink/);
  assert.deepEqual(await readdir(target),[]);
}));

test('benchmark source snapshot runs without ignored task documents', async () => temporaryRun(async directory => {
  for (const file of ['scripts/benchmark/run.mjs', 'benchmarks/contract.md']) {
    const destination = join(directory, file);
    await mkdir(join(destination, '..'), { recursive: true });
    await writeFile(destination, await readFile(join(root, file)));
  }
  await assert.rejects(access(join(directory, 'task')));
  const isolated = await import(pathToFileURL(join(directory, 'scripts/benchmark/run.mjs')).href);
  const result = await isolated.run({ group: 'transform', check: true, output: join(directory, '.tmp/benchmark-check') }, {
    command: commandStub({ missing: true }), job: () => assert.fail('missing rustc must prevent workloads'),
  });
  assert.equal(result.manifest.failure.message, 'missing dependency: rustc');
  assert.match(result.manifest.source.contract_sha256, /^[0-9a-f]{64}$/);
}));
