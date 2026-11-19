import test from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync, symlinkSync } from 'node:fs';
import { join } from 'node:path';
import { gzipSync } from 'node:zlib';
import * as scan from '../security-scan.mjs';

function temporary(t) {
  mkdirSync(join(scan.ROOT, '.tmp'), { recursive: true });
  const path = mkdtempSync(join(scan.ROOT, '.tmp/security-test-'));
  t.after(() => rmSync(path, { recursive: true, force: true })); return path;
}

test('tool failures, timeout and bounded capture never become scan findings or expose output', () => {
  for (const [source, options] of [
    ['process.stderr.write("private-value");process.exit(9)', {}],
    ['setTimeout(()=>{},5000)', { timeout: 30 }],
    ['process.stdout.write("x".repeat(2048))', { maxBuffer: 128 }],
  ]) assert.throws(() => scan.runCommand([process.execPath, '-e', source], { label: 'test tool', ...options }), error => error instanceof scan.ScanFailure && error.message.includes('test tool') && !error.message.includes('private-value'));
  assert.equal(scan.runCommand([process.execPath, '-e', 'process.exit(1)'], { accepted: [0, 1] }).returncode, 1);
  assert.notEqual(scan.FINDINGS_EXIT, scan.TOOL_ERROR_EXIT);
});

test('the complete nine-target matrix rejects missing and extra targets', () => {
  scan.assertCompleteTargets(scan.REQUIRED_TARGETS);
  assert.throws(() => scan.assertCompleteTargets(scan.REQUIRED_TARGETS.slice(1)), /target matrix mismatch/);
  assert.throws(() => scan.assertCompleteTargets([...scan.REQUIRED_TARGETS, 'unexpected']), /target matrix mismatch/);
});

test('gitleaks retains only bounded location identity and optional history commit', () => {
  const source = { RuleID: 'rule', File: '/scan/server/example.rs', StartLine: 17, Secret: 'private-value', Match: 'private-value', Line: 'private-value', Commit: 'a'.repeat(40) };
  assert.deepEqual(scan.sanitizeGitleaks([source], 'current'), [{ scope: 'current', rule_id: 'rule', file: 'server/example.rs', start_line: 17 }]);
  assert.equal(scan.sanitizeGitleaks([source], 'history')[0].commit, source.Commit);
  assert(!JSON.stringify(scan.sanitizeGitleaks([source], 'history')).includes('private-value'));
  assert.throws(() => scan.sanitizeGitleaks({}, 'current'), scan.ScanFailure);
});

test('Trivy retains vulnerability identity without raw layers', () => {
  const findings = scan.sanitizeTrivy({ Results: [{ Target: 'alpine', Class: 'os-pkgs', Type: 'alpine', Vulnerabilities: [{ VulnerabilityID: 'CVE-2099-0001', PkgName: 'example', InstalledVersion: '1', FixedVersion: '2', Severity: 'HIGH', Title: 'bounded', PrimaryURL: 'https://example.invalid', Layer: { Digest: 'private-layer' } }] }] }, 'cyder');
  assert.equal(findings[0].vulnerability_id, 'CVE-2099-0001');
  assert.equal(scan.highCriticalCount(findings), 1); assert(!JSON.stringify(findings).includes('private-layer'));
});

test('cargo yanked warnings accept null advisory without copying package sources', () => {
  const [findings, metadata] = scan.sanitizeCargoAudit({ database: { 'last-commit': 'a'.repeat(40) }, vulnerabilities: { list: [] }, warnings: { yanked: [{ advisory: null, package: { name: 'example', version: '1.0.0', source: 'private-source' }, versions: {} }] } });
  assert.equal(findings[0].kind, 'warning:yanked'); assert.equal(findings[0].package, 'example');
  assert(!JSON.stringify(findings).includes('private-source')); assert.equal(metadata.last_commit, 'a'.repeat(40));
});

test('npm audit rejects tool errors and incomplete results; advisories remain bounded', () => {
  assert.throws(() => scan.sanitizeNpmAudit({ error: { summary: 'private-error' } }), /reported a tool error/);
  assert.throws(() => scan.sanitizeNpmAudit({ metadata: {} }), /missing vulnerabilities/);
  assert.throws(() => scan.sanitizeNpmAudit({ vulnerabilities: {} }), /metadata is not an object/);
  assert.deepEqual(scan.sanitizeNpmAudit({ vulnerabilities: {}, metadata: { vulnerabilities: { total: 0 } } }), [[], { vulnerabilities: { total: 0 } }]);
  const [findings] = scan.sanitizeNpmAudit({ vulnerabilities: { example: { severity: 'high', isDirect: true, via: [{ source: 123, title: 'private-detail' }], fixAvailable: { name: 'example' } } }, metadata: {} });
  assert.deepEqual(findings[0].advisory_ids, ['123']); assert(!JSON.stringify(findings).includes('private-detail'));
});

