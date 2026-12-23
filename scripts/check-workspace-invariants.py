#!/usr/bin/env python3
"""Zero-GUI dependency guard for the OpenArchi headless kernel crates.

The `openarchi-core` and `openarchi-cli` crates must stay buildable inside a
headless Linux container that has no X11/Wayland/GTK/libGL/libwebkit desktop
libraries. This script therefore proves two things:

1. The normal + build transitive dependency closure of both crates contains no
   GUI/windowing package (`egui`, `eframe`, `wgpu`, `rfd`, `objc2`,
   `objc2-app-kit`, `objc2-foundation`, `accesskit`, `accesskit_macos`,
   `winit`). `dev-dependencies` are deliberately excluded: test-only helpers may
   pull extra packages without making the shipped kernel link a desktop stack.
2. `crates/openarchi-core/src/` contains no live `eframe::` / `egui::` /
   `wgpu::` / `rfd::` code reference. Comments and documentation words remain
   allowed.

Usage:
    python3 scripts/check-workspace-invariants.py
    python3 scripts/check-workspace-invariants.py --self-test
    python3 scripts/check-workspace-invariants.py --root <repo-root> --metadata-json <file>

Environment:
    CARGO_TARGET_DIR / CARGO_HOME are inherited from the caller so this check
    reuses the same build cache as the surrounding `cargo` commands and does not
    re-download the registry.
"""
from __future__ import annotations

import argparse
import json
import os
import plistlib
import re
import subprocess
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

KERNEL_CRATES = ("openarchi-core", "openarchi-cli")

BANNED_CRATES = (
    "egui",
    "eframe",
    "wgpu",
    "rfd",
    "objc2",
    "objc2-app-kit",
    "objc2-foundation",
    "accesskit",
    "accesskit_macos",
    "winit",
)

BANNED_CODE_NAMESPACES = ("eframe", "egui", "wgpu", "rfd")
BANNED_CODE_RE = re.compile(r"\b(?:eframe|egui|wgpu|rfd)::")

KERNEL_SOURCE_DIR = Path("crates/openarchi-core/src")

APP_CRATES = ("openarchi-core", "openarchi-cli")

# A localised About label must interpolate the package version, never embed a
# numeric version literal. This catches the historical "Version 0.1" text.
ABOUT_VERSION_LITERAL_RE = re.compile(r"(?:版本|Version)\s*\d+\.\d+(?:\.\d+)?")

# The Python SDK is versioned independently of the app. Instead of pinning one
# literal, require every version declaration inside tools/python-sdk to agree
# with each other and to be valid SemVer (README/CHANGELOG wording is not a
# version source).
PYTHON_SDK_DIR = Path("tools/python-sdk")
PYTHON_SDK_INIT = PYTHON_SDK_DIR / "openarchi/__init__.py"
SEMVER_RE = re.compile(
    r"^(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)"
    r"(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?"
    r"(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?$"
)

# `dep_kinds.kind` is `null` for normal dependencies, "build" for build scripts
# and "dev" for dev-dependencies. Only normal and build edges are shipped code.
SHIPPED_DEP_KINDS = (None, "build")


class MetadataError(RuntimeError):
    """Raised when `cargo metadata` cannot be produced or parsed."""


def load_metadata(root: Path) -> dict:
    """Run `cargo metadata --locked` with the caller's CARGO_* environment."""
    cmd = ["cargo", "metadata", "--format-version", "1", "--locked"]
    env = dict(os.environ)
    env.setdefault("CARGO_TERM_COLOR", "never")
    try:
        proc = subprocess.run(
            cmd,
            cwd=root,
            capture_output=True,
            text=True,
            env=env,
            check=False,
        )
    except FileNotFoundError as exc:  # cargo missing from PATH
        raise MetadataError(f"cargo not found on PATH: {exc}") from exc
    if proc.returncode != 0:
        raise MetadataError(
            "`cargo metadata --format-version 1 --locked` failed with exit "
            f"{proc.returncode}:\n{proc.stderr.strip()}"
        )
    try:
        return json.loads(proc.stdout)
    except json.JSONDecodeError as exc:
        raise MetadataError(f"cargo metadata produced invalid JSON: {exc}") from exc


