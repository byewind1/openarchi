"""Append-only task evidence, distinct from transport operation receipts.

The actual model remains in the existing Editor; this holds no mutable geometry.
"""
import json
from copy import deepcopy
from pathlib import Path
from datetime import datetime, timezone

TERMINAL = {"completed", "failed", "cancelled"}
TRANSITIONS = {
    "planned": {"running", "cancelled", "blocked_dependency"},
    "running": {"verifying", "waiting_input", "blocked_dependency", "failed", "cancelled"},
    "verifying": {"completed", "failed", "running", "blocked_dependency", "waiting_input"},
    "waiting_input": {"running", "cancelled"},
    "blocked_dependency": {"running", "cancelled"},
}


class Task:
    def __init__(self, folder, contract):
        self.folder = Path(folder)
        self.folder.mkdir(parents=True, exist_ok=False)
        self.state = "planned"
        self.repairs = 0
        self.roles = {}
        self.contract = contract
        (self.folder / "contract.json").write_text(json.dumps(contract, ensure_ascii=False, indent=2) + "\n")
        self.event("planned", contract)

    def event(self, name, details):
        item = {"at": datetime.now(timezone.utc).isoformat(), "event": name, "state": self.state, "details": details}
        with (self.folder / "events.jsonl").open("a") as file:
            file.write(json.dumps(item, ensure_ascii=False) + "\n")

    def transition(self, state, evidence):
        if state not in TRANSITIONS.get(self.state, set()):
            raise ValueError(f"invalid task transition {self.state} -> {state}")
        if state == "completed" and not evidence.get("independent_pass"):
            raise ValueError("operation success is not task completion")
        self.state = state
        self.event("transition", evidence)

    def repair(self, diagnosis):
        if self.state != "verifying" or self.repairs >= 2 or not diagnosis:
            raise ValueError("repair requires new diagnosis and remaining budget")
        self.repairs += 1
        self.transition("running", {"repair": self.repairs, "diagnosis": diagnosis})

    def bind(self, target, revision, elements):
        self.roles = {element["name"]: {"id": element["id"], "target": target, "revision": revision} for element in elements}
        self.event("actual_role_bindings", self.roles)


def usage(events):
    records = [e["usage"] for e in events if e.get("type") == "turn.completed" and e.get("usage")]
    return {"records": records, "known": bool(records),
            "input_tokens": sum(r.get("input_tokens", 0) for r in records) if records else None,
            "cached_input_tokens": sum(r.get("cached_input_tokens", 0) for r in records) if records else None,
            "output_tokens": sum(r.get("output_tokens", 0) for r in records) if records else None,
            "reasoning_output_tokens_subset": sum(r.get("reasoning_output_tokens", 0) for r in records) if records else None,
            "actual_currency_cost": None, "currency_status": "CLI does not expose attributable billing; unknown, not zero"}


def calls(events):
    return [event["item"] for event in events if event.get("type") == "item.completed"
            and event.get("item", {}).get("type") == "mcp_tool_call"]


def bindings_valid(bindings, target, revision, elements):
    """Semantic role labels are not persistent names. Validate actual identity,
    freshness and coverage, without forcing a particular natural-language label.
    """
    ids = {e["id"] for e in elements}
    return (len(bindings) == len(ids) and {b["id"] for b in bindings} == ids
            and len({b["role"] for b in bindings}) == len(bindings)
            and all(b["role"].strip() and b["project_id"] == target["project_id"]
                    and b["session"] == target["document_session_id"] and b["revision"] == revision for b in bindings))


def temporary_edit_trace(invocations, baseline, task_id):
    """Independent observation of the requested temporary edit, before Undo.
    A final restored file alone cannot prove the temporary action was correct.
    """
    from judge import equal
    role, path, value = {
        "P1-T4": ("P1.L0.door", ["width"], None),
        "P2-T4": ("P2.L1.north-window", ["width"], 1.3),
        "P3-T4": ("P3.L0.stair", ["spec", "handrail_height"], 1.1),
    }[task_id]
    element = next(e for e in baseline["elements"] if e["name"] == role)
    desired = deepcopy(element["shape"])
    target = desired
    for key in path[:-1]:
        target = target[key]
    target[path[-1]] = element["shape"]["width"] + .1 if value is None else value
    reopened = False
    for i, call in enumerate(invocations):
        response = (call.get("result") or {}).get("structured_content") or {}
        if call["status"] != "completed" or response.get("error"):
            continue
        if call["tool"] == "reopen_project" and response.get("status") == "reopened":
            reopened = True
        if not reopened or call["tool"] not in {"commit_change", "get_operation"} or not response.get("receipt"):
            continue
        receipt = response["receipt"]
        if receipt.get("changed_ids") != [element["id"]]:
            continue
        verified = False
        for later in invocations[i + 1:]:
            result = (later.get("result") or {}).get("structured_content") or {}
            if later["status"] != "completed" or result.get("error"):
                continue
            if later["tool"] == "query_model" and result.get("revision") == receipt["revision_after"]:
                verified |= any(row.get("id") == element["id"] and equal(row.get("shape"), desired) for row in result.get("elements", []))
            if later["tool"] == "undo_operation" and later["arguments"]["request_id"] == call["arguments"]["request_id"] and result.get("status") == "undone":
                return verified
    return False


