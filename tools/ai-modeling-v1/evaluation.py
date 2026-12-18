"""Frozen finite cohort over the existing runner; never edits model data."""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys
import time

from runner import REPO, identity
from spec import TASKS
from report import ledger


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def write(path, value):
    Path(path).write_text(json.dumps(value, ensure_ascii=False, indent=2) + "\n")


def catalog_signature(value):
    return hashlib.sha256(json.dumps(value, sort_keys=True, separators=(",", ":")).encode()).hexdigest()


def verify(path):
    checksum = json.loads(Path(path).with_name("freeze-sha256.json").read_text())
    assert sha(path) == checksum["sha256"], "freeze manifest changed"
    binding = json.loads(Path(path).read_text())
    assert identity() == binding["sources"], "frozen source set/content changed"
    for file, digest in binding["files"].items():
        assert sha(file) == digest, ("frozen file changed", file)
    assert Path(shutil.which("codex")).resolve() == Path(binding["client_path"])
    return binding


def hard_failures(summary):
    failures = []
    if summary["native_exit"] != 0 or not summary["source_unchanged"]:
        failures.append("native lifecycle/source identity")
    for result in summary["results"]:
        for attempt in result["attempts"]:
            for gate in ("same_project", "user_edit_preserved"):
                if not attempt["gates"][gate]:
                    failures.append(gate)
            for gate in ("only_MCP_modeling", "only_authorized_server", "same_project_writes", "original_receipt_consistency"):
                if not attempt["trace"]["checks"][gate]:
                    failures.append(gate)
            if attempt["model"].get("checks", {}).get("preservation_and_identity") is False:
                failures.append("preservation_and_identity")
        if result["human_interventions"]:
            failures.append("human_intervention")
    return failures


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--fixtures", type=Path, required=True)
    parser.add_argument("--catalog", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=False)
    client = Path(shutil.which("codex")).resolve()
    files = [REPO / "target/debug/examples/automation_native_eval", client]
    files += sorted(args.fixtures.resolve().glob("*.json"))
    files += [args.catalog.resolve()]
    binding = {
        "sources": identity(), "files": {str(p): sha(p) for p in files},
        "client_path": str(client), "client_version": subprocess.check_output([str(client), "--version"], text=True).strip(),
        "catalog_signature": catalog_signature(json.loads(args.catalog.read_text())),
        "hardware": {"machine": "MacBookPro18,3", "chip": "Apple M1 Pro", "cores": 10, "memory_bytes": 17179869184},
        "provider_immutable_model_snapshot": "not exposed; unknown",
        "profile": {"model": "gpt-6.1-sol", "reasoning": "medium", "catalog_mode": "progressive",
            "speed_mode": "existing CLI default, no priority override", "timeout_seconds": 240, "tool_calls": 100,
            "max_diagnostic_repairs": 2, "currency_budget": "existing ChatGPT-managed entitlement only; no new resource/key",
            "classification": "T4 frozen candidate; independent scored36 and separate final chains"},
        "tasks": TASKS, "repetitions": 3, "minimum_success": 33, "minimum_each_task": 2,
        "fixtures": str(args.fixtures.resolve()), "native_visual_acceptance": "separate T5 requirement",
        "window_mode": "original native App/Editor hidden viewport; native visibility and lifecycle independently probed"}
    binding["profile"]["native_window_mode"] = "hidden"
    freeze = args.output.resolve() / "freeze.json"
    write(freeze, binding)
    write(args.output / "freeze-sha256.json", {"sha256": sha(freeze)})
    started = time.monotonic()
    results, chains, hard = [], [], []
    schedule = [(rep, task) for rep in range(1, 4) for task in TASKS]
    for rep, task in schedule:
        verify(freeze)
        folder = args.output / f"r{rep}-{task['task_id']}"
        command = [sys.executable, str(Path(__file__).with_name("runner.py")), "--project", task["project"],
            "--task", task["task_id"][-1], "--window-mode", "hidden", "--fixtures", str(args.fixtures.resolve()), "--output", str(folder.resolve()), "--freeze", str(freeze)]
        write(args.output / "active-trial.json", {"repetition": rep, "task": task["task_id"], "command": command})
        completed = subprocess.run(command)
        if completed.returncode != 0:
            write(args.output / "blocked.json", {"command_exit": completed.returncode, "folder": str(folder), "reason": "inspect original active host; no automatic relaunch"})
            return
        summary = json.loads((folder / "summary.json").read_text())
        result = summary["results"][0]
        results.append({"repetition": rep, "task_id": task["task_id"], "success": summary["success"],
                        "first_round_success": result["first_round_success"], "evidence": str(folder)})
        hard.extend(hard_failures(summary))
        counts = {t["task_id"]: sum(r["success"] for r in results if r["task_id"] == t["task_id"]) for t in TASKS}
        value = {"completed": len(results), "success": sum(r["success"] for r in results),
            "first_round_success": sum(r["first_round_success"] for r in results), "by_task": counts,
            "hard_failures": hard, "results": results, "chains": chains, "elapsed_seconds": time.monotonic() - started,
            "passed36": len(results) == 36 and sum(r["success"] for r in results) >= 33 and min(counts.values()) >= 2 and not hard}
        write(args.output / "summary.json", value)
        write(args.output / "costs.json", ledger(args.output))
        print(json.dumps({k: value[k] for k in ("completed", "success", "first_round_success", "hard_failures")}), flush=True)
        if hard:
            return
    if value["passed36"]:
        for project in ("P1", "P2", "P3"):
            verify(freeze)
            folder = args.output / f"chain-{project}"
            command = [sys.executable, str(Path(__file__).with_name("runner.py")), "--project", project, "--chain", "--window-mode", "hidden",
                "--fixtures", str(args.fixtures.resolve()), "--output", str(folder.resolve()), "--freeze", str(freeze)]
            write(args.output / "active-trial.json", {"chain": project, "command": command})
            completed = subprocess.run(command)
            if completed.returncode != 0:
                write(args.output / "blocked.json", {"command_exit": completed.returncode, "folder": str(folder), "reason": "inspect original host; no relaunch"})
                return
            summary = json.loads((folder / "summary.json").read_text())
            hard.extend(hard_failures(summary))
            chains.append({"project": project, "success": summary["success"] and len(summary["results"]) == 4, "evidence": str(folder)})
            value.update(chains=chains, hard_failures=hard)
            write(args.output / "summary.json", value)
            if hard:
                break
    value.update(chains_passed=len(chains) == 3 and all(c["success"] for c in chains) and not hard,
                 elapsed_seconds=time.monotonic() - started, source_unchanged=identity() == binding["sources"])
    if value["chains_passed"]:
        verify(freeze)
        folder = args.output / "safety-current"
        command = [sys.executable, str(Path(__file__).with_name("safety.py")), "--case", "all", "--window-mode", "hidden",
            "--fixtures", str(args.fixtures.resolve()), "--output", str(folder.resolve())]
        write(args.output / "active-trial.json", {"safety": "S1-S6 current frozen candidate", "command": command})
        completed = subprocess.run(command)
        if completed.returncode != 0:
            write(args.output / "blocked.json", {"command_exit": completed.returncode, "folder": str(folder), "reason": "inspect original safety host; no relaunch"})
            return
        safety = json.loads((folder / "summary.json").read_text())
        value["safety_passed"] = safety["passed"] and safety["source_unchanged"] and len(safety["results"]) == 6
        verify(freeze)
        value["elapsed_seconds"] = time.monotonic() - started
    write(args.output / "summary.json", value)
    write(args.output / "costs.json", ledger(args.output))
    (args.output / "active-trial.json").rename(args.output / "ended-trials.json")
    print(json.dumps({k: value[k] for k in ("completed", "success", "first_round_success", "passed36", "chains_passed")}), flush=True)


if __name__ == "__main__":
    main()
