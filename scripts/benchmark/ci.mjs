import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { copyFile, mkdir, readFile } from 'node:fs/promises';
import { join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { atomicJson, checkShard, compileBenchmark, jobsFor, root, run, saveManifest, scenarios, validateSampling } from './run.mjs';

const shards = ['postgres-50000', 'remaining'];
const json = async file => JSON.parse(await readFile(file, 'utf8'));
const sha256 = bytes => createHash('sha256').update(bytes).digest('hex');
const version = program => execFileSync(program, ['--version'], { encoding: 'utf8' }).trim();

async function build(directory) {
  await mkdir(directory, { recursive: true });
  const artifact = await compileBenchmark(join(directory, 'build.stderr.log'));
  await copyFile(artifact.executable, join(directory, 'baseline'));
  await atomicJson(join(directory, 'build.json'), {
    sha256: sha256(await readFile(artifact.executable)), profile: artifact.profile,
    toolchain: { rustc: version('rustc'), cargo: version('cargo') },
  });
}

export async function verify(output, runId, anchorMs, commit, digest) {
  const runRoot = join(output, 'runs', runId);
  const all = scenarios();
  const catalogHash = sha256(JSON.stringify(all));
  const manifest = {
    run_id: runId, group: 'all', run_kind: 'check', anchor_ms: anchorMs, status: 'incomplete',
    source: null, build: { executable_sha256: digest }, workers: {}, jobs: [], failures: {},
    expected_ids: all.map(s => s.id), scenarios: all.map(s => ({ ...s, status: 'not_completed', result: null })),
  };
  const byId = new Map(manifest.scenarios.map(s => [s.id, s]));
  for (const shard of shards) {
    try {
      const worker = await json(join(runRoot, shard + '.json'));
      const selected = all.filter(s => checkShard(s) === shard);
      const expected = selected.map(s => s.id);
      assert.equal(worker.run_kind, 'check');
      assert.equal(worker.run_id, runId);
      assert.equal(worker.anchor_ms, anchorMs);
      assert.equal(worker.source.commit, commit);
      assert.equal(worker.source.dirty, false);
      assert.equal(worker.source.scenario_sha256, catalogHash);
      assert.equal(worker.build.executable_sha256, digest);
      if (manifest.source) assert.deepEqual(worker.source, manifest.source);
      manifest.source = worker.source;
      manifest.workers[shard] = { manifest: shard + '.json', environment: worker.environment, resources: worker.resources,
        started_at: worker.started_at, finished_at: worker.finished_at, elapsed_ms: worker.elapsed_ms };
      assert.deepEqual(worker.expected_ids, expected, 'unexpected shard catalog');
      assert.deepEqual(worker.scenarios.map(s => s.id), expected, 'missing, duplicate or unexpected scenario');
      const reported = new Map(worker.scenarios.map(s => [s.id, s]));
      const expectedJobs = jobsFor(selected);
      for (const [index, job] of worker.jobs.entries()) {
        const recipe = expectedJobs[index];
        assert.equal(job.key, recipe?.key);
        assert.equal(job.group, recipe.group);
        const path = join(output, job.group, runId, job.key, 'results.json');
        assert.equal(job.results, relative(runRoot, path));
        const raw = await json(path);
        const results = new Map(raw.scenarios.map(s => [s.id, s]));
        assert.equal(results.size, raw.scenarios.length, 'duplicate raw result');
        for (const scene of recipe.scenarios) {
          const item = reported.get(scene.id);
          assert.equal(item.result, job.results);
          const actual = results.get(scene.id);
          if (actual) assert.equal(item.status, actual.status);
          if (item.status === 'completed') {
            assert.ok(actual, `missing raw result: ${scene.id}`);
            validateSampling(scene, actual, true);
          }
          results.delete(scene.id);
          Object.assign(byId.get(scene.id), { status: item.status, result: item.result });
        }
        assert.equal(results.size, 0, 'unknown raw result');
        manifest.jobs.push(job);
      }
      assert.equal(worker.jobs.length, expectedJobs.length, 'missing benchmark jobs');
      assert.ok(worker.jobs.every(j => j.exit_code === 0 && !j.signal), 'failed benchmark process');
      assert.equal(worker.status, 'completed');
    } catch (error) {
      manifest.failures[shard] = error.message;
      console.error(shard, error.message);
    }
  }
  const complete = manifest.scenarios.filter(s => s.status === 'completed').length;
  if (!Object.keys(manifest.failures).length && complete === all.length) manifest.status = 'completed';
  const workers = Object.values(manifest.workers);
  if (workers.length) {
    manifest.started_at = workers.map(w => w.started_at).sort().at(0);
    manifest.finished_at = workers.map(w => w.finished_at).sort().at(-1);
    manifest.elapsed_ms = Date.parse(manifest.finished_at) - Date.parse(manifest.started_at);
  }
  await saveManifest(output, runRoot, manifest, all);
  console.log(`${complete}/${all.length} scenarios completed; combined check ${manifest.status}`);
  return manifest.status === 'completed';
}

async function main([command, arg]) {
  const directory = join(process.env.RUNNER_TEMP, 'benchmark-bin');
  if (command === 'build') return build(directory);
  const { BENCHMARK_RUN_ID: runId, GITHUB_SHA: commit, BENCHMARK_SHA256: digest } = process.env;
  const anchorMs = Number(process.env.BENCHMARK_ANCHOR_MS);
  assert.match(runId, /^ci-\d+-\d+$/);
  assert.match(digest, /^[a-f0-9]{64}$/);
  assert.ok(Number.isSafeInteger(anchorMs) && anchorMs > 0 && anchorMs % 1000 === 0 && anchorMs <= Date.now());
  const output = join(root, '.tmp/benchmark-check');
  if (command === 'verify') {
    if (!await verify(output, runId, anchorMs, commit, digest)) process.exitCode = 1;
    return;
  }
  assert.equal(command, 'run');
  assert.ok(shards.includes(arg));
  const prebuilt = await json(join(directory, 'build.json'));
  assert.equal(prebuilt.sha256, digest);
  const result = await run({ output, group: 'all', check: true, shard: arg, runId, anchorMs,
    prebuilt: { ...prebuilt, executable: join(directory, 'baseline') } });
  if (result.manifest.failure) console.error(result.manifest.failure.message);
  process.exitCode = result.exitCode;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  await main(process.argv.slice(2));
}