test('registry URLs remove credentials, query strings and fragments', () => {
  assert.equal(scan.safeRegistryUrl('https://user:secret@example.invalid/npm/?token=private#secret'), 'https://example.invalid/npm/');
  assert.throws(() => scan.safeRegistryUrl('file:///private'), scan.ScanFailure);
});

test('Compose image matrix is complete and immutable MinIO override leaves other pins intact', () => {
  const original = scan.composeImages(); assert.deepEqual(Object.keys(original).sort(), ['mc', 'minio', 'postgres', 'redis']);
  for (const value of Object.values(original)) assert.match(value, /@sha256:[0-9a-f]{64}$/);
  const id = 'sha256:' + '1'.repeat(64); assert.deepEqual(scan.composeImages(id), { ...original, minio: id });
  for (const value of ['minio:latest', 'sha256:abc', 'sha256:' + 'A'.repeat(64)]) assert.throws(() => scan.composeImages(value), scan.ScanFailure);
});

test('Trivy database metadata is bounded and the fixed OCI manifest checks digest, type and size', () => {
  assert.match(scan.TRIVY_DB_REPOSITORY, /@sha256:[0-9a-f]{64}$/); assert.equal(scan.TRIVY_OPERATION_TIMEOUT, '15m0s');
  assert.deepEqual(scan.sanitizeTrivyVersion({ Version: 'private-version', VulnerabilityDB: { Version: 2, UpdatedAt: 'u', NextUpdate: 'n', DownloadedAt: 'd', Unexpected: 'private-value' } }), { version: 2, updated_at: 'u', next_update: 'n', downloaded_at: 'd' });
  assert.throws(() => scan.parsePinnedOciReference('ghcr.io/aquasecurity/trivy-db:2'), /canonical SHA-256/);
  assert.deepEqual(scan.parsePinnedOciReference('ghcr.io/aquasecurity/trivy-db@sha256:' + 'a'.repeat(64)), ['ghcr.io', 'aquasecurity/trivy-db', 'a'.repeat(64)]);
  const manifest = { schemaVersion: 2, layers: [{ mediaType: scan.TRIVY_DB_LAYER_MEDIA_TYPE, digest: 'sha256:' + 'b'.repeat(64), size: 123 }] };
  const encode = value => { const bytes = Buffer.from(JSON.stringify(value)); return [bytes, createHash('sha256').update(bytes).digest('hex')]; };
  assert.deepEqual(scan.validateTrivyDbManifest(...encode(manifest)), ['b'.repeat(64), 123]);
  assert.throws(() => scan.validateTrivyDbManifest(encode(manifest)[0], 'c'.repeat(64)), /manifest digest/);
  for (const size of [0, -1, 1.5, scan.MAX_TOOL_OUTPUT_BYTES + 1]) assert.throws(() => scan.validateTrivyDbManifest(...encode({ ...manifest, layers: [{ ...manifest.layers[0], size }] })), /layer identity/);
});

function archive(entries) {
  const chunks = [];
  for (const { name, body = 'db', type = '0', size = Buffer.byteLength(body) } of entries) {
    const header = Buffer.alloc(512); header.write(name); header.write('0000600\0', 100); header.write('0000000\0', 108); header.write('0000000\0', 116);
    header.write(size.toString(8).padStart(11, '0') + '\0', 124); header.fill(32, 148, 156); header.write(type, 156); header.write('ustar\0', 257);
    const checksum = [...header].reduce((sum, byte) => sum + byte, 0); header.write(checksum.toString(8).padStart(6, '0') + '\0 ', 148);
    const data = Buffer.from(body); chunks.push(header, data, Buffer.alloc((512 - data.length % 512) % 512));
  }
  return gzipSync(Buffer.concat([...chunks, Buffer.alloc(1024)]));
}

