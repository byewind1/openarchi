#!/bin/sh
# Keep rustup's stable compiler; prefer the installed Cargo fork when available.
set -eu
if [ -x "$HOME/.cargo/bin/rustup" ]; then
  OPENARCHI_RUSTC=$("$HOME/.cargo/bin/rustup" which --toolchain stable rustc)
  OPENARCHI_CARGO=$("$HOME/.cargo/bin/rustup" which --toolchain stable cargo)
  if [ -x "$HOME/.cargo/bin/cargo" ] && \
     "$HOME/.cargo/bin/cargo" --version | grep -Fq 'huacnlee/cargo'; then
    OPENARCHI_CARGO="$HOME/.cargo/bin/cargo"
  fi
  export RUSTC="$OPENARCHI_RUSTC"
  export RUSTDOC="$(dirname "$OPENARCHI_RUSTC")/rustdoc"
  # cargo resolves cargo-clippy/rustfmt through PATH; keep it on the same stable toolchain.
  export PATH="$HOME/.cargo/bin:$(dirname "$OPENARCHI_RUSTC"):$PATH"
  exec "$OPENARCHI_CARGO" "$@"
fi
exec cargo "$@"
