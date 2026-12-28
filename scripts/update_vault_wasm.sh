#!/usr/bin/env bash
# Build near_vault and copy the resulting WASM into this repository.
#
# Usage:
#   bash scripts/update_vault_wasm.sh [/path/to/near_vault]
#
# If no path is given, the script clones https://github.com/sudostake/near_vault
# into a temporary directory. The production factory does not embed this WASM;
# it stores only the global-contract identifier. The copied file is the fixture
# used by integration tests and as a local reference when publishing the global
# vault contract.
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
VAULT_DIR="${1:-}"
CLEANUP_DIR=""

if [[ -z "${VAULT_DIR}" ]]; then
  CLEANUP_DIR="$(mktemp -d)"
  VAULT_DIR="${CLEANUP_DIR}/near_vault"
  git clone --depth 1 https://github.com/sudostake/near_vault.git "${VAULT_DIR}"
fi

if [[ ! -f "${VAULT_DIR}/Cargo.toml" ]]; then
  echo "near_vault checkout not found at ${VAULT_DIR}" >&2
  exit 1
fi

if ! command -v cargo-near >/dev/null 2>&1 && ! cargo near --version >/dev/null 2>&1; then
  echo "cargo-near is required to build near_vault" >&2
  exit 1
fi

(
  cd "${VAULT_DIR}"
  cargo near build non-reproducible-wasm --locked
)

mkdir -p "${ROOT_DIR}/res" "${ROOT_DIR}/tests/res"

SRC=""
for candidate in \
  "${VAULT_DIR}/target/near/near_vault/near_vault.wasm" \
  "${VAULT_DIR}/target/near/near_vault.wasm" \
  "${VAULT_DIR}/target/wasm32-unknown-unknown/release/near_vault.wasm"
do
  if [[ -f "${candidate}" ]]; then
    SRC="${candidate}"
    break
  fi
done

if [[ -z "${SRC}" ]]; then
  echo "Could not find built near_vault WASM under ${VAULT_DIR}/target" >&2
  exit 1
fi

cp "${SRC}" "${ROOT_DIR}/res/vault.wasm"
echo "Copied production vault WASM to ${ROOT_DIR}/res/vault.wasm"
echo "Publish this file as a NEP-0591 global contract, then point the factory at the resulting hash or account ID."
echo "Integration tests continue to use the committed stub at tests/res/vault.wasm unless you replace it."

if [[ -n "${CLEANUP_DIR}" ]]; then
  rm -rf "${CLEANUP_DIR}"
fi
