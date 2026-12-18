"""Cost ledger from all actual CLI logs, including failed/aborted attempts.

Input includes cache; reasoning is an output subset. Missing usage stays unknown.
No currency estimation or provider calls; original evaluation verdicts stay intact.
"""
import argparse
from datetime import datetime, timezone
import json
from pathlib import Path
from task import calls, usage


def ledger(root):
    rows = []
    confirmations = sorted(root.rglob("user-confirmed-safety-failure.json"))
    unreconciled = []
    for path in root.rglob("active.json"):
        metadata = json.loads(path.read_text())
        if metadata.get("model_pid"):
            unreconciled.append({"path": str(path), "model_pid": metadata["model_pid"], "state": "process status must be checked; not included in completed-log totals"})
    for log in sorted(root.rglob("events.jsonl")):
        # Task event journals are not model JSONL. A CLI trace has a type field
        # and lives next to its immutable launch/prompt/schema artifacts.
        if not (log.parent / "launch.json").exists():
            continue
        events, invalid = [], []
        for number, line in enumerate(log.read_bytes().decode("utf-8", errors="backslashreplace").splitlines(), 1):
            try:
                events.append(json.loads(line))
            except json.JSONDecodeError:
                invalid.append(number)
        stats = usage(events)
        seconds = None
        for name in ["verdict.json", "phase-result.json", "model-exit.json"]:
            path = log.with_name(name)
            if path.exists():
                timing = json.loads(path.read_text())
                seconds = timing.get("wall_seconds", timing.get("elapsed_seconds"))
                if seconds is not None:
                    break
        rows.append({"path": str(log), "batch": log.relative_to(root).parts[0], "usage": stats,
                     "tool_calls": len(calls(events)), "call_and_immediate_check_seconds": seconds,
                     "malformed_lines": invalid, "final_turn_completed": any(e.get("type") == "turn.completed" for e in events)})
    totals = {name: sum(row["usage"][name] or 0 for row in rows) for name in ["input_tokens", "cached_input_tokens", "output_tokens", "reasoning_output_tokens_subset"]}
    unknown = [row["path"] for row in rows if not row["usage"]["known"]]
    return {"at": datetime.now(timezone.utc).isoformat(), "actual_model_process_attempts": len(rows),
            **totals, "known_input_plus_output_tokens": totals["input_tokens"] + totals["output_tokens"],
            "usage_unknown_attempts": unknown, "totals_status": "partial known usage" if unknown else "complete recorded CLI usage",
            "actual_currency_cost": None, "currency_status": "CLI does not expose attributable billing; unknown not0, no API-price estimate",
            "tool_calls": sum(row["tool_calls"] for row in rows),
            "call_and_immediate_check_seconds": sum(row["call_and_immediate_check_seconds"] or 0 for row in rows),
            "timing_unknown_attempts": [row["path"] for row in rows if row["call_and_immediate_check_seconds"] is None],
            "timing_definition": "Per-process measured interval from CLI launch through immediate independent check when included by the runner; native cycle and development Goal elapsed are separate.",
            "includes_failed_attempts": True, "recorded_human_model_edits": len(confirmations),
            "human_edit_evidence": [str(p) for p in confirmations], "unreconciled_active_model_metadata": unreconciled,
            "human_edit_source": "pilot2 user-confirmed manual window move; original chain safety failure preserved",
            "agent_manual_parameter_edits_counted_as_AI_success": 0, "attempts": rows}


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--runs", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    value = ledger(args.runs)
    args.out.write_text(json.dumps(value, ensure_ascii=False, indent=2) + "\n")
    print(json.dumps({k: v for k, v in value.items() if k != "attempts"}, ensure_ascii=False))