def package_index(metadata: dict) -> dict[str, str]:
    return {
        package["id"]: package.get("name", "<unknown>")
        for package in metadata.get("packages", [])
    }


def resolve_nodes(metadata: dict) -> dict[str, dict]:
    resolve = metadata.get("resolve") or {}
    if not resolve:
        raise MetadataError(
            "cargo metadata returned no `resolve` graph; run without --no-deps"
        )
    return {node["id"]: node for node in resolve.get("nodes", [])}


def shipped_edges(node: dict) -> list[tuple[str, str]]:
    """Return (package_id, dependency_name) for normal/build edges only."""
    edges: list[tuple[str, str]] = []
    for dep in node.get("deps", []):
        kinds = dep.get("dep_kinds") or []
        if not any(kind.get("kind") in SHIPPED_DEP_KINDS for kind in kinds):
            continue
        edges.append((dep["pkg"], dep.get("name", "?")))
    return edges


def find_banned_dependencies(
    metadata: dict,
    banned: tuple[str, ...] = BANNED_CRATES,
) -> list[list[str]]:
    """Return dependency chains (root -> ... -> banned package)."""
    names = package_index(metadata)
    nodes = resolve_nodes(metadata)
    banned_set = set(banned)

    roots = sorted(
        node_id for node_id, name in names.items() if name in KERNEL_CRATES
    )
    if not roots:
        raise MetadataError(
            "workspace does not contain kernel crates "
            f"{', '.join(KERNEL_CRATES)}"
        )

    chains: list[list[str]] = []
    seen_chains: set[tuple[str, ...]] = set()

    for root_id in roots:
        root_name = names[root_id]
        stack: list[tuple[str, list[str]]] = [(root_id, [root_name])]
        visited: set[str] = set()
        while stack:
            node_id, path = stack.pop()
            if node_id in visited:
                continue
            visited.add(node_id)
            name = names.get(node_id, "<unknown>")
            if name in banned_set and node_id != root_id:
                key = tuple(path)
                if key not in seen_chains:
                    seen_chains.add(key)
                    chains.append(path)
                # A banned package is reported once per chain; do not descend.
                continue
            for pkg_id, dep_name in shipped_edges(nodes.get(node_id, {})):
                if pkg_id not in names:
                    continue
                stack.append((pkg_id, [*path, dep_name]))
    return chains


def line_has_code_reference(line: str) -> bool:
    """True when a banned namespace appears outside a `//` comment."""
    comment_at = line.find("//")
    for match in BANNED_CODE_RE.finditer(line):
        if comment_at != -1 and match.start() > comment_at:
            continue
        return True
    return False


def scan_code_references(root: Path) -> list[str]:
    """Return `rel:lineno: ...` issues for live GUI namespace references."""
    src_dir = root / KERNEL_SOURCE_DIR
    if not src_dir.is_dir():
        return [
            f"{KERNEL_SOURCE_DIR.as_posix()}: kernel source directory is missing"
        ]
    issues: list[str] = []
    for path in sorted(src_dir.rglob("*.rs")):
        rel = path.relative_to(root).as_posix()
        for lineno, line in enumerate(
            path.read_text(encoding="utf-8").splitlines(), 1
        ):
            if line.lstrip().startswith("//"):
                continue
            if line_has_code_reference(line):
                issues.append(
                    f"{rel}:{lineno}: headless kernel source references a GUI "
                    f"namespace (`{'`/`'.join(BANNED_CODE_NAMESPACES)}`); keep "
                    "the kernel GUI-free"
                )
    return issues


def manifest_version(manifest: dict) -> str:
    """Resolve a manifest version, honouring `version.workspace = true`."""
    version = manifest.get("package", {}).get("version")
    if isinstance(version, str):
        return version
    return manifest["workspace"]["package"]["version"]


