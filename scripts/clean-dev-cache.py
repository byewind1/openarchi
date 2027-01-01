#!/usr/bin/env python3
"""Conservative local Rust scratch cleanup; dry-run unless --apply is given."""
import argparse
import fcntl
import json
import os
from pathlib import Path
import shutil
import subprocess
import time

ROOT = Path(__file__).resolve().parent.parent


def candidates(root, cutoff):
    """Only Rust codegen objects and old incremental sessions, never evidence."""
    debug = root / "target/debug"
    if debug.resolve() != debug or not debug.is_dir():
        return
    deps = debug / "deps"
    if deps.is_dir() and not deps.is_symlink():
        for p in deps.glob("*.rcgu.o"):
            if not p.is_symlink() and p.is_file() and p.stat().st_mtime < cutoff:
                yield p
    incremental = debug / "incremental"
    if incremental.is_dir() and not incremental.is_symlink():
        for p in incremental.iterdir():
            if p.is_symlink() or not p.is_dir():
                continue
            entries = [p, *p.rglob("*")]
            if all(not q.is_symlink() and q.stat().st_mtime < cutoff for q in entries):
                yield p


def allocated(p):
    entries = [p] if p.is_file() else [p, *p.rglob("*")]
    return sum(q.stat().st_blocks * 512 for q in entries)


def inspect_processes(data):
    """Keep every argv byte; process arguments are not guaranteed UTF-8."""
    for line in data.splitlines():
        if not line.strip():
            continue
        parts = line.strip().split(None, 2)
        if len(parts) < 2 or not parts[0].isdigit():
            raise RuntimeError("Cannot inspect a process row; no cleanup performed")
        if parts[0] == str(os.getpid()).encode():
            continue
        command = parts[1].rsplit(b"/", 1)[-1]
        args = parts[2] if len(parts) > 2 else b""
        if command in {b"cargo", b"rustc", b"rustdoc"} or (
            command.startswith((b"python", b"sh", b"bash", b"zsh"))
            and any(token in args.split() for token in (
                b"scripts/ac29-workflow.py", b"scripts/package-macos.sh",
                b"./scripts/package-macos.sh", b"./scripts/cargo.sh"))
        ) or os.fsencode(str(ROOT / "target/debug") + "/") in line:
            raise RuntimeError(f"Active build/test process {parts[0].decode('ascii')} ({os.fsdecode(command)}); no cleanup performed")


def ensure_idle():
    result = subprocess.run(["ps", "-axo", "pid=,comm=,args="], capture_output=True)
    if result.returncode:
        raise RuntimeError("Cannot inspect running processes; no cleanup performed")
    inspect_processes(result.stdout)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--apply", action="store_true", help="delete the reported stale scratch files")
    parser.add_argument("--days", type=int, default=2, help="minimum age in days (at least 1; default 2)")
    args = parser.parse_args()
    if args.days < 1:
        parser.error("--days must be at least 1")
    cutoff = time.time() - args.days * 86400
    lock = None
    try:
        if args.apply:
            ensure_idle()
            lock_path = ROOT / "target/debug/.cargo-lock"
            if lock_path.is_symlink() or lock_path.parent.resolve() != lock_path.parent:
                raise RuntimeError("Unsafe build lock path; no cleanup performed")
            if not lock_path.parent.is_dir():
                print(json.dumps({"status": "nothing-to-clean"}))
                return 0
            lock = lock_path.open("a")
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            ensure_idle()
        paths = list(candidates(ROOT, cutoff))
        size = sum(allocated(p) for p in paths)
        if args.apply:
            for p in paths:
                if p.is_dir():
                    shutil.rmtree(p)
                else:
                    p.unlink()
        print(json.dumps({"status": "cleaned" if args.apply else "dry-run",
                          "candidates": len(paths), "candidate_allocated_bytes": size,
                          "size_note": "Sum of file allocation; hardlinks and filesystem snapshots may reduce actual freed space",
                          "minimum_age_days": args.days,
                          "scope": ["target/debug/deps/*.rcgu.o", "target/debug/incremental/*"],
                          "sample": [str(p.relative_to(ROOT)) for p in paths[:10]]}, indent=2))
        return 0
    except (OSError, RuntimeError) as error:
        print(json.dumps({"status": "skipped", "reason": str(error)}))
        return 2
    finally:
        if lock is not None:
            lock.close()


if __name__ == "__main__":
    raise SystemExit(main())