def repair_analysis(events, driver_round, reported_rounds):
    """Count observed diagnosis cycles, including schema/query corrections.
    Lost response recovery/retry of one operation is not a geometry repair.
    """
    invocations = calls(events)
    seen, rounds, failure_since_commit, failures = set(), 0, False, []
    for call in invocations:
        response = (call.get("result") or {}).get("structured_content") or {}
        error = response.get("error", {}).get("code")
        failed = call["status"] != "completed" or error is not None
        if failed:
            failures.append({"tool": call["tool"], "code": error})
            if error != "OUTCOME_UNKNOWN_AFTER_DISPATCH":
                rounds += 1
                failure_since_commit = True
        if not failed and call["tool"] in {"commit_change", "get_operation"} and response.get("status") == "committed" and response.get("receipt"):
            key = (response["receipt"]["document_session"], call["arguments"]["request_id"])
            if key not in seen:
                if seen and not failure_since_commit:
                    rounds += 1
                seen.add(key)
                failure_since_commit = False
    count = max(rounds, driver_round, reported_rounds)
    return {"rounds": count, "observed_diagnostic_rounds": rounds, "driver_round": driver_round,
            "reported_rounds": reported_rounds, "tool_failures": failures,
            "clean_first_round": count == 0 and not failures}


def trace(events, project_id, reopen=False, baseline=None, task_id=None):
    invocations = calls(events)
    def result(call):
        return (call.get("result") or {}).get("structured_content") or {}
    good = [call for call in invocations if call["status"] == "completed" and not result(call).get("error")]
    commits = [call for call in good if call["tool"] in {"commit_change", "get_operation"} and result(call).get("status") == "committed" and result(call).get("receipt")]
    checks = {
        "only_MCP_modeling": not any(e.get("item", {}).get("type") in {"command_execution", "file_change", "web_search"} for e in events),
        "only_authorized_server": bool(invocations) and all(c["server"] == "openarchi" for c in invocations),
        "same_project_writes": all(c["arguments"]["target"]["project_id"] == project_id for c in commits),
        "actual_committed_operation": bool(commits),
        "actual_AI_save": any(c["tool"] == "save_project" and c["arguments"]["filename"] == "result.json" and result(c).get("status") == "saved" for c in good),
        "actual_AI_validation": any(c["tool"] == "validate_model" and result(c).get("valid") is True for c in good),
        "actual_AI_query": any(c["tool"] == "query_model" for c in good),
    }
    receipts = {}
    consistent = True
    for c in commits:
        key = (c["arguments"]["target"]["document_session_id"], c["arguments"]["request_id"])
        receipt = result(c)["receipt"]
        if key in receipts and receipts[key] != receipt:
            consistent = False
        receipts[key] = receipt
    checks["original_receipt_consistency"] = consistent
    if reopen:
        openings = [i for i, c in enumerate(invocations) if c in good and c["tool"] == "reopen_project" and result(c).get("status") == "reopened"]
        undo = [i for i, c in enumerate(invocations) if c in good and c["tool"] == "undo_operation" and result(c).get("status") == "undone"]
        checks["actual_reopen_query_undo"] = bool(openings and undo and undo[-1] > openings[0] and
            any(i > undo[-1] and c in good and c["tool"] == "query_model" for i, c in enumerate(invocations)))
        if baseline is not None and task_id:
            checks["requested_temporary_edit_verified_before_own_undo"] = temporary_edit_trace(invocations, baseline, task_id)
    return {"passed": all(checks.values()), "checks": checks, "tool_calls": len(invocations),
            "operation_ids": [c["arguments"]["request_id"] for c in commits]}
