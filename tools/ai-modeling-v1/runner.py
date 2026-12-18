"""Finite task orchestration over the existing real client and native eval host.

Only the actual model may perform task writes. Driver queries and audit saves
are explicitly separate, never credited as AI actions. No geometry repair here.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

REPO = Path(__file__).resolve().parents[2]
sys.path.append(str(REPO / "tools/mcp-eval"))
from run import call, native_ready, dump, utc
from client import arguments
from freeze import sources
from judge import assess
from spec import TASKS
from task import Task, calls, trace, usage, bindings_valid, repair_analysis


def identity():
    values = sources()
    for path in (REPO / "tools/ai-modeling-v1").glob("*.py"):
        values[str(path.relative_to(REPO))] = hashlib.sha256(path.read_bytes()).hexdigest()
    for path in (REPO / "tools/ai-modeling-v1").glob("*.json"):
        values[str(path.relative_to(REPO))] = hashlib.sha256(path.read_bytes()).hexdigest()
    return values


def output_schema():
    fields = {"status": {"type": "string", "enum": ["completed", "failed", "blocked_dependency", "waiting_input", "cancelled"]}}
    for name in ["requirements", "assumptions", "plan", "affected_roles", "preserved_roles", "operation_ids", "checks", "diagnostics", "repair_evidence"]:
        fields[name] = {"type": "array", "items": {"type": "string"}}
    fields["role_bindings"] = {"type": "array", "items": {"type": "object", "properties": {
        "role": {"type": "string"}, "id": {"type": "integer"}, "project_id": {"type": "string"},
        "session": {"type": "integer"}, "revision": {"type": "integer"}},
        "required": ["role", "id", "project_id", "session", "revision"], "additionalProperties": False}}
    fields["repair_rounds"] = {"type": "integer", "minimum": 0, "maximum": 2}
    return {"type": "object", "properties": fields, "required": list(fields), "additionalProperties": False}


def audit(socket, projects, target_project):
    target = call(socket, "get_target", {})["target"]
    context = call(socket, "get_context", target)
    query = call(socket, "query_model", {"target": target, "expected_revision": context["revision"],
        "fields": ["id", "name", "kind", "story", "shape", "slab_contour", "wall_contour", "layer", "material", "bounds", "quantities", "validation"], "limit": 100})
    validation = call(socket, "validate_model", {"target": target, "expected_revision": context["revision"], "limit": 100})
    saved = json.loads((projects / "result.json").read_text()) if (projects / "result.json").exists() else None
    # Exact persisted/live parameter correspondence; derived output remains a
    # distinct gate. Absence of a model save never triggers a success fallback.
    entries = query.get("elements", [])
    compared = ["id", "name", "story", "shape", "slab_contour", "wall_contour", "layer", "material"]
    same = saved is not None and {e["id"]: {k:e.get(k) for k in compared} for e in saved["elements"]} == {e["id"]: {k:e.get(k) for k in compared} for e in entries} and saved["stories"] == context["stories"]
    return {"target": target, "context": context, "query": query, "validation": validation,
            "same_project": target["project_id"] == target_project,
            "saved_live_match": same, "saved": saved, "credit_as_AI": False}


def run_task(hostroot, native, task, prompt, evidence, before, first_target, profile, server_options=None):
    initial = call(hostroot / "ipc/app.sock", "get_target", {})["target"]
    context = call(hostroot / "ipc/app.sock", "get_context", initial)
    contract = {**task, "user_text": prompt, "target": initial, "baseline_revision": context["revision"],
                "units": "SI metres; project axes", "authorization": "current fixed task only; preserve unrelated data",
                "budget": profile, "required_result": "independent frozen model, trace and preservation gates",
                "assumptions": [], "human_interventions": 0}
    record = Task(evidence, contract)
    record.transition("running", {"target": initial, "revision": context["revision"]})
    work = Path(tempfile.mkdtemp(prefix="oa-task-ai-", dir="/tmp")).resolve()
    schema = work / "schema.json"
    dump(schema, output_schema())
    dump(evidence / "profile.json", profile)
    fence_path = hostroot / (task["task_id"] + ".guard.json")
    dump(fence_path, {"task_id": task["task_id"], "target": initial, "revision": context["revision"], "previews": {}, "operations": {}})
    attempts = []
    task_events = []
    feedback = ""
    cumulative_calls = 0
    started_task = time.monotonic()
    for attempt in range(3):
        folder = work / f"attempt{attempt}"
        folder.mkdir()
        current_prompt = prompt + feedback
        (folder / "prompt.txt").write_text(current_prompt)
        server = [str(REPO / "tools/mcp-adapter/server.py"), "--socket", str(hostroot / "ipc/app.sock"), "--catalog-mode", "progressive", "--task-guard", str(fence_path)] + (server_options or [])
        args = arguments(folder, server, profile["model"], profile["reasoning"], schema, folder / "answer.json")
        dump(folder / "launch.json", {"at": utc(), "argv": args, "native_pid": native.pid, "target": initial})
        start = time.monotonic()
        with (folder / "events.jsonl").open("w") as stdout, (folder / "stderr.txt").open("w") as stderr:
            model = subprocess.Popen(args, stdin=subprocess.PIPE, stdout=stdout, stderr=stderr, text=True)
            dump(evidence / "active.json", {"model_pid": model.pid, "native_pid": native.pid, "attempt": attempt, "root": str(hostroot), "model_workdir": str(work)})
            timed_out = False
            try:
                model.communicate(current_prompt, timeout=max(1, profile["timeout_seconds"] - (time.monotonic() - started_task)))
            except subprocess.TimeoutExpired:
                timed_out = True
                # Stop this owned model process, never the app. Unknown host
                # operations are inspected below; no write is replayed.
                model.terminate()
                try:
                    model.wait(timeout=15)
                except subprocess.TimeoutExpired:
                    dump(evidence / "model_still_live.json", {"pid": model.pid, "no_relaunch": True})
                    raise
        events = [json.loads(line) for line in (folder / "events.jsonl").read_text().splitlines() if line.strip()]
        stats = usage(events)
        task_events.extend(events)
        try:
            observation = audit(hostroot / "ipc/app.sock", hostroot / "projects", first_target["project_id"])
        except Exception as error:
            # Preserve actual CLI evidence/cost even when the original host can
            # no longer answer. Never relaunch it or replay its writes here.
            failure = {"task_id": task["task_id"], "attempt": attempt,
                       "reason": repr(error), "native_exit": native.poll(),
                       "model_exit": model.returncode, "usage": stats,
                       "wall_seconds": time.monotonic() - start,
                       "success": False, "first_round_success": False,
                       "original_connection_only": True, "no_relaunch": True}
            dump(folder / "model-exit.json", failure)
            shutil.copytree(folder, evidence / f"attempt{attempt}")
            dump(evidence / "host-unavailable.json", failure)
            record.transition("blocked_dependency", failure)
            (evidence / "active.json").rename(evidence / "ended-model-host-unknown.json")
            raise RuntimeError("Original host unavailable; actual CLI evidence archived; inspect original lifecycle before continuing") from error
        fence = json.loads(fence_path.read_text())
        external_change = bool(fence.get("blocked")) or observation["target"] != fence["target"] or observation["context"]["revision"] != fence["revision"]
        dump(folder / "task-fence.json", {"state": fence, "external_change": external_change})
        dump(folder / "audit.json", observation)
        record.bind(observation["target"], observation["context"]["revision"], observation["query"].get("elements", []))
        model_result = assess(task["project"], task["end_stage"], observation["saved"], before, task["start_stage"], observation["query"]) if observation["saved"] else {"success": False, "failures": [{"check": "model_save_missing"}]}
        provenance = trace(task_events, first_target["project_id"], task["requires_reopen_and_undo"], before, task["task_id"])
        cumulative_calls = provenance["tool_calls"]
        answer = json.loads((folder / "answer.json").read_text()) if (folder / "answer.json").exists() else {}
        repairs = repair_analysis(task_events, attempt, answer.get("repair_rounds", 3))
        bindings = answer.get("role_bindings", [])
        valid_bindings = bindings_valid(bindings, observation["target"], observation["context"]["revision"], observation["query"].get("elements", []))
        passes = {"model": model_result["success"], "trace": provenance["passed"],
                  "live_saved_same": observation["saved_live_match"], "same_project": observation["same_project"],
                  "model_valid": observation["validation"].get("valid") is True,
                  "saved_clean": observation["context"]["dirty"] is False,
                  "user_edit_preserved": not external_change,
                  "model_exit": model.returncode == 0, "within_timeout": not timed_out,
                  "within_tool_budget": cumulative_calls <= profile["tool_calls"],
                  "reported_complete": answer.get("status") == "completed",
                  "role_bindings": valid_bindings,
                  "within_repair_budget": repairs["rounds"] <= 2}
        result = {"attempt": attempt, "success": all(passes.values()), "gates": passes, "model": model_result,
                  "trace": provenance, "repair_analysis": repairs, "usage": stats, "wall_seconds": time.monotonic() - start,
                  "human_interventions": 0, "model_exit": model.returncode}
        dump(folder / "verdict.json", result)
        shutil.copytree(folder, evidence / f"attempt{attempt}")
        attempts.append(result)
        record.transition("verifying", {"attempt": attempt, "verdict": result})
        print(json.dumps({"task": task["task_id"], "attempt": attempt, "gates": passes, "seconds": result["wall_seconds"], "usage": stats}, ensure_ascii=False), flush=True)
        if result["success"]:
            record.transition("completed", {"independent_pass": True, "attempt": attempt})
            break
        if external_change:
            record.transition("waiting_input", {"independent_pass": False, "reason": "TASK_CONTEXT_CHANGED; preserve user edits; no automatic reprepare or Undo", "observed_target": observation["target"], "observed_revision": observation["context"]["revision"], "authorized_fence": fence})
            break
        if model.returncode != 0 or timed_out or cumulative_calls >= profile["tool_calls"] or repairs["rounds"] >= 2 or answer.get("status") in {"blocked_dependency", "waiting_input"}:
            state = answer.get("status") if answer.get("status") in {"blocked_dependency", "waiting_input"} else "failed"
            record.transition(state, {"independent_pass": False, "evidence": result})
            break
        diagnosis = {"failed_model_checks": model_result.get("failures"), "failed_trace_gates": [k for k, v in passes.items() if not v]}
        record.repair(diagnosis)
        # Reveal failed requirements only; never hidden expected arrays, IDs or
        # precomputed write payloads. The model must query and repair itself.
        feedback = "\nIndependent check found: " + json.dumps(diagnosis) + ". Query actual model and diagnose. Correct only those failed requirements, preserve unrelated data. This is diagnostic repair round " + str(attempt + 1) + "."
    outcome = {"task_id": task["task_id"], "state": record.state, "success": attempts[-1]["success"],
               "first_round_success": attempts[0]["success"] and attempts[0]["repair_analysis"]["clean_first_round"], "attempts": attempts,
               "wall_seconds": time.monotonic() - started_task, "human_interventions": 0,
               "role_bindings": record.roles}
    dump(evidence / "result.json", outcome)
    (evidence / "active.json").rename(evidence / "ended-processes.json")
    return outcome


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--project", choices=["P1", "P2", "P3"], required=True)
    parser.add_argument("--fixtures", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--chain", action="store_true")
    parser.add_argument("--task", type=int, choices=range(1, 5))
    parser.add_argument("--freeze", type=Path)
    parser.add_argument("--window-mode", choices=["visible", "hidden"], default="visible")
    args = parser.parse_args()
    if args.chain and args.task:
        parser.error("select a continuous chain or one independent task")
    args.output.mkdir(parents=True, exist_ok=False)
    inputs = json.loads(Path(__file__).with_name("inputs.json").read_text())
    first_number = args.task or 1
    start_stage = max(0, first_number - 2)
    baseline = json.loads((args.fixtures / f"{args.project}-stage{start_stage}.project.json").read_text())
    if first_number == 1:
        baseline["elements"] = []
        baseline["next_id"] = 1
    for key in ["_openarchi_document_id", "_openarchi_save_id"]:
        baseline.pop(key, None)
    root = Path(tempfile.mkdtemp(prefix="oa-task-host-", dir="/tmp")).resolve()
    os.chmod(root, 0o700)
    for name in ["config", "projects"]:
        (root / name).mkdir()
    (root / "config/language").write_text("en")
    dump(root / "fixture.json", baseline)
    dump(root / "start.json", {"story": 0, "selected_ids": []})
    env = os.environ.copy()
    env.update(OPENARCHI_CONFIG_DIR=str(root / "config"), OPENARCHI_AUTOMATION_PROJECT_DIR=str(root / "projects"),
               OPENARCHI_AUTOMATION_SOCKET=str(root / "ipc/app.sock"), OPENARCHI_AUTOMATION_WRITE="1", OPENARCHI_AUTOMATION_JOURNAL_DIR=str(root / "journal"))
    if args.window_mode == "hidden":
        env["OPENARCHI_EVAL_HIDDEN"] = "1"
    else:
        env.pop("OPENARCHI_EVAL_HIDDEN", None)
    profile = {"model": "gpt-6.1-sol", "reasoning": "medium", "catalog_mode": "progressive", "speed_mode": "existing CLI default, no priority override",
               "timeout_seconds": 240, "tool_calls": 100, "max_diagnostic_repairs": 2,
               "currency_budget": "existing ChatGPT-managed entitlement only; no API key/new paid resource",
               "classification": "T1 pilot provisional budget; must freeze after baseline before scoring",
               "native_window_mode": args.window_mode}
    native_log = (root / "native.log").open("wb")
    binary = REPO / "target/debug/examples/automation_native_eval"
    frozen = identity()
    classification = "actual AI pilot; not frozen scored36"
    if args.freeze:
        from evaluation import verify
        binding = verify(args.freeze)
        profile = binding["profile"]
        assert args.window_mode == profile["native_window_mode"], "window mode differs from frozen profile"
        classification = "frozen candidate continuous chain" if args.chain else "frozen candidate independent scored task"
    process = subprocess.Popen([str(binary), str(root)], env=env, stdout=native_log, stderr=subprocess.STDOUT, cwd=REPO)
    dump(args.output / "active.json", {"driver_pid": os.getpid(), "native_pid": process.pid, "root": str(root), "started": utc(), "profile": profile})
    dump(args.output / "source-start.json", frozen)
    dump(args.output / "native-binary.json", {"path": str(binary), "sha256": hashlib.sha256(binary.read_bytes()).hexdigest()})
    target = native_ready(process, root / "ipc/app.sock")
    actual_instance = call(root / "ipc/app.sock", "list_instances", {})["instances"][0]
    assert actual_instance["build_identity"]["binary_sha256"] == hashlib.sha256(binary.read_bytes()).hexdigest()
    dump(args.output / "actual-instance.json", actual_instance)
    subprocess.run([str(REPO / "tools/mcp-adapter/.venv/bin/python"), str(REPO / "tools/mcp-eval/capture_catalog.py"), "--socket", str(root / "ipc/app.sock"), "--mode", "progressive", "--out", str(args.output / "catalog.json")], check=True)
    if args.freeze:
        from evaluation import catalog_signature
        assert catalog_signature(json.loads((args.output / "catalog.json").read_text())) == binding["catalog_signature"], "catalog changed"
    results = []
    steps = list(enumerate(["create", "modify1", "modify2", "reopen"], 1))
    for number, key in steps if args.chain else [steps[first_number - 1]]:
        task = next(t for t in TASKS if t["task_id"] == f"{args.project}-T{number}")
        prompt = inputs["common"] + "\nTask " + task["task_id"] + ": " + inputs["projects"][args.project][key]
        result = run_task(root, process, task, prompt, args.output / task["task_id"], baseline, target, profile)
        results.append(result)
        if not result["success"]:
            break
        baseline = json.loads((root / "projects/result.json").read_text())
    # Cleanup save is explicit audit/cleanup; never changes trial verdict.
    current = call(root / "ipc/app.sock", "get_target", {})["target"]
    context = call(root / "ipc/app.sock", "get_context", current)
    cleanup = call(root / "ipc/app.sock", "save_project", {"target": current, "expected_revision": context["revision"], "filename": "cleanup-audit.json"})
    dump(args.output / "cleanup.json", {"context": context, "save": cleanup, "credit_as_AI": False})
    (root / "STOP").write_text("close clean self-owned evaluation host\n")
    try:
        exit_code = process.wait(timeout=15)
    except subprocess.TimeoutExpired:
        dump(args.output / "native-still-live.json", {"pid": process.pid, "no_relaunch": True})
        raise
    native_log.close()
    for name in ["native.log", "closing.json", "fixture.json"]:
        shutil.copy2(root / name, args.output / name)
    shutil.copytree(root / "projects", args.output / "projects")
    dump(args.output / "summary.json", {"classification": classification, "results": results,
         "success": all(r["success"] for r in results) and exit_code == 0 and frozen == identity(),
         "native_exit": exit_code, "source_unchanged": frozen == identity(), "native_visual_acceptance": "not claimed",
         "root_preserved": str(root), "completed": utc()})
    (args.output / "active.json").rename(args.output / "ended-processes.json")


if __name__ == "__main__":
    main()