test('database extraction accepts only the two fixed regular files and private modes', async t => {
  const root = temporary(t), layer = join(root, 'layer.gz');
  writeFileSync(layer, archive([{ name: './trivy.db' }, { name: 'metadata.json', body: '{}' }]));
  await scan.extractTrivyDbLayer(layer, join(root, 'cache'));
  assert.equal(readFileSync(join(root, 'cache/db/trivy.db'), 'utf8'), 'db');
  assert.equal(readFileSync(join(root, 'cache/db/metadata.json'), 'utf8'), '{}');
  assert.equal(statSync(join(root, 'cache/db/trivy.db')).mode & 0o777, 0o600);
});

test('database extraction rejects traversal, links, duplicates, oversized entries and truncation', async t => {
  const root = temporary(t); let ordinal = 0;
  for (const entries of [
    [{ name: '../trivy.db' }, { name: 'metadata.json' }],
    [{ name: 'trivy.db', type: '2' }, { name: 'metadata.json' }],
    [{ name: 'trivy.db' }, { name: 'trivy.db' }, { name: 'metadata.json' }],
    [{ name: 'trivy.db', size: scan.MAX_TRIVY_DB_ENTRY_BYTES + 1 }, { name: 'metadata.json' }],
    [{ name: 'trivy.db', size: 99999 }, { name: 'metadata.json' }],
  ]) {
    const layer = join(root, `layer-${ordinal}.gz`); writeFileSync(layer, archive(entries));
    await assert.rejects(scan.extractTrivyDbLayer(layer, join(root, `cache-${ordinal++}`)), scan.ScanFailure);
  }
});

test('PAX metadata resolves to the same fixed regular file names', async t => {
  const root = temporary(t), layer = join(root, 'layer.gz');
  writeFileSync(layer, archive([{ name: 'PaxHeader', type: 'x', body: '17 path=trivy.db\n' }, { name: 'placeholder' }, { name: 'metadata.json', body: '{}' }]));
  await scan.extractTrivyDbLayer(layer, join(root, 'cache'));
  assert.equal(readFileSync(join(root, 'cache/db/trivy.db'), 'utf8'), 'db');
});

test('bounded blob download resumes partial bytes and rejects mismatched ranges and oversized bodies', async t => {
  const root = temporary(t); let calls = 0;
  const options = { token: async () => 'test-token', pause: async () => {}, attempts: 2 };
  const path = join(root, 'blob');
  await scan.downloadRegistryBlob('https://example.invalid/blob', 'registry', 'repo', path, 4, { ...options, request: async (_url, { headers }) => {
    if (++calls === 1) return new Response('ab');
    assert.equal(headers.Range, 'bytes=2-'); return new Response('cd', { status: 206, headers: { 'Content-Range': 'bytes 2-3/4' } });
  } });
  assert.equal(readFileSync(path, 'utf8'), 'abcd');
  calls = 0;
  await assert.rejects(scan.downloadRegistryBlob('https://example.invalid/blob', 'registry', 'repo', path, 4, { ...options, request: async () => ++calls === 1 ? new Response('ab') : new Response('cd', { status: 206, headers: { 'Content-Range': 'bytes 0-1/4' } }) }), /mismatched byte range/);
  await assert.rejects(scan.downloadRegistryBlob('https://example.invalid/blob', 'registry', 'repo', path, 4, { ...options, request: async () => new Response('too-long') }), /exceeded its declared size/);
});

test('host Docker identity uses the socket group without requiring a running daemon', t => {
  const root = temporary(t), socket = join(root, 'socket'); writeFileSync(socket, '');
  assert.deepEqual(scan.dockerHostUserArgs(socket), ['--user', `${process.getuid()}:${process.getgid()}`, '--group-add', String(statSync(socket).gid)]);
});

test('source snapshot includes untracked source and rejects escaping symlinks', t => {
  const root = temporary(t), repo = join(root, 'repo'), destination = join(root, 'snapshot'); mkdirSync(repo); mkdirSync(destination);
  scan.runCommand(['git', 'init', '-q', repo]); writeFileSync(join(repo, 'source.mjs'), 'export const value = 1;\n');
  const result = scan.copyCurrentSnapshot(destination, 'git', repo); assert.equal(result.file_count, 1);
  assert.equal(readFileSync(join(destination, 'source.mjs'), 'utf8'), 'export const value = 1;\n');
  writeFileSync(join(root, 'outside'), 'private'); symlinkSync('../outside', join(repo, 'escape'));
  assert.throws(() => scan.copyCurrentSnapshot(join(root, 'another'), 'git', repo), /escaping symlink/);
});
