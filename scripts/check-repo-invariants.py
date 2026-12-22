#!/usr/bin/env python3
"""Mechanical repository invariant checks for OpenArchi CI and local workflows.

Checks four classes of agent/repo invariants:
1. Private test assets and fallback notes are never tracked or staged in git.
2. Dropdown arrows in `src/app/` reuse `menu_ui::dropdown` instead of `▾`/`▼` glyphs
   (with an explicit allowlist for `layers_ui.rs` table sort indicators).
3. Temp filenames with `.tmp` under `src/` and `crates/` do not interpolate full
   64-char hex hashes/digests without slicing (Windows MAX_PATH guardrail).
4. Agent-facing markdown files (`AGENTS.md`, `CONTRIBUTING.md`, `skills/**/*.md`,
   `docs/agent-refs/*.md`) do not contain broken relative links or stale repo paths.
"""
from __future__ import annotations

import argparse
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

PRIVATE_PATH_PATTERNS = (
    re.compile(r"干校体量"),
    re.compile(r"^OpenArchi-南庭之家持续深化项目/"),
    re.compile(r"^OpenArchi-阶段产品评审-"),
    re.compile(r"^\.smoke-.*\.png$"),
    re.compile(r"^docs/development/intelligent-design-foundation/"),
    re.compile(r"^OpenArchi-.*\.(?:md|json)$"),
)

DROPDOWN_GLYPHS = ("▾", "▼")
DROPDOWN_SORT_ALLOWLIST = re.compile(r"LayerSort::[A-Za-z0-9_]*Desc\b")

HASH_IDENT_RE = re.compile(r"\b(?:sha256|digest|request_id|payload_hash|fingerprint)\b")
TRUNCATION_RE = re.compile(r"(?:\[\s*\.\.\s*\d+\s*\]|\.take\(|short)")

MD_LINK_RE = re.compile(r"!?\[[^\]]*\]\(([^)\s]+)\)")
BACKTICK_CODE_RE = re.compile(r"`([^`\n]+)`")
REPO_PATH_RE = re.compile(
    r"^(?:src|crates|scripts|tests|skills|locales|docs)/[A-Za-z0-9_./-]+\.(?:rs|py|sh|md|json|toml|yaml)$"
)

# Kernel modules and headless integration tests were physically relocated into
# the `openarchi-core` crate. Documentation may still spell them with their
# historical root-relative paths; accept those when the kernel copy exists.
RELOCATED_PREFIXES = {
    "src/": "crates/openarchi-core/src/",
    "tests/": "crates/openarchi-core/tests/",
}


def repo_path_exists(root: Path, token: str) -> bool:
    if (root / token).exists():
        return True
    for old, new in RELOCATED_PREFIXES.items():
        if token.startswith(old):
            if (root / (new + token[len(old) :])).exists():
                return True
    return False


def git_paths(root: Path) -> set[str]:
    paths: set[str] = set()
    for args in (["ls-files"], ["diff", "--cached", "--name-only"]):
        proc = subprocess.run(
            ["git", *args],
            cwd=root,
            capture_output=True,
            text=True,
            check=False,
        )
        if proc.returncode != 0:
            raise RuntimeError(f"git {' '.join(args)} failed: {proc.stderr.strip()}")
        for line in proc.stdout.splitlines():
            line = line.strip()
            if line:
                paths.add(line)
    return paths


def check_private_assets(root: Path, paths: set[str] | None = None) -> list[str]:
    issues: list[str] = []
    candidate_paths = paths if paths is not None else git_paths(root)
    for rel in sorted(candidate_paths):
        for pat in PRIVATE_PATH_PATTERNS:
            if pat.search(rel):
                issues.append(f"private asset tracked or staged in git: {rel}")
                break
    return issues


def check_dropdown_glyphs(root: Path) -> list[str]:
    issues: list[str] = []
    app_dir = root / "src" / "app"
    if not app_dir.is_dir():
        return issues
    for path in sorted(app_dir.rglob("*.rs")):
        rel = path.relative_to(root).as_posix()
        if path.name.endswith("_tests.rs"):
            continue
        lines = path.read_text(encoding="utf-8").splitlines()
        for lineno, line in enumerate(lines, 1):
            stripped = line.lstrip()
            if stripped.startswith("//"):
                continue
            if not any(g in line for g in DROPDOWN_GLYPHS):
                continue
            if rel == "src/app/layers_ui.rs" and DROPDOWN_SORT_ALLOWLIST.search(line):
                continue
            issues.append(
                f"{rel}:{lineno}: disallowed dropdown glyph (`▾`/`▼`); reuse `app::menu_ui::dropdown`"
            )
    return issues


