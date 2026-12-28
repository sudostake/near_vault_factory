#!/usr/bin/env bash
# Rebuild the committed test WASM fixtures used by unit/integration tests.
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT_DIR="${ROOT_DIR}/tests/res"
TOOLCHAIN="${CONTRACT_TOOLCHAIN:-1.101.0}"

mkdir -p "${OUT_DIR}"

build_contract() {
  local manifest="$1"
  local wasm_name="$2"
  local dest_name="$3"

  rustup run "${TOOLCHAIN}" cargo build \
    --manifest-path "${manifest}" \
    --target wasm32-unknown-unknown \
    --release \
    --locked

  local crate_dir
  crate_dir="$(dirname "${manifest}")"
  cp "${crate_dir}/target/wasm32-unknown-unknown/release/${wasm_name}" "${OUT_DIR}/${dest_name}"
  echo "Wrote ${OUT_DIR}/${dest_name}"
}

build_contract "${ROOT_DIR}/tests/contracts/vault_stub/Cargo.toml" "vault_stub.wasm" "vault.wasm"
build_contract "${ROOT_DIR}/tests/contracts/global_publisher/Cargo.toml" "global_publisher.wasm" "global_publisher.wasm"
