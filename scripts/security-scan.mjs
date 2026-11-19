#!/usr/bin/env node
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { createReadStream, createWriteStream, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, lstatSync, statSync, readlinkSync, symlinkSync, copyFileSync, chmodSync, rmSync, writeFileSync, openSync, writeSync, closeSync } from 'node:fs';
import { homedir } from 'node:os';
import { basename, dirname, join, relative, resolve, isAbsolute } from 'node:path';
import { Readable, Transform } from 'node:stream';
import { pipeline } from 'node:stream/promises';
import { setTimeout as delay } from 'node:timers/promises';
import { parseArgs } from 'node:util';
import { fileURLToPath } from 'node:url';
import { createGunzip } from 'node:zlib';

export const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
export const FINDINGS_EXIT = 10;
export const TOOL_ERROR_EXIT = 20;
export const MAX_TOOL_OUTPUT_BYTES = 128 * 1024 * 1024;
export const MAX_TRIVY_DB_ENTRY_BYTES = 2 * 1024 * 1024 * 1024;
export const TRIVY_OPERATION_TIMEOUT = '15m0s';
export const CARGO_AUDIT_VERSION = '0.22.2';
export const CARGO_AUDIT_CRATE_SHA256 = '700c2b240f7fd330c24b675fe429f73a5b676531fcc6300400b2b67f155ba12a';
export const GITLEAKS_IMAGE = 'ghcr.io/gitleaks/gitleaks@sha256:aa036a2f4bdfe3cc3c55fa4326308efabb4a6be498c883c864fd1d0d5585438a';
export const TRIVY_IMAGE = 'aquasec/trivy@sha256:62b1e65e8869bc4b4c6aa4fa2b21595256c7c2f6018a9d9ad61caf87187c1969';
export const TRIVY_DB_REPOSITORY = 'ghcr.io/aquasecurity/trivy-db@sha256:5d73bc5f258d0fa72d417ca52e4692d80f99927b4c52e8dcb76b321d278e48eb';
export const TRIVY_DB_LAYER_MEDIA_TYPE = 'application/vnd.aquasec.trivy.db.layer.v1.tar+gzip';
export const REQUIRED_TARGETS = ['rust_lock', 'npm_lock', 'current_source_secrets', 'git_history_secrets', 'image_cyder', 'image_postgres', 'image_redis', 'image_minio', 'image_mc'];
export class ScanFailure extends Error {}
const object = value => value !== null && typeof value === 'object' && !Array.isArray(value);
const digest = bytes => createHash('sha256').update(bytes).digest('hex');

export function runCommand(argv, { cwd = ROOT, accepted = [0], timeout = 3_600_000, label = basename(argv[0]), maxBuffer = MAX_TOOL_OUTPUT_BYTES } = {}) {
  const result = spawnSync(argv[0], argv.slice(1), { cwd, encoding: 'utf8', timeout, maxBuffer, env: { ...process.env, LC_ALL: 'C', LANG: 'C' } });
  if (result.error || result.signal) throw new ScanFailure(`tool could not run: ${label}`);
  if (!accepted.includes(result.status)) throw new ScanFailure(`tool returned unexpected status ${result.status}: ${label}`);
  return { returncode: result.status, stdout: result.stdout, stderr: result.stderr };
}

export function parseJson(payload, label) {
  try { return JSON.parse(payload); } catch { throw new ScanFailure(`${label} did not produce valid JSON`); }
}

export async function sha256File(path) {
  const hash = createHash('sha256');
  for await (const chunk of createReadStream(path)) hash.update(chunk);
  return hash.digest('hex');
}

export function parsePinnedOciReference(reference) {
  const match = /^([a-z0-9.-]+)\/([^@]+)@sha256:([0-9a-f]{64})$/.exec(reference);
  if (!match) throw new ScanFailure('OCI reference is not pinned by a canonical SHA-256 digest');
  if (match[1] !== 'ghcr.io' || match[2] !== 'aquasecurity/trivy-db') throw new ScanFailure('Trivy DB reference is outside the fixed registry namespace');
  return match.slice(1);
}