def check_max_path_temp_files(root: Path) -> list[str]:
    issues: list[str] = []
    # Kernel sources now live under `crates/openarchi-core/src/`; scan both trees
    # so the Windows MAX_PATH guardrail keeps covering the relocated `.tmp` sites.
    source_files: list[Path] = []
    for base in (root / "src", root / "crates"):
        if not base.is_dir():
            continue
        source_files.extend(sorted(base.rglob("*.rs")))
    if not source_files:
        return issues
    for path in source_files:
        rel = path.relative_to(root).as_posix()
        lines = path.read_text(encoding="utf-8").splitlines()
        for idx, line in enumerate(lines):
            if ".tmp" not in line or line.lstrip().startswith("//"):
                continue
            window_start = max(0, idx - 2)
            window_end = min(len(lines), idx + 6)
            snippet = "\n".join(lines[window_start:window_end])
            if "format!" not in snippet:
                continue
            if HASH_IDENT_RE.search(snippet) and not TRUNCATION_RE.search(snippet):
                issues.append(
                    f"{rel}:{idx + 1}: `.tmp` filename interpolates untruncated hash/digest identifier; truncate (e.g. `&id[..12]`) to stay within Windows MAX_PATH"
                )
    return issues


def agent_markdown_files(root: Path) -> list[Path]:
    files: list[Path] = []
    for name in ("AGENTS.md", "CONTRIBUTING.md"):
        p = root / name
        if p.is_file():
            files.append(p)
    for subdir in ("skills", "docs/agent-refs"):
        d = root / subdir
        if d.is_dir():
            files.extend(sorted(d.rglob("*.md")))
    return files


def check_markdown_links(root: Path) -> list[str]:
    issues: list[str] = []
    for md in agent_markdown_files(root):
        rel_md = md.relative_to(root).as_posix()
        lines = md.read_text(encoding="utf-8").splitlines()
        in_fence = False
        for lineno, line in enumerate(lines, 1):
            if line.lstrip().startswith("```"):
                in_fence = not in_fence
                continue
            if in_fence:
                continue
            for match in MD_LINK_RE.finditer(line):
                target = match.group(1).strip()
                if (
                    not target
                    or target.startswith(("#", "http://", "https://", "mailto:", "file://", "/"))
                    or any(ch in target for ch in ("*", "<", ">", "{", "}"))
                ):
                    continue
                target_path = target.split("#", 1)[0]
                if not target_path:
                    continue
                resolved_rel = (md.parent / target_path).resolve()
                resolved_root = (root / target_path).resolve()
                if not resolved_rel.exists() and not resolved_root.exists():
                    issues.append(f"{rel_md}:{lineno}: broken relative link target `{target}`")
            for match in BACKTICK_CODE_RE.finditer(line):
                token = match.group(1).strip()
                if REPO_PATH_RE.match(token) and not repo_path_exists(root, token):
                    issues.append(f"{rel_md}:{lineno}: missing referenced repo path `{token}`")
    return issues


def run_all(root: Path = ROOT, git_files: set[str] | None = None) -> list[str]:
    issues: list[str] = []
    issues.extend(check_private_assets(root, paths=git_files))
    issues.extend(check_dropdown_glyphs(root))
    issues.extend(check_max_path_temp_files(root))
    issues.extend(check_markdown_links(root))
    return issues


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Check OpenArchi repository invariants.")
    parser.add_argument("--root", type=Path, default=ROOT, help="Repository root path.")
    args = parser.parse_args(argv)
    issues = run_all(args.root.resolve())
    if issues:
        for item in issues:
            print(f"repo-invariants: ERROR: {item}", file=sys.stderr)
        print(f"repo-invariants: FAILED ({len(issues)} issue(s))", file=sys.stderr)
        return 1
    print("repo-invariants: OK")
    return 0


if __name__ == "__main__":
    sys.exit(main())
