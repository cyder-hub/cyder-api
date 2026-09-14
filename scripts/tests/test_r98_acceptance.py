import copy
import contextlib
import importlib
import json
import pathlib
import socketserver
import sys
import tempfile
import threading
import time
import unittest
from unittest import mock


ROOT = pathlib.Path(__file__).resolve().parents[2]
SCRIPTS = ROOT / "scripts"
if str(SCRIPTS) not in sys.path:
    sys.path.insert(0, str(SCRIPTS))

contracts = importlib.import_module("r98_acceptance.contracts")
reporting = importlib.import_module("r98_acceptance.report")
resources = importlib.import_module("r98_acceptance.resources")
cli = importlib.import_module("r98_acceptance.cli")
fixture = importlib.import_module("r98_acceptance.fixture")
load = importlib.import_module("r98_acceptance.load")
observe = importlib.import_module("r98_acceptance.observe")
compose = importlib.import_module("r98_acceptance.compose")
harness = importlib.import_module("r98_acceptance.harness")


class ManualClock:
    def __init__(self):
        self.now = 100.0

    def __call__(self):
        return self.now


class R98AcceptanceTests(unittest.TestCase):
    def test_complete_responses_survive_connection_close_at_content_length(self):
        for stream in (False, True):
            with self.subTest(stream=stream):
                payload = b'data: {"text":"hello"}\n\ndata: [DONE]\n\n' if stream else json.dumps({"text": "x" * 4096}).encode()

                class CompleteHandler(socketserver.BaseRequestHandler):
                    def handle(self):
                        self.request.recv(65536)
                        self.request.sendall(
                            b"HTTP/1.1 200 OK\r\nX-Request-ID: test\r\nConnection: close\r\n"
                            + f"Content-Length: {len(payload)}\r\n\r\n".encode() + payload
                        )

                with socketserver.TCPServer(("127.0.0.1", 0), CompleteHandler) as server:
                    worker = threading.Thread(target=server.handle_request)
                    worker.start()
                    try:
                        result = load.send_proxy(
                            "127.0.0.1", server.server_address[1], "test", "direct", "logical",
                            "test", 0, stream, contracts.RequestBudget(), "initialization", 1,
                        )
                        self.assertEqual(result.request_id, "test")
                        self.assertEqual(result.stream_events, int(stream))
                    finally:
                        worker.join(timeout=3)

    def test_trickled_responses_cannot_outlive_request_or_executor_deadline(self):
        for mode in ("events", "unterminated_line", "body", "headers"):
            with self.subTest(mode=mode):
                class TrickleHandler(socketserver.BaseRequestHandler):
                    def handle(self):
                        self.request.recv(65536)
                        header = b"HTTP/1.1 200 OK\r\nX-Request-ID: test\r\nConnection: close\r\n"
                        with contextlib.suppress(OSError):
                            self.request.sendall(header if mode == "headers" else header + b"\r\n")
                            until = time.monotonic() + 2
                            while time.monotonic() < until:
                                chunk = b'data: {"text":"x"}\n\n' if mode == "events" else b"x"
                                self.request.sendall(chunk)
                                time.sleep(0.01)

                with socketserver.TCPServer(("127.0.0.1", 0), TrickleHandler) as server:
                    worker = threading.Thread(target=server.serve_forever, kwargs={"poll_interval": 0.01})
                    worker.start()
                    try:
                        started = time.monotonic()
                        with self.assertRaisesRegex(contracts.ContractError, "deadline exceeded"):
                            load.run_batch(
                                host="127.0.0.1", port=server.server_address[1], api_key="test",
                                direct_model="direct", logical_model="logical", correlations=["test"],
                                stream=mode != "body", concurrency=4, budget=contracts.RequestBudget(),
                                budget_group="initialization", timeout_seconds=0.15,
                            )
                        self.assertLess(time.monotonic() - started, 1)
                    finally:
                        server.shutdown()
                        worker.join(timeout=3)

    def test_interrupted_helper_containers_remain_owned_until_cleanup(self):
        for helper in ("bucket", "config", "image"):
            for exception in (TimeoutError, KeyboardInterrupt):
                with self.subTest(helper=helper, exception=exception), tempfile.TemporaryDirectory() as parent:
                    run_dir, run_id = resources.create_run_directory(pathlib.Path(parent))
                    manifest = resources.new_manifest(run_dir, run_id, "test")
                    if helper != "image":
                        with mock.patch.object(compose, "reserve_port", return_value=18000):
                            instance = compose.prepare_instance(run_dir, run_id, "full", "test-image", 18001, "test-token", manifest)
                    with mock.patch.object(compose, "run_command", side_effect=exception), mock.patch.object(harness, "run_command", side_effect=exception):
                        with self.assertRaises(exception):
                            if helper == "bucket":
                                compose._create_bucket(instance)
                            elif helper == "config":
                                with mock.patch.object(compose.AcceptanceInstance, "compose"):
                                    compose.start_instance(instance, contracts.RequestBudget())
                            else:
                                harness._image_binary_hash("test-image", run_id, manifest, run_dir / "resource-manifest.json")
                    saved = json.loads((run_dir / "resource-manifest.json").read_text())
                    entry = saved["containers"][-1]
                    self.assertTrue(entry["active"])
                    removed = mock.Mock()
                    cleaned = resources.cleanup_resources(run_dir, command_runner=removed)
                    self.assertTrue(cleaned["cleaned"])
                    removed.assert_any_call(["docker", "container", "rm", "--force", entry["name"]], timeout=60)

    def test_cleanup_failure_fails_run_and_preserves_original_failure(self):
        for earlier_failure in (None, RuntimeError("scenario failed")):
            with self.subTest(earlier_failure=earlier_failure), tempfile.TemporaryDirectory() as parent:
                report = reporting.incomplete_report({}, {}, [])
                report["final_status"] = "passed"
                with contextlib.ExitStack() as patches:
                    for name, value in {
                        "source_identity": {"worktree_sha256": "a" * 64},
                        "inspect_image": {"id": "test", "architecture": "amd64", "os": "linux"},
                        "incomplete_report": report,
                        "_verify_current_source_image": {},
                        "_image_binary_hash": "b" * 64,
                    }.items():
                        patches.enter_context(mock.patch.object(harness, name, return_value=value))
                    patches.enter_context(mock.patch.object(harness, "_start_fixture", return_value=(18000, "test-token", None, None), side_effect=earlier_failure))
                    patches.enter_context(mock.patch.object(harness, "cleanup_resources", side_effect=contracts.ContractError("cleanup incomplete")))
                    expected = "scenario failed" if earlier_failure else "cleanup incomplete"
                    with self.assertRaisesRegex(harness.HarnessError, expected):
                        harness.run_http_acceptance([], "test", pathlib.Path(parent))
                saved = json.loads(next(pathlib.Path(parent).glob("*/report.json")).read_text())
                self.assertEqual(saved["final_status"], "failed")
                self.assertEqual(saved["cleanup"]["status"], "failed")
                self.assertEqual(saved["failures"][-1]["category"], "cleanup_failed")

    def test_budget_counts_every_attempt_and_fails_closed_without_mutation(self):
        budget = contracts.RequestBudget()
        for _ in range(contracts.HTTP_BUDGETS["non_streaming_ladder"]):
            budget.consume("non_streaming_ladder")
        before = budget.snapshot()
        with self.assertRaisesRegex(contracts.ContractError, "budget exhausted"):
            budget.consume("non_streaming_ladder")
        self.assertEqual(budget.snapshot(), before)
        self.assertEqual(sum(contracts.HTTP_BUDGETS.values()), 1_932)
        self.assertEqual(before["groups"]["non_streaming_ladder"]["used"], 512)

    def test_deadline_distinguishes_timeout_and_explicit_cancellation(self):
        clock = ManualClock()
        deadline = contracts.Deadline(10, clock=clock)
        self.assertEqual(deadline.require_active(), 10)
        clock.now += 10
        with self.assertRaisesRegex(contracts.ContractError, "deadline exceeded"):
            deadline.require_active()
        cancelled = contracts.Deadline(10, clock=clock)
        cancelled.cancel()
        with self.assertRaisesRegex(contracts.ContractError, "cancelled"):
            cancelled.require_active()

    def test_manifest_rejects_external_resources_paths_and_symlink_escape(self):
        with tempfile.TemporaryDirectory(prefix="cyder-r98-parent-") as parent:
            run_dir, run_id = resources.create_run_directory(pathlib.Path(parent))
            manifest = resources.new_manifest(run_dir, run_id, "test")
            manifest["containers"] = [{"name": "production-db", "run_id": run_id, "active": True}]
            with self.assertRaisesRegex(contracts.ContractError, "namespace"):
                resources.validate_manifest(run_dir, manifest)
            manifest["containers"] = []
            manifest["ephemeral_paths"] = ["/tmp/unrelated"]
            with self.assertRaisesRegex(contracts.ContractError, "unsafe ephemeral"):
                resources.validate_manifest(run_dir, manifest)
            outside = pathlib.Path(parent) / "outside"
            outside.mkdir()
            symlink = run_dir / "linked"
            symlink.symlink_to(outside, target_is_directory=True)
            manifest["ephemeral_paths"] = [str(symlink)]
            with self.assertRaisesRegex(contracts.ContractError, "unsafe ephemeral"):
                resources.validate_manifest(run_dir, manifest)

    def test_cleanup_is_idempotent_and_preserves_retryable_failure_state(self):
        with tempfile.TemporaryDirectory(prefix="cyder-r98-parent-") as parent:
            run_dir, run_id = resources.create_run_directory(pathlib.Path(parent))
            manifest = resources.new_manifest(run_dir, run_id, "test")
            name = f"cyder-r98-{run_id}-fixture"
            manifest["containers"] = [{"name": name, "run_id": run_id, "active": True}]
            resources.write_private_json(run_dir / "resource-manifest.json", manifest)
            failing = mock.Mock(side_effect=RuntimeError("simulated failure"))
            with self.assertRaisesRegex(contracts.ContractError, "cleanup incomplete"):
                resources.cleanup_resources(run_dir, command_runner=failing)
            failed = json.loads((run_dir / "resource-manifest.json").read_text())
            self.assertTrue(failed["containers"][0]["active"])
            self.assertFalse(failed["cleaned"])
            succeeded = mock.Mock(return_value=None)
            first = resources.cleanup_resources(run_dir, command_runner=succeeded)
            self.assertTrue(first["cleaned"])
            calls = succeeded.call_count
            second = resources.cleanup_resources(run_dir, command_runner=succeeded)
            self.assertTrue(second["cleaned"])
            self.assertEqual(succeeded.call_count, calls)

    def test_cleanup_does_not_treat_docker_inspection_failure_as_missing(self):
        with mock.patch.object(
            resources,
            "run_command",
            side_effect=RuntimeError("cannot connect to Docker daemon"),
        ):
            with self.assertRaisesRegex(contracts.ContractError, "could not verify ownership"):
                resources._docker_owned("container", "cyder-r98-aaaaaaaaaaaa-test", "aaaaaaaaaaaa")

    def test_fault_target_requires_manifest_membership_and_matching_live_label(self):
        with tempfile.TemporaryDirectory(prefix="cyder-r98-parent-") as parent:
            run_dir, run_id = resources.create_run_directory(pathlib.Path(parent))
            manifest = resources.new_manifest(run_dir, run_id, "test")
            name = f"cyder-r98-{run_id}-postgres-1"
            manifest["containers"] = [{"name": name, "run_id": run_id, "active": True}]
            resources.write_private_json(run_dir / "resource-manifest.json", manifest)
            with mock.patch.object(resources, "_docker_owned", return_value=True):
                resources.assert_manifest_resource_owned(run_dir, "containers", name)
            with mock.patch.object(resources, "_docker_owned", return_value=False):
                with self.assertRaisesRegex(contracts.ContractError, "ownership"):
                    resources.assert_manifest_resource_owned(run_dir, "containers", name)
            with self.assertRaisesRegex(contracts.ContractError, "not registered"):
                resources.assert_manifest_resource_owned(
                    run_dir,
                    "containers",
                    f"cyder-r98-{run_id}-redis-1",
                )

    def _complete_report(self):
        source = {"head": "a" * 40, "worktree_sha256": "b" * 64}
        image = {
            "id": "sha256:" + "c" * 64,
            "binary_sha256": "d" * 64,
            "source_worktree_sha256": "b" * 64,
            "source_build_verification": {
                "method": "docker-build-current-context-id-match",
                "rebuilt_image_id": "sha256:" + "c" * 64,
                "matched": True,
            },
        }
        result = reporting.incomplete_report(source, image, ["minimal", "full"])
        result["final_status"] = "passed"
        result["backends"] = {"minimal": {"status": "passed"}, "full": {"status": "passed"}}
        for budget in result["request_budget"]["layouts"].values():
            budget["groups"]["initialization"]["used"] = 1
            budget["used"] = 1
        for name, required in contracts.SCENARIO_CONTRACTS.items():
            result["scenarios"][name]["status"] = "passed"
            result["scenarios"][name]["layers"] = {layer: {"status": "passed"} for layer in required}
        for ladder in ("normal_non_streaming", "normal_streaming"):
            result["scenarios"][ladder]["concurrency"] = list(contracts.CONCURRENCY_LEVELS)
        result["samples"] = {
            layout: {
                kind: {"interval_seconds": 1, "count": 1, "missed": 0}
                for kind in ("docker", "process")
            }
            for layout in ("minimal", "full")
        }
        result["test_executions"] = [{"name": "fixture", "matched": 1, "status": "passed"}]
        result["failures"] = []
        result["missing"] = []
        result["ignored_failures"] = []
        result["cleanup"] = {"status": "passed"}
        return result

    def test_report_verifier_accepts_only_complete_two_backend_evidence(self):
        complete = self._complete_report()
        reporting.validate_complete_report(complete)
        mutations = {
            "missing scenario": lambda value: value["scenarios"].pop("redis_fault"),
            "budget exceeded": lambda value: value["request_budget"]["layouts"]["minimal"]["groups"]["initialization"].update({"used": 101}),
            "source unknown": lambda value: value["source"].update({"head": "unknown"}),
            "image build mismatch": lambda value: value["image"]["source_build_verification"].update({"matched": False}),
            "sample missing": lambda value: value["samples"]["full"].pop("docker"),
            "ignored failure": lambda value: value["ignored_failures"].append("hidden"),
            "zero tests": lambda value: value.update({"test_executions": []}),
        }
        for label, mutate in mutations.items():
            with self.subTest(label=label):
                candidate = copy.deepcopy(complete)
                mutate(candidate)
                with self.assertRaises(contracts.ContractError):
                    reporting.validate_complete_report(candidate)

    def test_report_redaction_rejects_known_values_sensitive_keys_and_url_queries(self):
        reporting.assert_report_redacted({"status": "safe"}, ["credential-value"])
        with self.assertRaisesRegex(contracts.ContractError, "known acceptance secret"):
            reporting.assert_report_redacted({"value": "credential-value"}, ["credential-value"])
        with self.assertRaisesRegex(contracts.ContractError, "sensitive field"):
            reporting.assert_report_redacted({"database_url": "redacted"})
        with self.assertRaisesRegex(contracts.ContractError, "URL query"):
            reporting.assert_report_redacted({"endpoint": "http://127.0.0.1/path?token=x"})

    def test_cli_contract_has_four_mutually_distinct_entry_points(self):
        self.assertEqual(cli.parse_args(["postgres-tests"]).command, "postgres-tests")
        run = cli.parse_args(["run", "--layout", "both", "--image", "cyder:test"])
        self.assertEqual((run.layout, run.image), ("both", "cyder:test"))
        self.assertEqual(cli.parse_args(["verify-report", "/tmp/run"]).command, "verify-report")
        self.assertEqual(cli.parse_args(["cleanup", "/tmp/run"]).command, "cleanup")

    def test_protocol_assignment_balances_each_protocol_and_direct_logical_names(self):
        assigned = [load.assignment(index, "direct", "logical") for index in range(128)]
        self.assertEqual({name: sum(item[0] == name for item in assigned) for name in load.PROTOCOLS}, {name: 32 for name in load.PROTOCOLS})
        self.assertEqual(sum(item[1] == "direct" for item in assigned), 64)
        self.assertEqual(sum(item[1] == "logical" for item in assigned), 64)

    def test_nearest_rank_and_resource_size_parsing_are_fixed(self):
        self.assertEqual(load.nearest_rank([4, 1, 3, 2], 0.50), 2)
        self.assertEqual(load.nearest_rank([4, 1, 3, 2], 0.99), 4)
        self.assertEqual(observe.parse_size("4GiB"), 4 * 1024**3)
        self.assertEqual(observe.parse_size("1.5MB"), 1_500_000)

    def test_fixture_correlation_extraction_and_stream_terminal_validation(self):
        correlation = "r98-abcdef123456-minimal-stream-c4-0001"
        self.assertEqual(fixture.find_correlation({"messages": [{"content": correlation}]}), correlation)
        openai = b'data: {"choices":[{"finish_reason":"stop"}]}\n\ndata: [DONE]\n\n'
        self.assertEqual(load.validate_stream("openai", openai), 1)
        with self.assertRaisesRegex(contracts.ContractError, "terminal"):
            load.validate_stream("openai", openai.removesuffix(b"data: [DONE]\n\n"))


if __name__ == "__main__":
    unittest.main()
