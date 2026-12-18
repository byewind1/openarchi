"""Host loss must archive actual cost and must never relaunch/replay writes."""
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch, Mock
import runner
from spec import TASKS


class RunnerTests(unittest.TestCase):
    def test_host_loss_archives_actual_cli_and_stops_without_replay(self):
        with tempfile.TemporaryDirectory() as root:
            root = Path(root)
            work = root / "model-work"
            work.mkdir()
            host = root / "host"
            host.mkdir()
            evidence = root / "evidence"
            target = {"instance_id": "original", "project_id": "p", "document_session_id": 2}
            native = Mock(pid=123)
            native.poll.return_value = -9
            model = Mock(pid=124, returncode=0)

            def launch(*args, **kwargs):
                kwargs["stdout"].write(json.dumps({"type": "turn.completed", "usage": {"input_tokens": 41, "output_tokens": 7}}) + "\n")
                kwargs["stdout"].flush()
                return model

            with patch.object(runner.tempfile, "mkdtemp", return_value=str(work)), \
                 patch.object(runner, "call", side_effect=[{"target": target}, {"revision": 0}]) as calls, \
                 patch.object(runner, "arguments", return_value=["mock-no-actual-model"]), \
                 patch.object(runner.subprocess, "Popen", side_effect=launch) as launches, \
                 patch.object(runner, "audit", side_effect=RuntimeError("original host unavailable")):
                with self.assertRaisesRegex(RuntimeError, "actual CLI evidence archived"):
                    runner.run_task(host, native, TASKS[0], "fixed task", evidence, {}, target,
                        {"model": "mock", "reasoning": "medium", "timeout_seconds": 240})
            self.assertEqual(launches.call_count, 1)
            self.assertEqual(calls.call_count, 2)
            failure = json.loads((evidence / "attempt0/model-exit.json").read_text())
            self.assertEqual(failure["usage"]["input_tokens"], 41)
            self.assertEqual(failure["usage"]["output_tokens"], 7)
            self.assertEqual(failure["native_exit"], -9)
            self.assertFalse(failure["success"])
            self.assertFalse((evidence / "active.json").exists())
            self.assertTrue((evidence / "attempt0/events.jsonl").exists())
            states = [json.loads(s) for s in (evidence / "events.jsonl").read_text().splitlines()]
            self.assertEqual(states[-1]["state"], "blocked_dependency")
