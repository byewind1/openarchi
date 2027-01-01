#!/bin/sh
# Unified local full-target check: cargo fork version, formatting, all-targets compile, localization, and repo invariants.
#
# Usage:
#   ./scripts/check.sh          # full check: desktop + kernel, all targets, workspace tests
#   ./scripts/check.sh --quick  # fmt + compile + invariants only, no Rust tests
#   ./scripts/check.sh --core   # kernel fast path: openarchi-core + openarchi-cli + its tests
set -eu
ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$ROOT"

CORE_ONLY=0
QUICK=0
for arg in "$@"; do
  case "$arg" in
    --core) CORE_ONLY=1 ;;
    --quick) QUICK=1 ;;
    *)
      echo "error: unknown argument: $arg" >&2
      echo "usage: $0 [--quick|--core]" >&2
      exit 2
      ;;
  esac
done

version_out=$(./scripts/cargo.sh --version)
printf '%s\n' "$version_out"
case "$version_out" in
  *huacnlee/cargo*) ;;
  *)
    echo "error: ./scripts/cargo.sh did not resolve to huacnlee/cargo" >&2
    exit 1
    ;;
esac

if [ "$CORE_ONLY" -eq 1 ]; then
  ./scripts/cargo.sh fmt -p openarchi-core -p openarchi-cli -- --check
  ./scripts/cargo.sh check --locked --all-targets -p openarchi-core -p openarchi-cli
  ./scripts/cargo.sh test --locked -p openarchi-core -p openarchi-cli
else
  ./scripts/cargo.sh fmt --all -- --check
  ./scripts/cargo.sh check --locked --all-targets
  if [ "$QUICK" -eq 0 ]; then
    ./scripts/cargo.sh test --locked --workspace --no-fail-fast
  fi
fi
# Headless kernel guard: no GUI crates in the openarchi-core/openarchi-cli
# dependency closure and no live eframe/egui/wgpu/rfd references. Runs for both
# the `--core` fast path and the full desktop+core check.
python3 scripts/check-workspace-invariants.py
python3 scripts/check-localization.py
python3 scripts/check-repo-invariants.py
python3 -m unittest discover -s tests/tooling -p 'test_*.py'
if [ "$QUICK" -eq 1 ]; then
  echo "未运行 Rust 测试，不能作为验收依据"
fi
