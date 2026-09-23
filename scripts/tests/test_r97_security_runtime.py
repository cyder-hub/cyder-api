import importlib.util
import json
import pathlib
import sys
import tempfile
import unittest
from unittest import mock


ROOT = pathlib.Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "scripts" / "r97-security-runtime.py"
SPEC = importlib.util.spec_from_file_location("r97_security_runtime", SCRIPT)
runtime = importlib.util.module_from_spec(SPEC)
assert SPEC.loader is not None
sys.modules[SPEC.name] = runtime
SPEC.loader.exec_module(runtime)


class R97SecurityRuntimeTests(unittest.TestCase):
    def test_protocol_probe_builds_current_downstream_paths_once(self):
        with tempfile.TemporaryDirectory() as temporary:
            harness = runtime.RuntimeHarness(
                pathlib.Path(temporary), ["minimal"], "unused:test", False
            )
            calls = []

            def capture(base_url, method, path, body, headers):
                calls.append((base_url, method, path, body, headers))
                return runtime.HttpResponse(
                    200, {"X-Request-ID": f"request-{len(calls)}"}, b"data: done\n\n"
                )

            with mock.patch.object(harness, "proxy_request", side_effect=capture):
                ids = harness.exercise_protocols(
                    "https://gateway.example", "issued-key", "provider/model"
                )
            self.assertEqual(len(ids), 5)
            self.assertEqual([call[2] for call in calls], [
                "/ai/openai/v1/chat/completions",
                "/ai/responses",
                "/ai/anthropic/v1/messages",
                "/ai/gemini/v1beta/models/provider%2Fmodel:generateContent?key=issued-key",
                "/ai/openai/v1/chat/completions",
            ])
            self.assertTrue(all(call[1] == "POST" for call in calls))
            self.assertTrue(all("/responses/v1/" not in call[2] for call in calls))
            self.assertTrue(all("/v1/v1/" not in call[2] for call in calls))

    def test_totp_uses_the_standard_six_digit_hotp_projection(self):
        # RFC 4226 shared secret, counter 1, truncated to the product's six digits.
        self.assertEqual(
            runtime.totp_code("GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ", counter=1),
            "287082",
        )

    def test_multipart_preserves_binary_package_and_has_one_terminal_boundary(self):
        package = b"CYDERPC1\x00\xffbinary"
        body, content_type = runtime.multipart(
            [("file", "input.cyderpc", package), ("passphrase", None, b"test phrase")]
        )
        boundary = content_type.removeprefix("multipart/form-data; boundary=")
        self.assertIn(package, body)
        self.assertIn(b'name="file"; filename="input.cyderpc"', body)
        self.assertIn(b'name="passphrase"', body)
        self.assertEqual(body.count(f"--{boundary}--\r\n".encode()), 1)

    def test_cleanup_manifest_rejects_projects_and_paths_outside_its_namespace(self):
        with tempfile.TemporaryDirectory() as temporary:
            output = pathlib.Path(temporary).resolve()
            valid = {
                "schema": runtime.RESOURCE_SCHEMA,
                "output_dir": str(output),
                "compose_instances": [
                    {
                        "project": runtime.PROJECT_PREFIX + "test",
                        "directory": str(output / "work"),
                        "override_file": str(output / "work" / "compose.yaml"),
                        "env_file": str(output / "work" / ".env"),
                    }
                ],
            }
            runtime.validate_cleanup_manifest(output, valid)
            bad_project = json.loads(json.dumps(valid))
            bad_project["compose_instances"][0]["project"] = "unrelated-production"
            with self.assertRaises(runtime.HarnessError):
                runtime.validate_cleanup_manifest(output, bad_project)
            bad_path = json.loads(json.dumps(valid))
            bad_path["compose_instances"][0]["env_file"] = "/tmp/unrelated.env"
            with self.assertRaises(runtime.HarnessError):
                runtime.validate_cleanup_manifest(output, bad_path)

    def test_low_sensitivity_report_rejects_any_known_test_secret(self):
        with tempfile.TemporaryDirectory() as temporary:
            harness = runtime.RuntimeHarness(
                pathlib.Path(temporary), ["minimal"], "unused:test", False
            )
            harness.known_secrets.append("known-runtime-secret")
            harness.report = {"safe": True}
            harness.assert_report_redacted()
            harness.report["nested"] = ["known-runtime-secret"]
            with self.assertRaises(runtime.HarnessError):
                harness.assert_report_redacted()

    def test_source_identity_includes_untracked_file_content(self):
        with tempfile.TemporaryDirectory() as temporary:
            repository = pathlib.Path(temporary)
            runtime.run_command(["git", "init", "--quiet"], cwd=repository)
            (repository / "tracked.txt").write_text("tracked\n")
            runtime.run_command(["git", "add", "tracked.txt"], cwd=repository)
            runtime.run_command(
                [
                    "git",
                    "-c",
                    "user.name=R9.7 Test",
                    "-c",
                    "user.email=r97@example.invalid",
                    "-c",
                    "commit.gpgsign=false",
                    "commit",
                    "--quiet",
                    "-m",
                    "fixture",
                ],
                cwd=repository,
            )

            clean = runtime.source_identity(repository)
            self.assertEqual(clean["untracked_file_count"], 0)
            (repository / "untracked.txt").write_text("untracked fixture\n")
            first = runtime.source_identity(repository)
            second = runtime.source_identity(repository)
            self.assertEqual(first, second)
            self.assertNotEqual(clean["worktree_sha256"], first["worktree_sha256"])
            self.assertEqual(len(first["tracked_diff_sha256"]), 64)
            self.assertEqual(len(first["worktree_sha256"]), 64)
            self.assertEqual(first["untracked_file_count"], 1)

    def test_cleanup_preserves_retryable_state_when_compose_shutdown_fails(self):
        with tempfile.TemporaryDirectory() as temporary:
            output = pathlib.Path(temporary).resolve()
            work = output / "work"
            secrets = output / "secrets"
            work.mkdir()
            secrets.mkdir()
            override = work / "compose.override.yaml"
            environment = work / ".env"
            compose = work / "compose.yaml"
            browser = output / "browser-environment.json"
            for path in (override, environment, compose, browser):
                path.write_text("fixture\n")
            manifest_path = output / "resource-manifest.json"
            manifest = {
                "schema": runtime.RESOURCE_SCHEMA,
                "output_dir": str(output),
                "cleaned": False,
                "compose_instances": [{
                    "project": runtime.PROJECT_PREFIX + "cleanup-test",
                    "directory": str(work),
                    "compose_file": str(compose),
                    "override_file": str(override),
                    "env_file": str(environment),
                    "active": True,
                }],
                "fixture": {},
            }
            runtime.write_private_json(manifest_path, manifest)

            with mock.patch.object(
                runtime,
                "run_command",
                side_effect=runtime.HarnessError("simulated Compose failure"),
            ):
                with self.assertRaisesRegex(runtime.HarnessError, "cleanup incomplete"):
                    runtime.cleanup_resources(output, remove_sensitive=True)

            failed = json.loads(manifest_path.read_text())
            self.assertTrue(failed["compose_instances"][0]["active"])
            self.assertFalse(failed["cleaned"])
            self.assertIn("cleanup_failed_at", failed)
            self.assertTrue(override.exists())
            self.assertTrue(environment.exists())
            self.assertTrue(secrets.exists())
            self.assertTrue(browser.exists())

            with mock.patch.object(runtime, "run_command", return_value=None):
                runtime.cleanup_resources(output, remove_sensitive=True)

            cleaned = json.loads(manifest_path.read_text())
            self.assertFalse(cleaned["compose_instances"][0]["active"])
            self.assertTrue(cleaned["cleaned"])
            self.assertNotIn("cleanup_failed_at", cleaned)
            self.assertFalse(work.exists())
            self.assertFalse(secrets.exists())
            self.assertFalse(browser.exists())

    def test_cleanup_cli_is_mutually_exclusive_with_runtime_inputs(self):
        with self.assertRaises(SystemExit):
            runtime.parse_args(["--cleanup", "--image", "cyder:test"])
        parsed = runtime.parse_args(["--cleanup", "--output-dir", "/tmp/r97-test"])
        self.assertTrue(parsed.cleanup)


if __name__ == "__main__":
    unittest.main()