export function validateTrivyDbManifest(payload, expectedDigest) {
  if (digest(payload) !== expectedDigest) throw new ScanFailure('Trivy DB manifest digest does not match the pinned reference');
  const manifest = parseJson(payload.toString('utf8'), 'Trivy DB OCI manifest');
  if (!object(manifest) || manifest.schemaVersion !== 2) throw new ScanFailure('Trivy DB OCI manifest has an unsupported schema');
  if (!Array.isArray(manifest.layers) || manifest.layers.length !== 1 || !object(manifest.layers[0])) throw new ScanFailure('Trivy DB OCI manifest must contain exactly one layer');
  const layer = manifest.layers[0];
  if (layer.mediaType !== TRIVY_DB_LAYER_MEDIA_TYPE || !/^sha256:[0-9a-f]{64}$/.test(layer.digest) || !Number.isSafeInteger(layer.size) || layer.size <= 0 || layer.size > MAX_TOOL_OUTPUT_BYTES) throw new ScanFailure('Trivy DB OCI layer identity is invalid');
  return [layer.digest.slice(7), layer.size];
}

async function fetchBytes(url, headers, label, limit = MAX_TOOL_OUTPUT_BYTES) {
  try {
    const response = await fetch(url, { headers, signal: AbortSignal.timeout(60_000) });
    if (!response.ok) throw new ScanFailure(`${label} failed`);
    const chunks = []; let size = 0;
    for await (const chunk of response.body) {
      size += chunk.length;
      if (size > limit) throw new ScanFailure(`${label} exceeded its bounded response`);
      chunks.push(chunk);
    }
    return Buffer.concat(chunks);
  } catch (error) {
    if (error instanceof ScanFailure) throw error;
    throw new ScanFailure(`${label} failed`);
  }
}

async function registryToken(registry, repository) {
  const query = new URLSearchParams({ service: registry, scope: `repository:${repository}:pull` });
  const data = await fetchBytes(`https://${registry}/token?${query}`, { Accept: 'application/json' }, 'fixed Trivy DB registry token request', 1024 * 1024);
  const value = parseJson(data, 'OCI registry token');
  if (!object(value) || typeof value.token !== 'string' || !value.token) throw new ScanFailure('fixed Trivy DB registry token response was invalid');
  return value.token;
}

export async function downloadRegistryBlob(url, registry, repository, destination, expectedSize, { token = registryToken, request = fetch, pause = delay, attempts = 20 } = {}) {
  rmSync(destination, { force: true });
  for (let attempt = 1; attempt <= attempts; attempt++) {
    let offset = existsSync(destination) ? statSync(destination).size : 0;
    if (offset === expectedSize) return;
    try {
      const response = await request(url, { headers: { Authorization: `Bearer ${await token(registry, repository)}`, Accept: 'application/octet-stream', ...(offset ? { Range: `bytes=${offset}-` } : {}) }, signal: AbortSignal.timeout(60_000) });
      if (!response.ok) { await response.body?.cancel(); throw new Error('download failed'); }
      if (offset && response.status === 206 && !response.headers.get('Content-Range')?.startsWith(`bytes ${offset}-`)) {
        await response.body?.cancel();
        throw new ScanFailure('Trivy DB registry returned a mismatched byte range');
      }
      if (offset && response.status !== 206) offset = 0;
      let received = offset;
      const bound = new Transform({ transform(chunk, _encoding, callback) {
        received += chunk.length;
        callback(received > expectedSize ? new ScanFailure('Trivy DB layer exceeded its declared size') : null, chunk);
      } });
      await pipeline(Readable.fromWeb(response.body), bound, createWriteStream(destination, { flags: offset ? 'a' : 'w', mode: 0o600 }));
      if (statSync(destination).size === expectedSize) return;
    } catch (error) { if (error instanceof ScanFailure) throw error; }
    if (attempt < attempts) await pause(Math.min(attempt, 5) * 1000);
  }
  const received = existsSync(destination) ? statSync(destination).size : 0;
  throw new ScanFailure(`fixed Trivy DB layer download incomplete after bounded retries (${received}/${expectedSize} bytes)`);
}

