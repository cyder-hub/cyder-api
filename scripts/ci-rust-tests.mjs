import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join, relative, resolve } from 'node:path';

// Integration tests embed the product CLI path at compile time. GitHub checks
// out each job at the same path, so keep target/debug/<bin> in the archive.
const root = process.cwd();
const testsDir = 'target/ci-tests';
const [command, ...args] = process.argv.slice(2);

function pack(messages, archive) {
  const metadata = JSON.parse(execFileSync('cargo', ['metadata', '--locked', '--offline', '--no-deps', '--format-version', '1']));
  const packages = new Map(metadata.packages.map(pkg => [pkg.id, relative(root, dirname(pkg.manifest_path))]));
  mkdirSync('.tmp', { recursive: true });
  const stage = mkdtempSync('.tmp/rust-test-archive-');
  const tests = [];
  try {
    for (const line of readFileSync(messages, 'utf8').trim().split('\n')) {
      const artifact = JSON.parse(line);
      if (!artifact.executable || !packages.has(artifact.package_id)) continue;
      const { kind: [kind], name } = artifact.target;
      const id = join(packages.get(artifact.package_id), kind, name);
      const path = artifact.profile.test ? join(testsDir, id) : join('target/debug', name);
      mkdirSync(dirname(join(stage, path)), { recursive: true });
      execFileSync('objcopy', ['--strip-debug', artifact.executable, join(stage, path)]);
      if (artifact.profile.test) tests.push(id);
    }
    if (!tests.length) throw new Error('Cargo reported no workspace test executables');
    writeFileSync(join(stage, testsDir, 'tests.json'), JSON.stringify(tests.sort()));
    execFileSync('tar', ['-I', 'zstd -3 -T2', '-cf', resolve(archive), '-C', stage, 'target']);
  } finally {
    rmSync(stage, { recursive: true, force: true });
  }
}

function run(id, flags, listOnly = false) {
  const binary = resolve(testsDir, id);
  const cwd = resolve(dirname(dirname(id)));
  const options = { cwd, env: { ...process.env, CARGO_MANIFEST_DIR: cwd } };
  if (listOnly || flags.length) {
    const listing = execFileSync(binary, [...flags, '--list'], { ...options, encoding: 'utf8' });
    if (!/^.+: test$/m.test(listing)) throw new Error(`No tests selected in ${id} ${flags.join(' ')}`);
  }
  if (!listOnly) {
    console.log('Running', id, ...flags);
    execFileSync(binary, flags, { ...options, stdio: 'inherit' });
  }
}

if (command === 'pack' && args.length === 2) {
  pack(...args);
} else if (command === 'run' || command === 'list') {
  const tests = JSON.parse(readFileSync(join(testsDir, 'tests.json'), 'utf8'));
  const [id, ...flags] = args;
  if (id && tests.includes(id)) {
    run(id, flags, command === 'list');
  } else if (!id && command === 'run' && tests.length) {
    for (const test of tests) run(test, []);
  } else {
    throw new Error(`Unknown test executable: ${id}`);
  }
} else {
  throw new Error('Usage: ci-rust-tests.mjs pack <cargo-jsonl> <archive> | run [id [flags...]] | list <id>');
}
