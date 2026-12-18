import json
from pathlib import Path
import tempfile
import unittest
from task import Task, trace, usage, bindings_valid, repair_analysis, temporary_edit_trace


class TaskTests(unittest.TestCase):
    def test_commit_never_completes_task_and_repair_is_bounded(self):
        with tempfile.TemporaryDirectory() as root:
            task = Task(Path(root) / "task", {"task_id": "P1-T1"})
            task.transition("running", {})
            task.transition("verifying", {"commit": "success"})
            with self.assertRaises(ValueError):
                task.transition("completed", {"commit": "success"})
            self.assertEqual(task.state, "verifying")
            for number in range(2):
                task.repair({"diagnostic": number})
                task.transition("verifying", {"new_check": number})
            with self.assertRaises(ValueError):
                task.repair({"third": "not allowed"})
            task.transition("failed", {"independent_pass": False})
            with self.assertRaises(ValueError):
                task.transition("running", {})
            events = [json.loads(s) for s in (task.folder / "events.jsonl").read_text().splitlines()]
            self.assertEqual(events[-1]["state"], "failed")

    def test_context_bindings_replaced_after_reopen(self):
        with tempfile.TemporaryDirectory() as root:
            task = Task(Path(root) / "task", {})
            task.bind({"document_session_id": 1}, 8, [{"id": 7, "name": "south"}])
            task.bind({"document_session_id": 2}, 0, [{"id": 7, "name": "south"}])
            self.assertEqual(task.roles["south"]["revision"], 0)
            self.assertEqual(task.roles["south"]["target"]["document_session_id"], 2)

    def test_missing_usage_is_unknown_and_failed_usage_included(self):
        self.assertIsNone(usage([])["input_tokens"])
        events = [{"type": "turn.completed", "usage": {"input_tokens": 30, "output_tokens": 2}},
                  {"type": "turn.completed", "usage": {"input_tokens": 50, "output_tokens": 3}}]
        self.assertEqual(usage(events)["input_tokens"], 80)
        self.assertEqual(usage(events)["output_tokens"], 5)
        self.assertIsNone(usage(events)["actual_currency_cost"])

    def test_empty_or_shell_trace_cannot_pass(self):
        self.assertFalse(trace([], "project")["passed"])
        self.assertFalse(trace([{"type": "item.completed", "item": {"type": "command_execution"}}], "project")["checks"]["only_MCP_modeling"])

    def test_semantic_aliases_are_valid_but_stale_or_duplicate_ids_are_not(self):
        target = {"project_id": "project", "document_session_id": 2}
        elements = [{"name": "P1.L0.south", "id": 1}, {"name": "P1.L0.east", "id": 2}]
        bindings = [{"role": role, "id": i, "project_id": "project", "session": 2, "revision": 4}
                    for role, i in [("south wall", 1), ("east_wall", 2)]]
        self.assertTrue(bindings_valid(bindings, target, 4, elements))
        self.assertFalse(bindings_valid(bindings, target, 5, elements))
        bindings[1]["id"] = 1
        self.assertFalse(bindings_valid(bindings, target, 4, elements))

    def test_requested_temporary_value_must_be_observed_before_matching_undo(self):
        def call(tool, result, **args):
            return {"tool": tool, "status": "completed", "arguments": args, "result": {"structured_content": result}}
        shape = {"kind": "Opening", "width": .9, "host_wall": 2, "height": 2.1, "sill": 0., "offset": 3.}
        baseline = {"elements": [{"id": 7, "name": "P1.L0.door", "shape": shape}]}
        invocations = [call("reopen_project", {"status": "reopened"}),
                       call("commit_change", {"status": "committed", "receipt": {"changed_ids": [7], "revision_after": 1}}, request_id="temp"),
                       call("query_model", {"revision": 1, "elements": [{"id": 7, "shape": {**shape, "width": 1.}}]}),
                       call("undo_operation", {"status": "undone"}, request_id="temp")]
        self.assertTrue(temporary_edit_trace(invocations, baseline, "P1-T4"))
        invocations[2]["result"]["structured_content"]["elements"][0]["shape"]["width"] = 1.5
        self.assertFalse(temporary_edit_trace(invocations, baseline, "P1-T4"))

    def test_internal_diagnostic_repair_is_not_clean_first_round(self):
        def event(tool, response, request="operation", status="completed"):
            return {"type": "item.completed", "item": {"type": "mcp_tool_call", "tool": tool, "status": status,
                "arguments": {"request_id": request}, "result": {"structured_content": response}}}
        receipt = {"status": "committed", "receipt": {"document_session": 1}}
        plain = [event("commit_change", receipt)]
        self.assertTrue(repair_analysis(plain, 0, 0)["clean_first_round"])
        fixed = [event("prepare_discovered_change", {"error": {"code": "VALIDATION_FAILED"}}, status="failed"), *plain]
        self.assertEqual(repair_analysis(fixed, 0, 0)["rounds"], 1)
        self.assertFalse(repair_analysis(fixed, 0, 0)["clean_first_round"])
        recovered = [event("commit_change", {"error": {"code": "OUTCOME_UNKNOWN_AFTER_DISPATCH"}}, status="failed"), event("get_operation", receipt)]
        self.assertEqual(repair_analysis(recovered, 0, 0)["rounds"], 0)
        read_schema_error = [event("query_model", {"error": {"code": "INVALID_LIMIT"}}, status="failed"), *plain]
        self.assertEqual(repair_analysis(read_schema_error, 0, 0)["rounds"], 1)


if __name__ == "__main__":
    unittest.main()