def check_python_sdk_version(root: Path) -> list[str]:
    """Require every version declaration inside `tools/python-sdk` to agree and
    to be valid SemVer, without pinning one literal. The SDK ships its own
    independent version, so a legitimate bump must not be treated as drift.
    """
    issues: list[str] = []
    declarations: list[tuple[str, str]] = []

    init = root / PYTHON_SDK_INIT
    if not init.is_file():
        return [f"{PYTHON_SDK_INIT.as_posix()}: missing SDK version source"]
    try:
        init_text = init.read_text(encoding="utf-8")
    except OSError as exc:
        return [f"{PYTHON_SDK_INIT.as_posix()}: cannot read: {exc}"]
    match = re.search(
        r"^__version__\s*=\s*['\"]([^'\"]+)['\"]", init_text, re.MULTILINE
    )
    if not match:
        issues.append(f"{PYTHON_SDK_INIT.as_posix()}: missing `__version__`")
    else:
        declarations.append((PYTHON_SDK_INIT.as_posix(), match.group(1)))

    pyproject = root / PYTHON_SDK_DIR / "pyproject.toml"
    if pyproject.is_file():
        rel = pyproject.relative_to(root).as_posix()
        try:
            data = tomllib.loads(pyproject.read_text(encoding="utf-8"))
        except (OSError, tomllib.TOMLDecodeError) as exc:
            issues.append(f"{rel}: cannot read: {exc}")
        else:
            project = data.get("project") or {}
            version = project.get("version") if isinstance(project, dict) else None
            if isinstance(version, str):
                declarations.append((rel, version))

    setup_cfg = root / PYTHON_SDK_DIR / "setup.cfg"
    if setup_cfg.is_file():
        rel = setup_cfg.relative_to(root).as_posix()
        try:
            cfg_text = setup_cfg.read_text(encoding="utf-8")
        except OSError as exc:
            issues.append(f"{rel}: cannot read: {exc}")
        else:
            found = re.search(r"^version\s*=\s*(\S+)", cfg_text, re.MULTILINE)
            if found:
                declarations.append((rel, found.group(1)))

    for rel, value in declarations:
        if not SEMVER_RE.match(value):
            issues.append(f"{rel}: SDK version {value!r} is not valid SemVer")

    distinct = {value for _, value in declarations}
    if len(distinct) > 1:
        rendered = ", ".join(f"{rel}={value}" for rel, value in declarations)
        issues.append(
            f"tools/python-sdk: version declarations disagree ({rendered})"
        )
    return issues


