#!/usr/bin/env python3
"""Exercise the shipped binary offline, then boot two isolated fresh installs."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import secrets
import sqlite3
import subprocess
import tempfile
import time
import urllib.request


def run(*args, expected=0, timeout=60):
    result = subprocess.run(args, capture_output=True, timeout=timeout)
    if result.returncode != expected:
        # Config inputs and process output can contain secrets. Retain neither here.
        raise AssertionError(f"{args[0]} returned {result.returncode}; expected {expected}")
    return result.stdout


def config():
    return (f"jwt_secret: '{secrets.token_urlsafe(48)}'\n"
            "secret_encryption:\n"
            f"  encryption_key: '{secrets.token_hex(32)}'\n"
            )


def snapshot(directory):
    return {str(p.relative_to(directory)): [p.stat().st_mode & 0o777,
            hashlib.sha256(p.read_bytes()).hexdigest()]
            for p in directory.rglob('*') if p.is_file()}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--image', required=True)
    parser.add_argument('--output-dir', required=True, type=Path)
    args = parser.parse_args()
    os.umask(0o077)
    args.output_dir.mkdir(mode=0o700, parents=True, exist_ok=False)
    image_id = run('docker', 'image', 'inspect', '--format', '{{.Id}}', args.image).decode().strip()
    root = Path(__file__).resolve().parent.parent
    checks = []
    with tempfile.TemporaryDirectory(prefix='cyder-image-smoke-') as temporary:
        work = Path(temporary)
        valid = work / 'config.yaml'
        valid.write_text(config())
        before = snapshot(work)
        offline = ['docker', 'run', '--rm', '--network', 'none', '--read-only',
                   '--user', f'{os.getuid()}:{os.getgid()}',
                   '--mount', f'type=bind,src={valid},dst=/input/config.yaml,readonly',
                   '--env', 'CYDER_CONFIG_PATH=/input/config.yaml',
                   '--env', 'CYDER_DATA_DIR=/offline-data-must-not-exist', args.image]
        assert b'check config' in run(*offline, '--help')
        example = run(*offline, 'config', 'example')
        assert example == (root / 'config.example.yaml').read_bytes()
        assert run('docker', 'run', '--rm', '--network', 'none', '--read-only',
                   '--entrypoint', 'cat', args.image, '/opt/cyder/config.example.yaml') == example
        run('docker', 'run', '--rm', '--network', 'none', '--read-only',
            '--entrypoint', '/bin/sh', args.image, '-eu', '-c',
            'test -x /opt/cyder/bin/cyder-api; '
            'test "$(find /opt/cyder/bin -maxdepth 1 -type f | wc -l)" -eq 1; '
            'test "$(stat -c %a /opt/cyder/config.example.yaml)" = 444')
        assert json.loads(run(*offline, 'check', 'config', '--format=json'))['status'] == 'valid'
        assert snapshot(work) == before, 'offline commands changed their inputs'
        valid.write_text('port: 0\n')
        invalid_before = snapshot(work)
        assert json.loads(run(*offline, 'check', 'config', '--format=json', expected=1))['status'] == 'invalid'
        run(*offline, 'check', 'config', '--format=unsupported', expected=2)
        assert snapshot(work) == invalid_before
        valid.write_text('jwt_secret: [\n')
        malformed_before = snapshot(work)
        run(*offline, 'check', 'config', expected=1)
        assert snapshot(work) == malformed_before
        # Exclude only our deliberately replaced input from the original tree.
        del before['config.yaml']
        assert {k: v for k, v in snapshot(work).items() if k != 'config.yaml'} == before
        assert valid.stat().st_mode & 0o777 == 0o600
        checks.append('single binary; example equality; read-only/no-network CLI exits 0/1/2')

        for command in [[], ['serve']]:
            data = work / ('serve' if command else 'default')
            selected = data / 'config' / 'config.yaml'
            selected.parent.mkdir(parents=True, mode=0o700)
            data.chmod(0o700)
            selected.write_text(config())
            name = 'cyder-image-smoke-' + secrets.token_hex(8)
            container = run('docker', 'run', '--detach', '--name', name,
                            '--label', 'cyder.test=image-smoke',
                            '--user', f'{os.getuid()}:{os.getgid()}',
                            '--publish', '127.0.0.1::8000',
                            '--mount', f'type=bind,src={data},dst=/data/cyder',
                            args.image, *command).decode().strip()
            try:
                binding = json.loads(run('docker', 'inspect', container))[0]['NetworkSettings']['Ports']['8000/tcp'][0]
                assert binding['HostIp'] == '127.0.0.1'
                base = 'http://127.0.0.1:' + binding['HostPort']
                deadline = time.monotonic() + 60
                while True:
                    try:
                        with urllib.request.urlopen(base + '/api/ready', timeout=2) as response:
                            assert response.status == 200
                        break
                    except OSError:
                        assert time.monotonic() < deadline, 'fresh image readiness timed out'
                        assert json.loads(run('docker', 'inspect', container))[0]['State']['Running']
                        time.sleep(0.2)
                with urllib.request.urlopen(base + '/api/health', timeout=2) as response:
                    assert response.status == 200
                run('docker', 'stop', '--time', '30', container, timeout=40)
                state = json.loads(run('docker', 'inspect', container))[0]['State']
                assert state['ExitCode'] == 0 and not state['OOMKilled'], state
                databases = list(data.rglob('*.sqlite')) + list(data.rglob('*.db'))
                assert len(databases) == 1, 'one fresh SQLite database'
                with sqlite3.connect(databases[0]) as db:
                    tables = db.execute("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' AND name != '__diesel_schema_migrations'").fetchall()
                    assert len(tables) == 43
                    assert sum(len(db.execute(f'PRAGMA table_info("{name}")').fetchall()) for (name,) in tables) == 386
                    assert db.execute('SELECT count(*) FROM __diesel_schema_migrations').fetchone()[0] == 1
                    assert db.execute('PRAGMA integrity_check').fetchone()[0] == 'ok'
                checks.append(f"{'serve' if command else 'default'}: fresh 43/386, health/ready, exit0 drain")
            finally:
                # Identity came directly from this invocation; no names or existing volumes are reused.
                run('docker', 'rm', '--force', '--volumes', container)
    report = {'image_id': image_id, 'checks': checks, 'temporary_resources_removed': True}
    (args.output_dir / 'result.json').write_text(json.dumps(report, indent=2) + '\n')
    print(json.dumps(report))


if __name__ == '__main__':
    main()