// Only the two regular Trivy DB files are accepted; extraction never uses archive paths.
export async function extractTrivyDbLayer(layerPath, cacheDir) {
  mkdirSync(cacheDir, { recursive: true, mode: 0o700 });
  const destination = join(cacheDir, 'db');
  mkdirSync(destination, { mode: 0o700 });
  const allowed = new Set(['trivy.db', 'metadata.json']);
  const seen = new Set(); let pending = Buffer.alloc(0), remaining = 0, padding = 0, fd = null, zeroBlocks = 0, metadata = null, extended = {}, global = {}, headers = 0;
  const string = bytes => bytes.toString('utf8').replace(/\0.*$/s, '');
  const octal = bytes => { const value = string(bytes).trim(); if (!/^[0-7]+$/.test(value)) throw new ScanFailure('Trivy DB layer contains an invalid numeric header'); return Number.parseInt(value, 8); };
  const unpackPax = bytes => {
    const result = {}; let offset = 0;
    while (offset < bytes.length) {
      const space = bytes.indexOf(32, offset); const length = Number(bytes.subarray(offset, space).toString());
      if (space < offset || !Number.isSafeInteger(length) || length <= space - offset + 2 || offset + length > bytes.length || bytes[offset + length - 1] !== 10) throw new ScanFailure('Trivy DB layer has invalid extended metadata');
      const record = bytes.subarray(space + 1, offset + length - 1).toString(); const equal = record.indexOf('=');
      if (equal < 1) throw new ScanFailure('Trivy DB layer has invalid extended metadata');
      result[record.slice(0, equal)] = record.slice(equal + 1); offset += length;
    }
    return result;
  };
  const source = createReadStream(layerPath); const gunzip = createGunzip();
  source.on('error', error => gunzip.destroy(error)); source.pipe(gunzip);
  try {
    for await (const chunk of gunzip) {
      pending = Buffer.concat([pending, chunk]);
      while (pending.length) {
        if (remaining) {
          const length = Math.min(remaining, pending.length), bytes = pending.subarray(0, length);
          if (metadata) metadata.chunks.push(Buffer.from(bytes));
          else { let offset = 0; while (offset < bytes.length) offset += writeSync(fd, bytes, offset, bytes.length - offset); }
          remaining -= length; pending = pending.subarray(length);
          if (remaining) break;
          if (fd !== null) { closeSync(fd); fd = null; }
          if (metadata) {
            const values = unpackPax(Buffer.concat(metadata.chunks));
            if (metadata.type === 'g') global = { ...global, ...values }; else extended = values;
            metadata = null;
          }
        }
        if (padding) { const length = Math.min(padding, pending.length); padding -= length; pending = pending.subarray(length); if (padding) break; }
        if (pending.length < 512) break;
        const header = pending.subarray(0, 512); pending = pending.subarray(512);
        if (header.every(byte => byte === 0)) { zeroBlocks++; continue; }
        if (zeroBlocks || ++headers > 16) throw new ScanFailure('Trivy DB layer contains unexpected paths or trailing entries');
        const checksum = [...header].reduce((sum, byte, i) => sum + (i >= 148 && i < 156 ? 32 : byte), 0);
        if (octal(header.subarray(148, 156)) !== checksum) throw new ScanFailure('Trivy DB layer has an invalid header checksum');
        const type = String.fromCharCode(header[156]);
        let size = octal(header.subarray(124, 136));
        if (type === 'x' || type === 'g') {
          if (size <= 0 || size > 65536) throw new ScanFailure('Trivy DB layer has oversized extended metadata');
          metadata = { type, chunks: [] };
        } else {
          const attributes = { ...global, ...extended }; extended = {};
          const prefix = string(header.subarray(345, 500));
          const name = (attributes.path ?? (prefix ? `${prefix}/` : '') + string(header.subarray(0, 100))).replace(/^\.\//, '');
          if (!allowed.has(name) || seen.has(name)) throw new ScanFailure('Trivy DB layer contains unexpected paths');
          if (attributes.size !== undefined) { if (!/^\d+$/.test(attributes.size)) throw new ScanFailure('Trivy DB layer contains an unsafe entry'); size = Number(attributes.size); }
          if (!['0', '\0'].includes(type) || !Number.isSafeInteger(size) || size < 0 || size > MAX_TRIVY_DB_ENTRY_BYTES) throw new ScanFailure('Trivy DB layer contains an unsafe entry');
          seen.add(name); fd = openSync(join(destination, name), 'wx', 0o600);
          if (size === 0) { closeSync(fd); fd = null; }
        }
        remaining = size; padding = (512 - size % 512) % 512;
      }
    }
    if (remaining || padding || pending.length || zeroBlocks < 2 || seen.size !== allowed.size) throw new ScanFailure('Trivy DB layer is incomplete');
  } catch (error) { if (error instanceof ScanFailure) throw error; throw new ScanFailure('Trivy DB layer could not be extracted'); }
  finally { source.destroy(); gunzip.destroy(); if (fd !== null) closeSync(fd); }
}

export function safeRegistryUrl(raw) {
  let url; try { url = new URL(raw.trim()); } catch { throw new ScanFailure('npm registry is not a safe HTTP(S) origin'); }
  if (!['http:', 'https:'].includes(url.protocol) || !url.hostname) throw new ScanFailure('npm registry is not a safe HTTP(S) origin');
  url.username = ''; url.password = ''; url.search = ''; url.hash = ''; return url.href;
}

export function assertCompleteTargets(targets) {
  const actual = new Set(targets), missing = REQUIRED_TARGETS.filter(x => !actual.has(x)), unexpected = [...actual].filter(x => !REQUIRED_TARGETS.includes(x));
  if (missing.length || unexpected.length) throw new ScanFailure(`scan target matrix mismatch; missing=${missing.sort()}; unexpected=${unexpected.sort()}`);
}

export function sanitizeGitleaks(payload, scope) {
  if (payload === null || payload === '') return [];
  if (!Array.isArray(payload)) throw new ScanFailure('Gitleaks report is not an array');
  return payload.map(item => {
    if (!object(item)) throw new ScanFailure('Gitleaks finding is not an object');
    const line = Number(item.StartLine || 0);
    if (!Number.isSafeInteger(line) || line < 0) throw new ScanFailure('Gitleaks finding has an invalid line number');
    return { scope, rule_id: String(item.RuleID ?? 'unknown'), file: String(item.File ?? '').replace(/^\/scan\//, ''), start_line: line, ...(scope === 'history' ? { commit: String(item.Commit ?? '') } : {}) };
  });
}

export function sanitizeCargoAudit(payload) {
  if (!object(payload)) throw new ScanFailure('cargo audit report is not an object');
  const findings = [];
  const add = (item, kind) => {
    if (!object(item) || !object(item.advisory ?? {}) || !object(item.package ?? {}) || !object(item.versions ?? {})) throw new ScanFailure('cargo audit finding has an unexpected shape');
    const advisory = item.advisory ?? {}, pkg = item.package ?? {};
    findings.push({ kind, advisory_id: advisory.id ?? null, package: pkg.name ?? null, installed_version: pkg.version ?? null, title: advisory.title ?? null, url: advisory.url ?? null, ...(kind === 'vulnerability' ? { informational: advisory.informational ?? null, patched_versions: item.versions?.patched ?? [] } : {}) });
  };
  for (const item of payload.vulnerabilities?.list ?? []) add(item, 'vulnerability');
  for (const [category, items] of Object.entries(payload.warnings ?? {})) if (Array.isArray(items)) for (const item of items) add(item, `warning:${category}`);
  const db = payload.database ?? {};
  return [findings, { advisory_count: db['advisory-count'] ?? null, last_commit: db['last-commit'] ?? null, last_updated: db['last-updated'] ?? null }];
}

export function sanitizeNpmAudit(payload) {
  if (!object(payload)) throw new ScanFailure('npm audit report is not an object');
  if (payload.error != null) throw new ScanFailure('npm audit reported a tool error');
  if (!Object.hasOwn(payload, 'vulnerabilities')) throw new ScanFailure('npm audit report is missing vulnerabilities');
  if (!object(payload.metadata)) throw new ScanFailure('npm audit metadata is not an object');
  if (!object(payload.vulnerabilities)) throw new ScanFailure('npm audit vulnerabilities is not an object');
  const findings = Object.entries(payload.vulnerabilities).sort(([a], [b]) => a.localeCompare(b)).filter(([, item]) => object(item)).map(([name, item]) => ({ package: name, severity: item.severity ?? 'unknown', is_direct: Boolean(item.isDirect), range: item.range ?? null, advisory_ids: (item.via ?? []).filter(v => object(v) && v.source != null).map(v => String(v.source)).sort(), fix_available: Boolean(item.fixAvailable) }));
  return [findings, payload.metadata];
}

export function sanitizeTrivy(payload, targetName) {
  if (!object(payload)) throw new ScanFailure('Trivy report is not an object');
  return (payload.Results ?? []).filter(object).flatMap(result => (result.Vulnerabilities ?? []).map(item => ({ target_name: targetName, component: result.Target ?? null, class: result.Class ?? null, type: result.Type ?? null, vulnerability_id: item.VulnerabilityID ?? null, package: item.PkgName ?? null, installed_version: item.InstalledVersion ?? null, fixed_version: item.FixedVersion ?? null, severity: item.Severity ?? 'UNKNOWN', title: item.Title ?? null, primary_url: item.PrimaryURL ?? null })));
}

export function sanitizeTrivyVersion(payload) {
  if (!object(payload)) throw new ScanFailure('Trivy version report is not an object');
  const db = payload.VulnerabilityDB;
  if (!object(db)) throw new ScanFailure('Trivy vulnerability database metadata is missing');
  const version = Number(db.Version ?? 0);
  if (!Number.isSafeInteger(version) || version < 0) throw new ScanFailure('Trivy vulnerability database version is invalid');
  return { version, updated_at: String(db.UpdatedAt ?? ''), next_update: String(db.NextUpdate ?? ''), downloaded_at: String(db.DownloadedAt ?? '') };
}

export const highCriticalCount = findings => findings.filter(item => ['HIGH', 'CRITICAL'].includes(String(item.severity ?? '').toUpperCase())).length;

function writeSecure(path, payload) { writeFileSync(path, payload, { mode: 0o600 }); chmodSync(path, 0o600); }
function optionalReport(path) { return !existsSync(path) || !statSync(path).size ? [] : parseJson(readFileSync(path, 'utf8'), basename(path)); }

export function copyCurrentSnapshot(destination, git = 'git', root = ROOT) {
  const files = args => runCommand([git, '-C', root, 'ls-files', '-z', ...args], { label: 'git source snapshot' }).stdout.split('\0').filter(Boolean);
  const tracked = new Set(files(['--cached'])), untracked = new Set(files(['--others', '--exclude-standard']));
  const hash = createHash('sha256'); let copied = 0;
  for (const name of [...new Set([...tracked, ...untracked])].sort()) {
    const source = join(root, name); let info;
    try { info = lstatSync(source); } catch (error) { if (error.code === 'ENOENT') continue; throw error; }
    const actual = realpathSync(source), rel = relative(root, actual);
    if (rel === '..' || rel.startsWith('../') || isAbsolute(rel)) throw new ScanFailure('current source snapshot contains an escaping symlink');
    const target = join(destination, name); mkdirSync(dirname(target), { recursive: true, mode: 0o700 });
    let content;
    if (info.isSymbolicLink()) { const link = readlinkSync(source); symlinkSync(link, target); content = Buffer.from(link); }
    else { copyFileSync(source, target); chmodSync(target, info.mode & 0o777); content = readFileSync(source); }
    const encoded = Buffer.from(name);
    for (const bytes of [encoded, content]) { const length = Buffer.alloc(8); length.writeBigUInt64BE(BigInt(bytes.length)); hash.update(length).update(bytes); }
    copied++;
  }
  return { file_count: copied, tracked_paths: tracked.size, untracked_paths: untracked.size, sha256: hash.digest('hex') };
}

export function composeImages(minioImageId) {
  if (minioImageId !== undefined && !/^sha256:[0-9a-f]{64}$/.test(minioImageId)) throw new ScanFailure('the isolated MinIO override must be an immutable local image ID');
  const content = readFileSync(join(ROOT, 'deploy/full/compose.yaml'), 'utf8'); const images = {};
  for (const [name, variable] of Object.entries({ postgres: 'POSTGRES_IMAGE', redis: 'REDIS_IMAGE', minio: 'MINIO_IMAGE', mc: 'MC_IMAGE' })) {
    const match = new RegExp('\\$\\{' + variable + ':-([^}]+)\\}').exec(content);
    if (!match) throw new ScanFailure(`Compose default image is missing: ${variable}`);
    if (!/@sha256:[0-9a-f]{64}$/.test(match[1])) throw new ScanFailure(`Compose default image is not digest-pinned: ${variable}`);
    images[name] = name === 'minio' && minioImageId ? minioImageId : match[1];
  }
  return images;
}

function dockerImageIdentity(docker, reference) {
  const payload = parseJson(runCommand([docker, 'image', 'inspect', reference], { label: 'docker image identity' }).stdout, 'docker inspect');
  if (!Array.isArray(payload) || payload.length !== 1) throw new ScanFailure('Docker image inspect returned an unexpected result');
  const item = payload[0];
  return { requested: reference, image_id: item.Id, repo_digests: (item.RepoDigests ?? []).sort(), platform: `${item.Os}/${item.Architecture}` };
}

function verifyHistory(git) {
  if (runCommand([git, 'rev-parse', '--is-shallow-repository']).stdout.trim() !== 'false') throw new ScanFailure('Git history is shallow');
  runCommand([git, 'fsck', '--connectivity-only', '--no-dangling']);
  return { head: runCommand([git, 'rev-parse', 'HEAD']).stdout.trim(), reachable_commits: Number(runCommand([git, 'rev-list', '--count', 'HEAD']).stdout.trim()), shallow: false };
}

async function verifyCargoAuditInstall(cargo) {
  const version = runCommand([cargo, 'audit', '--version']).stdout.trim();
  if (!version.includes(CARGO_AUDIT_VERSION)) throw new ScanFailure('cargo-audit version does not match the fixed validation version');
  const cache = join(homedir(), '.cargo/registry/cache'); let verified = false;
  for (const entry of existsSync(cache) ? readdirSync(cache, { withFileTypes: true }) : []) {
    const path = join(cache, entry.name, `cargo-audit-${CARGO_AUDIT_VERSION}.crate`);
    if (entry.isDirectory() && existsSync(path) && await sha256File(path) === CARGO_AUDIT_CRATE_SHA256) verified = true;
  }
  if (!verified) throw new ScanFailure('cargo-audit crate archive does not match the official registry checksum');
  const binary = join(homedir(), '.cargo/bin/cargo-audit');
  return { version, release_tag: `cargo-audit/v${CARGO_AUDIT_VERSION}`, release_commit: '281452c', crate_sha256: CARGO_AUDIT_CRATE_SHA256, crate_checksum_verified: true, local_binary_sha256: existsSync(binary) ? await sha256File(binary) : null };
}

function dockerGitleaks(docker, source, reportDir, reportName, mode) {
  const gitconfig = join(reportDir, 'gitconfig'); writeSecure(gitconfig, '[safe]\n\tdirectory = /repo\n');
  const command = [docker, 'run', '--rm', '-v', `${source}:${mode === 'git' ? '/repo' : '/scan'}:ro`, '-v', `${reportDir}:/out`, '-v', `${gitconfig}:/root/.gitconfig:ro`, GITLEAKS_IMAGE, mode, mode === 'git' ? '/repo' : '/scan', '--redact=100', '--no-banner', '--report-format=json', '--report-path', `/out/${reportName}`, '--exit-code=1', ...(mode === 'git' ? ['--log-opts=HEAD'] : [])];
  const result = runCommand(command, { accepted: [0, 1], label: `gitleaks ${mode}` });
  return [result.returncode, sanitizeGitleaks(optionalReport(join(reportDir, reportName)), mode === 'git' ? 'history' : 'current')];
}

export function dockerHostUserArgs(socketPath = '/var/run/docker.sock') {
  let group; try { group = statSync(socketPath).gid; } catch { throw new ScanFailure('Docker socket identity is unavailable'); }
  return ['--user', `${process.getuid()}:${process.getgid()}`, '--group-add', String(group)];
}

function verifyGitleaksCanary(docker, parent) {
  const directory = join(parent, 'canary'), report = join(parent, 'canary-report'); mkdirSync(directory); mkdirSync(report);
  const secret = '-----BEGIN ' + 'OPENSSH PRIVATE KEY-----';
  writeSecure(join(directory, 'canary.txt'), `${secret}\nb3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEdGVzdA==\n-----END OPENSSH PRIVATE KEY-----\n`);
  const [code, findings] = dockerGitleaks(docker, directory, report, 'canary.json', 'dir');
  if (code !== 1) throw new ScanFailure('Gitleaks canary was not detected');
  if (!findings.length) throw new ScanFailure('Gitleaks canary report had no bounded finding');
  if (readFileSync(join(report, 'canary.json'), 'utf8').includes(secret)) throw new ScanFailure('Gitleaks canary report was not fully redacted');
}

function trivyScan(docker, reference, name, rawDir, cacheDir) {
  const reportName = `trivy-${name}.json`;
  const result = runCommand([docker, 'run', '--rm', ...dockerHostUserArgs(), '-v', '/var/run/docker.sock:/var/run/docker.sock', '-v', `${cacheDir}:/cache`, '-v', `${rawDir}:/out`, TRIVY_IMAGE, '--cache-dir', '/cache', '--timeout', TRIVY_OPERATION_TIMEOUT, 'image', '--skip-db-update', '--scanners=vuln', '--format=json', '--output', `/out/${reportName}`, '--exit-code=10', reference], { accepted: [0, 10], label: `trivy image ${name}` });
  return [result.returncode, sanitizeTrivy(optionalReport(join(rawDir, reportName)), name)];
}

async function downloadTrivyDb(cacheDir) {
  const [registry, repository, manifestDigest] = parsePinnedOciReference(TRIVY_DB_REPOSITORY);
  const token = await registryToken(registry, repository);
  const manifest = await fetchBytes(`https://${registry}/v2/${repository}/manifests/sha256:${manifestDigest}`, { Authorization: `Bearer ${token}`, Accept: 'application/vnd.oci.image.manifest.v1+json' }, 'fixed Trivy DB manifest request');
  const [layerDigest, size] = validateTrivyDbManifest(manifest, manifestDigest);
  const layer = join(cacheDir, 'db.tar.gz.partial');
  await downloadRegistryBlob(`https://${registry}/v2/${repository}/blobs/sha256:${layerDigest}`, registry, repository, layer, size);
  if (await sha256File(layer) !== layerDigest) throw new ScanFailure('Trivy DB layer digest does not match the pinned manifest');
  await extractTrivyDbLayer(layer, cacheDir); rmSync(layer);
}

export async function main(argv = process.argv.slice(2)) {
  const { values: args } = parseArgs({ args: argv, options: Object.fromEntries(['image', 'minio-image-id', 'output-dir', 'cargo-bin', 'npm-bin', 'git-bin', 'docker-bin', 'help'].map(key => [key, { type: key === 'help' ? 'boolean' : 'string' }])) });
  if (args.help) { console.log('Usage: node scripts/security-scan.mjs --image IMAGE --output-dir .tmp/security-scan [--minio-image-id sha256:ID] [--cargo-bin PATH] [--npm-bin PATH] [--git-bin PATH] [--docker-bin PATH]'); return 0; }
  if (!args.image || !args['output-dir']) throw new ScanFailure('--image and --output-dir are required');
  const cargo = args['cargo-bin'] ?? 'cargo', npm = args['npm-bin'] ?? 'npm', git = args['git-bin'] ?? 'git', docker = args['docker-bin'] ?? 'docker';
  const images = composeImages(args['minio-image-id']); process.umask(0o077);
  const output = resolve(args['output-dir']);
  if (existsSync(output) && readdirSync(output).length) throw new ScanFailure('output directory must be absent or empty');
  mkdirSync(output, { recursive: true, mode: 0o700 }); chmodSync(output, 0o700);
  const history = verifyHistory(git), cargoIdentity = await verifyCargoAuditInstall(cargo);
  const gitleaksVersion = runCommand([docker, 'run', '--rm', GITLEAKS_IMAGE, 'version'], { label: 'gitleaks version' }).stdout.trim();
  const trivyVersion = runCommand([docker, 'run', '--rm', TRIVY_IMAGE, '--version'], { label: 'trivy version' }).stdout.trim();
  if (!gitleaksVersion.includes('8.29.1') || !trivyVersion.includes('0.74.0')) throw new ScanFailure('containerized scan tool version does not match the fixed digest');
  const temporaryRoot = join(ROOT, '.tmp'); mkdirSync(temporaryRoot, { recursive: true, mode: 0o700 });
  if (realpathSync(temporaryRoot) !== temporaryRoot) throw new ScanFailure('temporary directory must not traverse a symlink');
  const temporary = mkdtempSync(join(temporaryRoot, 'security-scan-'));
  const results = {}, imageIdentities = {}; let snapshotIdentity, trivyDb;
  try {
    const snapshot = join(temporary, 'snapshot'), raw = join(temporary, 'raw'), cache = join(temporary, 'trivy-cache');
    for (const path of [snapshot, raw, cache]) mkdirSync(path);
    console.log('scan_phase=database'); await downloadTrivyDb(cache);
    snapshotIdentity = copyCurrentSnapshot(snapshot, git);
    console.log('scan_phase=source_and_dependencies'); verifyGitleaksCanary(docker, temporary);
    const cargoResult = runCommand([cargo, 'audit', '--json', '--file', join(ROOT, 'Cargo.lock')], { accepted: [0, 1] });
    const [cargoFindings, cargoDb] = sanitizeCargoAudit(parseJson(cargoResult.stdout, 'cargo audit'));
    results.rust_lock = { findings: cargoFindings, database: cargoDb };
    const registry = safeRegistryUrl(runCommand([npm, 'config', 'get', 'registry'], { cwd: join(ROOT, 'front') }).stdout);
    const npmResult = runCommand([npm, 'audit', '--json', '--include=dev', '--package-lock-only'], { cwd: join(ROOT, 'front'), accepted: [0, 1] });
    const [npmFindings, npmMetadata] = sanitizeNpmAudit(parseJson(npmResult.stdout, 'npm audit'));
    results.npm_lock = { findings: npmFindings, metadata: npmMetadata, registry };
    results.current_source_secrets = { findings: dockerGitleaks(docker, snapshot, raw, 'gitleaks-current.json', 'dir')[1] };
    results.git_history_secrets = { findings: dockerGitleaks(docker, ROOT, raw, 'gitleaks-history.json', 'git')[1] };
    for (const [name, reference] of Object.entries({ cyder: args.image, ...images })) {
      console.log(`scan_phase=image target=${name}`);
      if (name !== 'cyder' && !(name === 'minio' && args['minio-image-id'])) runCommand([docker, 'pull', reference], { label: `docker pull ${name}` });
      imageIdentities[name] = dockerImageIdentity(docker, reference);
      results[`image_${name}`] = { findings: trivyScan(docker, reference, name, raw, cache)[1] };
    }
    const dbVersion = runCommand([docker, 'run', '--rm', ...dockerHostUserArgs(), '-v', `${cache}:/cache`, TRIVY_IMAGE, '--cache-dir', '/cache', 'version', '--format=json'], { label: 'trivy database identity' }).stdout;
    trivyDb = { repository: TRIVY_DB_REPOSITORY, metadata: sanitizeTrivyVersion(parseJson(dbVersion, 'Trivy version')) };
  } finally { rmSync(temporary, { recursive: true, force: true }); }
  assertCompleteTargets(Object.keys(results));
  const findings = Object.values(results).flatMap(result => result.findings);
  const imageFindings = Object.entries(results).filter(([name]) => name.startsWith('image_')).flatMap(([, result]) => result.findings);
  const report = {
    generated_at: new Date().toISOString(), status: findings.length ? 'completed_with_findings' : 'completed_no_findings',
    exit_contract: { no_findings: 0, findings: FINDINGS_EXIT, tool_or_input_error: TOOL_ERROR_EXIT },
    source: { git: history, snapshot: snapshotIdentity, cargo_lock_sha256: await sha256File(join(ROOT, 'Cargo.lock')), npm_lock_sha256: await sha256File(join(ROOT, 'front/package-lock.json')), dockerfile_sha256: await sha256File(join(ROOT, 'Dockerfile')), compose_sha256: await sha256File(join(ROOT, 'deploy/full/compose.yaml')) },
    tools: { cargo_audit: cargoIdentity, gitleaks: { version: gitleaksVersion, image: dockerImageIdentity(docker, GITLEAKS_IMAGE) }, trivy: { version: trivyVersion, image: dockerImageIdentity(docker, TRIVY_IMAGE), database: trivyDb } },
    images: imageIdentities,
    minio_selection: { mode: args['minio-image-id'] ? 'isolated_fixture' : 'deployment_default', deployment_default: composeImages().minio, selected: images.minio, deployment_default_scanned: !args['minio-image-id'] },
    summary: { targets: Object.keys(results).length, findings: findings.length, high_or_critical_image_findings: highCriticalCount(imageFindings) }, results,
  };
  writeSecure(join(output, 'report.json'), JSON.stringify(report, null, 2) + '\n');
  const lines = ['Security scan completed', `status=${report.status}`, `targets=${report.summary.targets}`, `findings=${findings.length}`, `high_or_critical_image_findings=${report.summary.high_or_critical_image_findings}`, 'raw_secret_matches_or_source_lines=not_retained'];
  writeSecure(join(output, 'summary.txt'), lines.join('\n') + '\n'); console.log(lines.slice(1, 5).join(' '));
  return findings.length ? FINDINGS_EXIT : 0;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try { process.exitCode = await main(); }
  catch (error) { console.error(`security scan failed: ${error instanceof ScanFailure ? error.message : `internal ${error.name}`}`); process.exitCode = TOOL_ERROR_EXIT; }
}
