#!/bin/sh
# Unified local full-target check: cargo fork version, formatting, all-targets compile, localization, and repo invariants.
set -eu
ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$ROOT"

version_out=$(./scripts/cargo.sh --version)
printf '%s\n' "$version_out"
case "$version_out" in
  *huacnlee/cargo*) ;;
  *)
    echo "error: ./scripts/cargo.sh did not resolve to huacnlee/cargo" >&2
    exit 1
    ;;
esac

./scripts/cargo.sh fmt --all -- --check
./scripts/cargo.sh check --locked --all-targets
python3 scripts/check-localization.py
python3 scripts/check-repo-invariants.py
