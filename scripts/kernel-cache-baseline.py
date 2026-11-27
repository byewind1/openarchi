#!/usr/bin/env python3
"""Sequential production CPU consumer timing; no GUI launch or package build."""
import argparse
import datetime
import hashlib
import json
from pathlib import Path
import platform
import re
import statistics
import subprocess

ROOT = Path(__file__).resolve().parents[1]


def source_identity():
    files = [ROOT / "Cargo.toml", ROOT / "Cargo.lock"]
    for directory in ("src", "examples", "locales"):
        files += sorted((ROOT / directory).rglob("*"))
    files.append(Path(__file__))
    return {str(p.relative_to(ROOT)): hashlib.sha256(p.read_bytes()).hexdigest()
            for p in files if p.is_file()}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--sizes", default="1000,10000,50000")
    parser.add_argument("--trials", type=int, default=3)
    args = parser.parse_args()
    sizes = [int(n) for n in args.sizes.split(",")]
    if args.trials < 1 or any(n not in (1000, 10000, 50000) for n in sizes):
        parser.error("use positive trials and fixed 1000/10000/50000 sizes")
    args.output.mkdir(parents=True, exist_ok=False)
    identity = source_identity()
    metadata = {"started_utc": datetime.datetime.now(datetime.timezone.utc).isoformat(),
                "source_files": identity, "machine": platform.platform(),
                "profile": "dev opt-level1 dependencies2; no GPU/egui frame timing",
                "binary_sha256": hashlib.sha256((ROOT / "target/debug/examples/kernel_cache_baseline").read_bytes()).hexdigest(),
                "cpu": subprocess.check_output(["/usr/sbin/sysctl", "-n", "machdep.cpu.brand_string"], text=True).strip(),
                "memory_bytes": int(subprocess.check_output(["/usr/sbin/sysctl", "-n", "hw.memsize"], text=True)),
                "sizes": sizes, "trials": args.trials}
    (args.output / "inputs.json").write_text(json.dumps(metadata, indent=2) + "\n")
    records = []
    expected = {}
    for count in sizes:
        for kind in ("walls", "mixed"):
            for trial in range(1, args.trials + 1):
                for mode in ("cold", "warm", "disabled"):
                    name = f"{kind}-{count}-{mode}-{trial}"
                    command = ["/usr/bin/time", "-l", str(ROOT / "target/debug/examples/kernel_cache_baseline"),
                               str(count), kind, mode]
                    result = subprocess.run(command, cwd=ROOT, capture_output=True, text=True, timeout=600)
                    (args.output / f"{name}.stdout.json").write_text(result.stdout)
                    (args.output / f"{name}.stderr.txt").write_text(result.stderr)
                    if result.returncode:
                        raise RuntimeError(f"{name} exit={result.returncode}; see stderr")
                    record = json.loads(result.stdout)
                    record["trial"] = trial
                    record["max_rss_bytes"] = int(re.search(r"(\d+)\s+maximum resident set size", result.stderr)[1])
                    for measurement in record["measurements"]:
                        if "output" in measurement:
                            key = (count, kind, measurement["phase"])
                            canonical = json.dumps(measurement["output"], sort_keys=True)
                            if key in expected and expected[key] != canonical:
                                raise AssertionError(f"{name} {key}: outputs differ across modes/trials")
                            expected[key] = canonical
                    records.append(record)
                    (args.output / "records.json").write_text(json.dumps(records, indent=2) + "\n")
                    print(f"{name} passed rss={record['max_rss_bytes']}B", flush=True)
    if source_identity() != identity:
        raise RuntimeError("source changed during measurement; receipt invalid")
    grouped = []
    for count in sizes:
        for kind in ("walls", "mixed"):
            for mode in ("cold", "warm", "disabled"):
                rows = [r for r in records if (r["count"], r["kind"], r["mode"]) == (count, kind, mode)]
                phases = {}
                for phase in rows[0]["measurements"]:
                    for metric in ("ms", "apply_ms", "undo_ms", "redo_ms"):
                        if metric not in phase:
                            continue
                        values = [next(p for p in r["measurements"] if p["phase"] == phase["phase"])[metric] for r in rows]
                        phases[f"{phase['phase']}.{metric}"] = {"median": statistics.median(values), "min": min(values), "max": max(values)}
                grouped.append({"count": count, "kind": kind, "mode": mode, "timing_ms": phases,
                                "max_rss_bytes": [r["max_rss_bytes"] for r in rows]})
    summary = {"status": "pass", "finished_utc": datetime.datetime.now(datetime.timezone.utc).isoformat(),
               "process_runs": len(records), "outputs_equal": True, "source_unchanged": True, "groups": grouped}
    (args.output / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")
    print(f"complete: {len(records)} independent process runs", flush=True)


if __name__ == "__main__":
    main()