def check_version_consistency(root: Path) -> list[str]:
    """Assert the app version has one source and every derived copy matches it.

    `tools/python-sdk` publishes its own independent version: it is not tied to
    the app version, only required to be internally consistent and valid SemVer
    (see `check_python_sdk_version`).
    """
    issues: list[str] = []
    try:
        root_manifest = tomllib.loads(
            (root / "Cargo.toml").read_text(encoding="utf-8")
        )
        version = manifest_version(root_manifest)
    except (OSError, KeyError, tomllib.TOMLDecodeError) as exc:
        return [f"Cargo.toml: cannot resolve workspace version: {exc}"]

    for crate in APP_CRATES:
        rel = Path("crates") / crate / "Cargo.toml"
        try:
            crate_manifest = tomllib.loads(
                (root / rel).read_text(encoding="utf-8")
            )
        except (OSError, tomllib.TOMLDecodeError) as exc:
            issues.append(f"{rel.as_posix()}: cannot read manifest: {exc}")
            continue
        raw = crate_manifest.get("package", {}).get("version")
        if isinstance(raw, str) and raw != version:
            issues.append(
                f"{rel.as_posix()}: version {raw} != workspace version {version}"
            )
        elif not isinstance(raw, str) and not (
            isinstance(raw, dict) and raw.get("workspace") is True
        ):
            issues.append(
                f"{rel.as_posix()}: must use `version.workspace = true` "
                f"or match {version}"
            )

    display = (
        root_manifest.get("package", {})
        .get("metadata", {})
        .get("openarchi", {})
        .get("version-display")
    )
    if display != version:
        issues.append(
            f"Cargo.toml: [package.metadata.openarchi] version-display "
            f"{display!r} != version {version!r}"
        )

    plist_path = root / "packaging/Info.plist"
    try:
        info = plistlib.loads(plist_path.read_bytes())
        short = info.get("CFBundleShortVersionString")
    except (OSError, plistlib.InvalidFileException) as exc:
        issues.append(f"packaging/Info.plist: cannot read: {exc}")
    else:
        if short != version:
            issues.append(
                f"packaging/Info.plist: CFBundleShortVersionString {short!r} "
                f"!= version {version!r}"
            )

    app_dir = root / "src/app"
    for path in sorted(app_dir.rglob("*.rs")) if app_dir.is_dir() else []:
        rel = path.relative_to(root).as_posix()
        for lineno, line in enumerate(
            path.read_text(encoding="utf-8").splitlines(), 1
        ):
            if ABOUT_VERSION_LITERAL_RE.search(line):
                issues.append(
                    f"{rel}:{lineno}: hardcoded About version literal; "
                    "interpolate env!(\"CARGO_PKG_VERSION\") instead"
                )

    locales = root / "locales"
    for path in sorted(locales.glob("*.json")) if locales.is_dir() else []:
        rel = path.relative_to(root).as_posix()
        for lineno, line in enumerate(
            path.read_text(encoding="utf-8").splitlines(), 1
        ):
            if re.search(r"\b0\.1\.0\b", line):
                issues.append(
                    f"{rel}:{lineno}: stale hardcoded version 0.1.0 in locale text"
                )

    issues.extend(check_python_sdk_version(root))

    return issues


def summarise(metadata: dict) -> str:
    names = package_index(metadata)
    nodes = resolve_nodes(metadata)
    shipped: set[str] = set()
    for root_id, root_name in names.items():
        if root_name not in KERNEL_CRATES:
            continue
        stack = [root_id]
        while stack:
            node_id = stack.pop()
            if node_id in shipped:
                continue
            shipped.add(node_id)
            for pkg_id, _ in shipped_edges(nodes.get(node_id, {})):
                if pkg_id in names:
                    stack.append(pkg_id)
    return (
        f"workspace-invariants: checked {len(shipped)} normal/build packages in "
        f"the {' + '.join(KERNEL_CRATES)} closure; no banned GUI package found"
    )


