"""Standard-start generator, separate from scoring AI. Uses original shared model.

Expected answers stay in the developer workspace. Only resulting baseline model
is supplied to modification runs. Never credit these writes as automatic success.
"""
import argparse
import json
import subprocess
from pathlib import Path
from spec import expected
from judge import assess

REPO = Path(__file__).resolve().parents[2]


def request(project, stage):
    spec = expected(project, stage)
    creates = []
    for role, item in spec["elements"].items():
        shape = item["shape"]
        kind = shape["kind"]
        if kind == "Wall":
            geometry = {"type": "wall", **{k: v for k, v in shape.items() if k != "kind"}}
        elif kind == "Slab":
            geometry = {"type": "slab", "outline": item["outline"], "holes": item["holes"],
                        "thickness": shape["thickness"], "elevation": item["elevation"]}
        elif kind == "Opening":
            geometry = {"type": "opening", "host": {"kind": "temporary", "value": item["host_role"]},
                        **{k: v.lower() if k == "opening" else v for k, v in shape.items() if k != "kind"}}
        elif kind == "Stair":
            geometry = {"type": "stair", **shape["spec"]}
        else:
            raise ValueError(kind)
        creates.append({"name": role, "story": item["story"], "layer": 0, "material": "concrete", "geometry": geometry})
    return {"elevations": spec["stories"], "batch": {"version": 1, "creates": creates, "edits": []}}


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=False)
    results = []
    for project in ("P1", "P2", "P3"):
        for stage in range(3):
            prefix = args.output / f"{project}-stage{stage}"
            source = prefix.with_suffix(".request.json")
            destination = prefix.with_suffix(".project.json")
            source.write_text(json.dumps(request(project, stage), indent=2) + "\n")
            completed = subprocess.run([str(REPO / "target/debug/examples/ai_modeling_fixture"), str(source), str(destination)], capture_output=True, text=True)
            result = {"project": project, "stage": stage, "exit_code": completed.returncode,
                      "stderr": completed.stderr, "credit_as_AI": False}
            if completed.returncode == 0:
                derived = json.loads(destination.with_suffix(".derived.json").read_text())
                result["judge"] = assess(project, stage, json.loads(destination.read_text()), derived=derived)
            results.append(result)
            (args.output / "report.json").write_text(json.dumps(results, indent=2) + "\n")
    assert all(r["exit_code"] == 0 and r["judge"]["success"] for r in results), results
    print("9 standard-start projects validated by shared model and independent judge; zero AI trials")
