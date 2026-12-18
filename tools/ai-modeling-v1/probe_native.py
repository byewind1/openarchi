"""No-AI liveness check of the original native App/Editor while hidden."""
import argparse
import json
import os
from pathlib import Path
import time
from safety import Workspace, call, dump, fixture_request
from judge import assess

ACTIVE = None


def main():
    global ACTIVE
    parser = argparse.ArgumentParser()
    parser.add_argument("--fixtures", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--hidden", action="store_true")
    parser.add_argument("--idle-samples", type=int, choices=range(1, 121), default=12)
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=False)
    if args.hidden:
        os.environ["OPENARCHI_EVAL_HIDDEN"] = "1"
    else:
        os.environ.pop("OPENARCHI_EVAL_HIDDEN", None)
    base = json.loads((args.fixtures / "P1-stage0.project.json").read_text())
    base["elements"] = []
    base["next_id"] = 1
    for key in ("_openarchi_document_id", "_openarchi_save_id"):
        base.pop(key, None)
    workspace = Workspace(base, args.output)
    ACTIVE = workspace
    snapshots = []
    for _ in range(args.idle_samples):
        snapshots.append(workspace.snapshot())
        time.sleep(1)
    state = snapshots[-1]
    prepared = call(workspace.socket, "prepare_native_change", {"target": state["target"],
        "expected_revision": state["context"]["revision"], "change": fixture_request("P1", 0)["batch"]})
    receipt = call(workspace.socket, "commit_change", {"target": state["target"],
        "preview_id": prepared["preview_id"], "request_id": "no-ai-native-liveness"})
    actual = workspace.snapshot()
    saved = workspace.save_audit("result.json")
    project = json.loads((workspace.root / "projects/result.json").read_text())
    verdict = assess("P1", 0, project, base, None, actual["query"])
    assert verdict["success"], verdict
    reopened = call(workspace.socket, "reopen_project", {"target": actual["target"],
        "expected_revision": actual["context"]["revision"], "filename": "result.json"})
    after = workspace.snapshot()
    assert not after["context"]["dirty"] and len(after["query"]["elements"]) == 8
    assert after["target"]["project_id"] == state["target"]["project_id"]
    assert after["target"]["document_session_id"] != state["target"]["document_session_id"]
    for _ in range(args.idle_samples):
        snapshots.append(workspace.snapshot())
        time.sleep(1)
    visibility = workspace.root / "hidden-logic.json"
    observed_hidden = visibility.exists() and json.loads(visibility.read_text())["viewport_visible"] is False
    workspace.close()
    workspace.archive(args.output)
    (args.output / "active.json").rename(args.output / "ended-processes.json")
    passed = not args.hidden or observed_hidden
    dump(args.output / "result.json", {"passed": passed, "actual_AI_calls": 0,
        "observed_native_hidden": observed_hidden,
        "hidden_requested": args.hidden, "idle_snapshots": len(snapshots),
        "receipt": receipt, "save": saved, "reopen": reopened, "judge": verdict,
        "native_exit": workspace.process.returncode, "native_visual_acceptance": "not claimed"})
    assert passed, "Native window hidden state was not observed; other checks archived, host closed normally"
    print("Original hidden native App/Editor: idle read, typed create, derived quantities, save/reopen and normal close pass; zero AI calls")


if __name__ == "__main__":
    try:
        main()
    except Exception as error:
        if ACTIVE is not None:
            dump(ACTIVE.evidence / "probe-paused.json", {"error": repr(error), "native_pid": ACTIVE.process.pid,
                "native_exit": ACTIVE.process.poll(), "root": str(ACTIVE.root),
                "reason": "preserve original process for bounded liveness inspection; no writes replayed"})
            print(f"Probe failed; preserving original PID {ACTIVE.process.pid} for inspection at {ACTIVE.root}", flush=True)
            # Bounded inspection window; never launch a replacement host.
            for _ in range(180):
                if ACTIVE.process.poll() is not None or (ACTIVE.root / "FINISH_INSPECTION").exists():
                    break
                time.sleep(1)
        raise
