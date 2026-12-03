// Verify the two published files without executing either image.
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { gunzipSync } from 'node:zlib';

const local = process.argv[2] === '--local';
const args = process.argv.slice(local ? 3 : 2);
const [runtimeRef, symbolsRepo, newDigest] = args;
const digestPattern = /^sha256:[0-9a-f]{64}$/;
const platform = 'linux/amd64';
assert(local ? args.length === 2 : [2, 3].includes(args.length) && digestPattern.test(runtimeRef.split('@')[1]), 'expected runtime@digest and symbols repository, or --local RUNTIME_IMAGE SYMBOLS_IMAGE');
if (newDigest) assert(digestPattern.test(newDigest));
const run = (cmd, args) => execFileSync(cmd, args, { encoding: 'utf8', maxBuffer: 32 * 1024 * 1024 }).trim();
const parent = process.env.RUNNER_TEMP || resolve('.tmp');
mkdirSync(parent, { recursive: true });
const work = mkdtempSync(join(parent, 'image-symbols-'));

function extract(ref, file, dest) {
  const container = run('docker', ['create', '--platform', platform, ref, '/unused']);
  try {
    run('docker', ['cp', container + ':/' + file, dest]);
  } finally {
    run('docker', ['rm', '-v', container]);
  }
}
function buildId(file) {
  const match = run('readelf', ['-n', file]).match(/Build ID: ([0-9a-f]+)\b/);
  assert(match, 'missing ELF Build ID');
  return match[1];
}
function verifyArchive(ref, expectedId) {
  const gz = join(work, 'cyder-api.symbols.gz');
  const file = join(work, 'cyder-api.symbols');
  extract(ref, 'cyder-api.symbols.gz', gz);
  const symbols = gunzipSync(readFileSync(gz));
  writeFileSync(file, symbols);
  assert.equal(buildId(file), expectedId, 'archive/runtime Build ID mismatch');
  // A named function at a real code address must survive the archive round trip.
  const probe = 'sqlite3_open_v2';
  const names = run('nm', ['--extern-only', '--defined-only', file]);
  const address = names.match(/^([0-9a-f]+) T sqlite3_open_v2$/m)?.[1];
  assert(address, 'missing SQLite probe in symbol archive');
  assert.equal(run('addr2line', ['-f', '-C', '-e', file, address]).split('\n')[0], probe);
  return createHash('sha256').update(symbols).digest('hex');
}

try {
  const executable = join(work, 'cyder-api');
  extract(runtimeRef, 'opt/cyder/bin/cyder-api', executable);
  const id = buildId(executable);
  assert.doesNotMatch(run('readelf', ['-SW', executable]), /\s\.symtab\s/, 'runtime still contains full symbols');
  const tag = 'buildid-' + id;
  const taggedRef = symbolsRepo + ':' + tag;
  if (local) {
    verifyArchive(symbolsRepo, id);
    console.log(JSON.stringify({ platform, buildId: id }));
  } else if (newDigest) {
    const expectedHash = verifyArchive(symbolsRepo + '@' + newDigest, id);
    const existing = spawnSync('crane', ['digest', taggedRef], { encoding: 'utf8' });
    if (existing.status !== 0) {
      // Only a missing tag permits creation. Auth and registry failures are fatal.
      if (!/MANIFEST_UNKNOWN/i.test(existing.stderr || '')) throw Error('cannot look up existing symbols tag');
      run('crane', ['tag', symbolsRepo + '@' + newDigest, tag]);
    }
    const published = run('crane', ['digest', taggedRef]);
    assert(digestPattern.test(published));
    if (published !== newDigest) {
      const archivedHash = verifyArchive(symbolsRepo + '@' + published, id);
      assert.equal(archivedHash, expectedHash, 'existing Build ID has different symbols');
    }
    console.log(JSON.stringify({ platform, buildId: id, digest: published }));
  } else {
    const digest = run('crane', ['digest', taggedRef]);
    assert(digestPattern.test(digest));
    verifyArchive(symbolsRepo + '@' + digest, id);
    console.log(JSON.stringify({ platform, buildId: id, digest }));
  }
} finally {
  rmSync(work, { recursive: true, force: true });
}
