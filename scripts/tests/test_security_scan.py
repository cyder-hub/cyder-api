import importlib.util
import hashlib
import io
import json
import sys
import tarfile
import tempfile
import unittest
from pathlib import Path


SCRIPT = Path(__file__).resolve().parents[1] / "security-scan.py"
SPEC = importlib.util.spec_from_file_location("security_scan", SCRIPT)
MODULE = importlib.util.module_from_spec(SPEC)
assert SPEC.loader is not None
sys.modules[SPEC.name] = MODULE
SPEC.loader.exec_module(MODULE)


class SecurityScanTests(unittest.TestCase):
    def test_fake_tool_failure_is_not_classified_as_a_finding(self):
        with tempfile.TemporaryDirectory() as directory:
            fake = Path(directory) / "fake-tool"
            fake.write_text("#!/bin/sh\nexit 7\n", encoding="utf-8")
            fake.chmod(0o700)
            with self.assertRaisesRegex(MODULE.ScanFailure, "unexpected status 7"):
                MODULE.run_command([str(fake)], accepted={0, 1})
        self.assertNotEqual(MODULE.FINDINGS_EXIT, MODULE.TOOL_ERROR_EXIT)

    def test_tool_failure_uses_only_the_explicit_safe_stage_label(self):
        with tempfile.TemporaryDirectory() as directory:
            fake = Path(directory) / "credential-looking-tool-name"
            fake.write_text("#!/bin/sh\necho sensitive-stderr >&2\nexit 9\n", encoding="utf-8")
            fake.chmod(0o700)
            with self.assertRaisesRegex(MODULE.ScanFailure, r"unexpected status 9: trivy image fixture") as caught:
                MODULE.run_command([str(fake)], label="trivy image fixture")
            self.assertNotIn("sensitive-stderr", str(caught.exception))
            self.assertNotIn("credential-looking", str(caught.exception))

    def test_missing_or_extra_target_is_refused(self):
        with self.assertRaisesRegex(MODULE.ScanFailure, "target matrix mismatch"):
            MODULE.assert_complete_targets(MODULE.REQUIRED_TARGETS - {"image_mc"})
        with self.assertRaisesRegex(MODULE.ScanFailure, "target matrix mismatch"):
            MODULE.assert_complete_targets(MODULE.REQUIRED_TARGETS | {"unexpected"})

    def test_gitleaks_sanitizer_drops_match_secret_and_source_line(self):
        fake_secret = "test-only-secret-that-must-not-survive"
        sanitized = MODULE.sanitize_gitleaks([{
            "RuleID": "test-rule",
            "File": "/scan/server/example.rs",
            "StartLine": 17,
            "Secret": fake_secret,
            "Match": f'token = "{fake_secret}"',
            "Line": f'token = "{fake_secret}"',
            "Commit": "a" * 40,
        }], "current")
        encoded = json.dumps(sanitized)
        self.assertNotIn(fake_secret, encoded)
        self.assertNotIn("token =", encoded)
        self.assertEqual(sanitized, [{
            "scope": "current",
            "rule_id": "test-rule",
            "file": "server/example.rs",
            "start_line": 17,
        }])

    def test_trivy_sanitizer_retains_identity_without_raw_layer_data(self):
        sanitized = MODULE.sanitize_trivy({"Results": [{
            "Target": "alpine",
            "Class": "os-pkgs",
            "Type": "alpine",
            "Vulnerabilities": [{
                "VulnerabilityID": "CVE-2099-0001",
                "PkgName": "libexample",
                "InstalledVersion": "1",
                "FixedVersion": "2",
                "Severity": "HIGH",
                "Title": "bounded title",
                "PrimaryURL": "https://example.invalid/CVE-2099-0001",
                "Layer": {"Digest": "must-not-be-retained"},
            }],
        }]}, "cyder")
        encoded = json.dumps(sanitized)
        self.assertNotIn("must-not-be-retained", encoded)
        self.assertEqual(sanitized[0]["vulnerability_id"], "CVE-2099-0001")
        self.assertEqual(MODULE.high_critical_count(sanitized), 1)

    def test_cargo_yanked_warning_accepts_null_advisory_without_raw_data(self):
        findings, metadata = MODULE.sanitize_cargo_audit({
            "database": {"last-commit": "a" * 40},
            "vulnerabilities": {"list": []},
            "warnings": {"yanked": [{
                "advisory": None,
                "package": {"name": "example", "version": "1.0.0", "source": "registry"},
                "versions": {},
            }]},
        })
        self.assertEqual(findings[0]["kind"], "warning:yanked")
        self.assertEqual(findings[0]["package"], "example")
        self.assertNotIn("source", findings[0])
        self.assertEqual(metadata["last_commit"], "a" * 40)

    def test_npm_audit_rejects_error_envelopes_and_incomplete_reports(self):
        with self.assertRaisesRegex(MODULE.ScanFailure, "reported a tool error"):
            MODULE.sanitize_npm_audit({
                "error": {"code": "ENETUNREACH", "summary": "must not survive"},
            })
        with self.assertRaisesRegex(MODULE.ScanFailure, "missing vulnerabilities"):
            MODULE.sanitize_npm_audit({"metadata": {}})
        with self.assertRaisesRegex(MODULE.ScanFailure, "metadata is not an object"):
            MODULE.sanitize_npm_audit({"vulnerabilities": {}})

        findings, metadata = MODULE.sanitize_npm_audit({
            "auditReportVersion": 2,
            "vulnerabilities": {},
            "metadata": {"vulnerabilities": {"total": 0}},
        })
        self.assertEqual(findings, [])
        self.assertEqual(metadata, {"vulnerabilities": {"total": 0}})

    def test_compose_image_matrix_is_complete_and_digest_pinned(self):
        images = MODULE.compose_images()
        self.assertEqual(set(images), {"postgres", "redis", "minio", "mc"})
        for image in images.values():
            self.assertRegex(image, r"@sha256:[0-9a-f]{64}$")

    def test_minio_fixture_selection_is_explicit_immutable_and_leaves_other_pins(self):
        original = MODULE.compose_images()
        image_id = "sha256:" + "1" * 64
        selected = MODULE.compose_images(image_id)
        self.assertEqual(selected["minio"], image_id)
        self.assertEqual({k: v for k, v in selected.items() if k != "minio"},
                         {k: v for k, v in original.items() if k != "minio"})
        for invalid in ["minio:latest", "sha256:abc", "sha256:" + "A" * 64]:
            with self.assertRaises(MODULE.ScanFailure):
                MODULE.compose_images(invalid)

    def test_trivy_database_snapshot_is_digest_pinned_and_metadata_is_bounded(self):
        self.assertRegex(MODULE.TRIVY_DB_REPOSITORY, r"@sha256:[0-9a-f]{64}$")
        self.assertEqual(MODULE.TRIVY_OPERATION_TIMEOUT, "15m0s")
        sanitized = MODULE.sanitize_trivy_version({
            "Version": "must-not-survive",
            "VulnerabilityDB": {
                "Version": 2,
                "UpdatedAt": "2099-01-01T00:00:00Z",
                "NextUpdate": "2099-01-02T00:00:00Z",
                "DownloadedAt": "2099-01-01T01:00:00Z",
                "Unexpected": "must-not-survive",
            },
        })
        self.assertEqual(sanitized["version"], 2)
        self.assertNotIn("Unexpected", sanitized)
        self.assertNotIn("must-not-survive", json.dumps(sanitized))

    def test_pinned_trivy_oci_manifest_has_one_bounded_database_layer(self):
        registry, repository, digest = MODULE.parse_pinned_oci_reference(
            "ghcr.io/aquasecurity/trivy-db@sha256:" + "a" * 64
        )
        self.assertEqual((registry, repository, digest), (
            "ghcr.io", "aquasecurity/trivy-db", "a" * 64
        ))
        with self.assertRaisesRegex(MODULE.ScanFailure, "canonical SHA-256"):
            MODULE.parse_pinned_oci_reference("ghcr.io/aquasecurity/trivy-db:2")
        manifest = json.dumps({
            "schemaVersion": 2,
            "layers": [{
                "mediaType": MODULE.TRIVY_DB_LAYER_MEDIA_TYPE,
                "digest": "sha256:" + "b" * 64,
                "size": 123,
            }],
        }, separators=(",", ":")).encode()
        manifest_digest = hashlib.sha256(manifest).hexdigest()
        self.assertEqual(
            MODULE.validate_trivy_db_manifest(manifest, manifest_digest),
            ("b" * 64, 123),
        )
        with self.assertRaisesRegex(MODULE.ScanFailure, "manifest digest"):
            MODULE.validate_trivy_db_manifest(manifest, "c" * 64)

    def test_trivy_database_layer_extracts_only_fixed_regular_paths(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            layer = root / "db.tar.gz"
            with tarfile.open(layer, "w:gz") as archive:
                for name, body in (("trivy.db", b"db"), ("metadata.json", b"{}")):
                    member = tarfile.TarInfo(name)
                    member.size = len(body)
                    archive.addfile(member, io.BytesIO(body))
            cache = root / "cache"
            cache.mkdir()
            MODULE.extract_trivy_db_layer(layer, cache)
            self.assertEqual((cache / "db/trivy.db").read_bytes(), b"db")
            self.assertEqual((cache / "db/metadata.json").read_bytes(), b"{}")

            unsafe = root / "unsafe.tar.gz"
            with tarfile.open(unsafe, "w:gz") as archive:
                member = tarfile.TarInfo("../trivy.db")
                member.size = 2
                archive.addfile(member, io.BytesIO(b"db"))
            with self.assertRaisesRegex(MODULE.ScanFailure, "unexpected paths"):
                MODULE.extract_trivy_db_layer(unsafe, root / "other-cache")

    def test_trivy_container_uses_host_identity_and_docker_socket_group(self):
        arguments = MODULE.docker_host_user_args()
        self.assertEqual(arguments[:2], ["--user", f"{MODULE.os.getuid()}:{MODULE.os.getgid()}"])
        self.assertEqual(arguments[2], "--group-add")
        self.assertEqual(int(arguments[3]), Path("/var/run/docker.sock").stat().st_gid)


if __name__ == "__main__":
    unittest.main()