def self_test() -> int:
    """Exercise the blacklist detection on synthetic metadata graphs."""
    failures: list[str] = []

    def node(node_id: str, deps: list[tuple[str, str, object]]) -> dict:
        return {
            "id": node_id,
            "deps": [
                {
                    "name": dep_name,
                    "pkg": pkg_id,
                    "dep_kinds": [{"kind": kind, "target": None}],
                }
                for pkg_id, dep_name, kind in deps
            ],
        }

    banned_graph = {
        "packages": [
            {"id": "core", "name": "openarchi-core"},
            {"id": "serde", "name": "serde"},
            {"id": "eframe", "name": "eframe"},
            {"id": "egui", "name": "egui"},
            {"id": "uihelper", "name": "some-ui-helper"},
            {"id": "devonly", "name": "winit"},
        ],
        "resolve": {
            "nodes": [
                node(
                    "core",
                    [
                        ("serde", "serde", None),
                        ("eframe", "eframe", None),
                        ("uihelper", "some-ui-helper", None),
                        ("devonly", "winit", "dev"),
                    ],
                ),
                node("serde", []),
                node("eframe", []),
                node("uihelper", [("egui", "egui", "build")]),
                node("egui", []),
                node("devonly", []),
            ]
        },
    }
    chains = find_banned_dependencies(banned_graph)
    rendered = [" -> ".join(chain) for chain in chains]
    if "openarchi-core -> eframe" not in rendered:
        failures.append(
            f"self-test: expected `openarchi-core -> eframe`, got {rendered}"
        )
    if "openarchi-core -> some-ui-helper -> egui" not in rendered:
        failures.append(
            "self-test: expected the transitive build-dependency chain "
            f"`openarchi-core -> some-ui-helper -> egui`, got {rendered}"
        )
    if any("winit" in chain for chain in chains):
        failures.append(
            "self-test: dev-dependency `winit` must not be walked, got "
            f"{rendered}"
        )

    clean_graph = {
        "packages": [
            {"id": "core", "name": "openarchi-core"},
            {"id": "cli", "name": "openarchi-cli"},
            {"id": "serde", "name": "serde"},
        ],
        "resolve": {
            "nodes": [
                node("core", [("serde", "serde", None)]),
                node("cli", [("core", "openarchi_core", None)]),
                node("serde", []),
            ]
        },
    }
    if find_banned_dependencies(clean_graph):
        failures.append("self-test: clean graph reported a banned dependency")

    if not line_has_code_reference("let handle = eframe::run_native(..);"):
        failures.append("self-test: missed a live `eframe::` code reference")
    if line_has_code_reference("// eframe:: and egui:: stay out of the kernel"):
        failures.append("self-test: flagged a pure comment line")
    if line_has_code_reference("let name = \"Metal\"; // no wgpu:: here"):
        failures.append("self-test: flagged a trailing-comment mention")

    if failures:
        for item in failures:
            print(f"workspace-invariants: SELF-TEST FAILED: {item}", file=sys.stderr)
        return 1
    print("workspace-invariants: self-test OK (blacklist chains and code scan behave)")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description=(
            "Guard the openarchi-core/openarchi-cli dependency closure against "
            "GUI crates and live GUI namespace references."
        )
    )
    parser.add_argument("--root", type=Path, default=ROOT, help="Repository root.")
    parser.add_argument(
        "--metadata-json",
        type=Path,
        default=None,
        help="Reuse a previously captured `cargo metadata` JSON instead of running cargo.",
    )
    parser.add_argument(
        "--self-test",
        action="store_true",
        help="Run the built-in blacklist/code-scan self-test and exit.",
    )
    args = parser.parse_args(argv)

    if args.self_test:
        return self_test()

    root = args.root.resolve()

    version_issues = check_version_consistency(root)
    if version_issues:
        print(
            "workspace-invariants: ERROR: version consistency check failed:",
            file=sys.stderr,
        )
        for item in version_issues:
            print(f"  {item}", file=sys.stderr)
    else:
        print("workspace-invariants: OK (single-source app version is consistent)")

    if args.metadata_json is not None:
        try:
            metadata = json.loads(args.metadata_json.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError) as exc:
            print(f"workspace-invariants: ERROR: {exc}", file=sys.stderr)
            return 2
    else:
        try:
            metadata = load_metadata(root)
        except MetadataError as exc:
            print(f"workspace-invariants: ERROR: {exc}", file=sys.stderr)
            return 2

    status = 1 if version_issues else 0
    try:
        chains = find_banned_dependencies(metadata)
    except MetadataError as exc:
        print(f"workspace-invariants: ERROR: {exc}", file=sys.stderr)
        return 2

    if chains:
        print(
            "workspace-invariants: ERROR: banned GUI package in the headless "
            "kernel dependency closure:",
            file=sys.stderr,
        )
        for chain in chains:
            print(f"  {' -> '.join(chain)}", file=sys.stderr)
        print(
            "workspace-invariants: FAILED "
            f"({len(chains)} forbidden dependency chain(s))",
            file=sys.stderr,
        )
        status = 1
    else:
        print(summarise(metadata))

    code_issues = scan_code_references(root)
    if code_issues:
        for item in code_issues:
            print(f"workspace-invariants: ERROR: {item}", file=sys.stderr)
        print(
            f"workspace-invariants: FAILED ({len(code_issues)} code reference issue(s))",
            file=sys.stderr,
        )
        status = 1
    elif status == 0:
        print(
            "workspace-invariants: OK (no GUI crate, no live GUI namespace in "
            f"{KERNEL_SOURCE_DIR.as_posix()})"
        )
    return status


if __name__ == "__main__":
    sys.exit(main())
