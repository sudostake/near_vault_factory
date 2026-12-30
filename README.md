# near_vault_factory

NEAR factory that mints per-user vault accounts. Each vault reuses one published `near_vault` WASM blob through [NEP-0591 global contracts](https://docs.near.org/smart-contracts/global-contracts) instead of storing a full copy of the vault code on every subaccount.

This repository is the standalone successor of `contracts/factory` in [sudostake/near_contracts](https://github.com/sudostake/near_contracts). Vault business logic lives in [sudostake/near_vault](https://github.com/sudostake/near_vault).

## How minting works

1. Build `near_vault` WASM.
2. Publish that WASM once as an immutable global contract **by code hash**. The factory rejects account-ID global contracts, because every vault minted from one identifier must run the same bytecode.
3. Deploy and initialize this factory with the owner, minting fee, and `vault_global_contract` (`{ "hash": "<base58 vault code hash>" }`).
4. Users call `mint_vault` and attach exactly the minting fee (default **10 NEAR**) plus at least **80 Tgas** prepaid gas.
5. The factory creates `vault-<index>.<factory>`, transfers a 0.1 NEAR storage deposit, attaches the global vault contract with `use_global_contract`, and calls vault `new(owner, index, global_contract_id)`.
6. The factory increments `vault_count` only. It does not keep an on-chain list or map of minted vaults. Each vault stores the `global_contract_id` it was initialized with, and the `vault_minted` event includes the same identifier for indexers.

The factory never embeds vault WASM. Factory storage stays O(1): owner, fee, current global contract ID, and the next vault index. Vaults are differentiated by the exact NEP-0591 code hash they were minted from, not by a hardcoded version number.

## SDK and runtime requirements

- `near-sdk` **5.33.0**. `GlobalContractId` and `Promise::use_global_contract` are unconditional since 5.25.0. The `global-contracts` Cargo feature is still accepted, and it does nothing. This factory stores and attaches only `GlobalContractId::CodeHash`.
- Reproducible builds use `sourcescan/cargo-near:0.24.1-rust-1.101.0` (`sha256:062eb093e321024f59bc4c7c586438563921fa610cefcbfc0669c043c45b4882`). That image is Rust 1.101, above `near-sdk` 5.33.0's MSRV of 1.95, and ships `cargo-near` 0.24.1.
- Global contract actions require a NEAR runtime with NEP-0591 support (nearcore 2.7+ / protocol versions that enable `DeployGlobalContract` and `UseGlobalContract`). Testnet and mainnet currently support these actions.
- Integration tests use `near-workspaces` **0.24.2**. Version 0.20 cannot execute the global-contract host functions in sandbox.

## Vault WASM packaging across the split repos

The factory and vault are separate repositories:

| Artifact | Source | Used for |
| --- | --- | --- |
| Production `near_vault` WASM | Build from `sudostake/near_vault` | Publish as a global contract on testnet/mainnet |
| Real `near_vault` WASM built during tests | `sudostake/near_vault` `main`, compiled by the sandbox test helper | End-to-end minting against the production vault contract |
| `tests/res/vault.wasm` | Minimal stub in this repo (`tests/contracts/vault_stub`) | Fast factory sandbox tests that do not need the full vault |
| `tests/res/global_publisher.wasm` | Test helper in this repo | Publishes vault WASM as a global contract in sandbox |

The vault initializer expected by `mint_vault` is:

```text
new(owner: AccountId, index: u64, global_contract_id: GlobalContractId)
```

`global_contract_id` is the NEP-0591 code hash the factory used for that mint:

```json
{ "hash": "<base58 vault code hash>" }
```

`new` and `update_vault_global_contract` reject `{ "account_id": "..." }` with `Only immutable code-hash global contracts are supported`.

Rebuild the committed test fixtures with:

```bash
bash scripts/build_test_wasms.sh
```

Build production vault WASM from the vault repository:

```bash
# from a local checkout
bash scripts/update_vault_wasm.sh ../near_vault

# or clone the default branch
bash scripts/update_vault_wasm.sh
```

That script writes `res/vault.wasm`. `res/` is gitignored. CI does not need this file.

## Publish the global vault and factory

Replace `<network>` with `testnet` or `mainnet`. On mainnet the factory account is `sudostake.near`.

```bash
# 1. Build vault WASM
bash scripts/update_vault_wasm.sh ../near_vault

# 2. Publish the vault as an immutable global contract (by hash)
near contract deploy-as-global use-file res/vault.wasm as-global-hash <publisher-account> \
  network-config <network> sign-with-keychain send

# 3. Compute the vault code hash (must match the published global contract)
sha256sum res/vault.wasm

# 4. Build and deploy the factory
cargo near build
cargo near deploy build-reproducible-wasm sudostake.near
```

Initialize the factory from the factory account (`new` is private):

```bash
near contract call-function as-transaction sudostake.near new \
  json-args '{"owner_id":"<owner>","vault_minting_fee":"10000000000000000000000000","vault_global_contract":{"hash":"<base58 vault code hash>"}}' \
  prepaid-gas '10.0 Tgas' attached-deposit '0 NEAR' \
  sign-as sudostake.near network-config mainnet sign-with-keychain send
```

The owner can point later mints at a different published code hash:

```bash
near contract call-function as-transaction sudostake.near update_vault_global_contract \
  json-args '{"vault_global_contract":{"hash":"<base58 vault code hash>"}}' \
  prepaid-gas '10.0 Tgas' attached-deposit '0 NEAR' \
  sign-as <owner> network-config mainnet sign-with-keychain send
```

Each vault keeps the `GlobalContractId` it was initialized with. The factory itself only remembers the code hash used for the next mint. A successful update emits `vault_global_contract_updated` with the new `vault_global_contract`.

## Contract methods

- `new(owner_id, vault_minting_fee, vault_global_contract)` — private initializer; `vault_global_contract` must be a code hash
- `mint_vault()` — payable; attach exactly the minting fee and at least **80 Tgas** prepaid gas
- `update_vault_minting_fee(vault_minting_fee)` — owner only
- `update_vault_global_contract(vault_global_contract)` — owner only; code hash only
- `withdraw_available_balance(recipient)` — owner only
- `transfer_ownership(new_owner_id)` — owner only

Views: `get_owner_id`, `get_vault_minting_fee`, `get_default_vault_minting_fee`, `get_vault_global_contract`, `get_vault_count`, `get_vault_account_id`, `get_contract_state`, `storage_byte_cost`.

`get_vault_account_id(index)` is a pure helper that returns `vault-<index>.<factory>`. It does not read a stored vault registry.

## Gas

Static reservations are `measured sandbox worst case × 2`, rounded up to a whole Tgas. Measurements used near-workspaces with the real `sudostake/near_vault` WASM.

| Call | Old reservation | Measured worst case | New value |
| --- | --- | --- | --- |
| Vault receipt (`create_account` + transfer + `use_global_contract` + `new`) | 100 Tgas | 9.4976 Tgas | **20 Tgas** |
| `on_vault_minted` (failure/refund path) | 20 Tgas | 1.6357 Tgas | **4 Tgas** |
| `mint_vault` caller prepaid gas | none (placeholder constants) | 36 Tgas minimum that succeeded | **80 Tgas** recommended / required |

`mint_vault` rejects calls with less than 80 Tgas before incrementing `vault_count` or creating the vault account. The callback reservation covers the refund of `minting fee - 0.1 NEAR` when minting fails.

Owner and initializer calls burnt about 1.6–2.3 Tgas in sandbox. Attach **10 Tgas** for `new`, `update_vault_minting_fee`, `update_vault_global_contract`, `transfer_ownership`, and `withdraw_available_balance`.

## How to build locally

Install [`cargo-near`](https://github.com/near/cargo-near) and run:

```bash
cargo near build
```

Contract WASM is compiled with Rust 1.101 (`rust-toolchain.toml`), the same compiler as the reproducible-build image. Install the prebuilt [`cargo-near` 0.24.1](https://github.com/near/cargo-near/releases/tag/cargo-near-v0.24.1) binary. Its MSRV is Rust 1.95.

## How to test locally

Install Docker, [`cargo-near`](https://github.com/near/cargo-near), and set required kernel parameters:

```bash
bash scripts/set_kernel_params.sh
```

Run all tests (unit + integration):

```bash
cargo test
```

The committed fixtures in `tests/res/` still cover the stub-vault sandbox tests. Rebuild them only after changing the stub or publisher contracts.

### Real `near_vault` sandbox tests

`cargo test` also builds the real [`sudostake/near_vault`](https://github.com/sudostake/near_vault) contract and mints vaults against that WASM:

1. If `NEAR_VAULT_DIR` or `NEAR_VAULT_PATH` is set, the helper builds that checkout.
2. Otherwise it clones or updates `https://github.com/sudostake/near_vault` (`main`) into `target/near_vault_cache/near_vault`.
3. It compiles WASM with `cargo build --locked --target wasm32-unknown-unknown --release` from the vault checkout, so `near_vault`'s `.cargo/config.toml` (`--cfg near`) and `Cargo.lock` are used. The helper does not install `cargo-near` from source.
4. The compiled bytes are cached in-process with `OnceLock`, then published in sandbox as an immutable NEP-0591 global contract by code hash.
5. The factory is initialized with `GlobalContractId::CodeHash(vault_code_hash)`. After `mint_vault`, the test calls the real vault views `get_global_contract_id()` and `get_vault_state()` on `vault-0.<factory>` and `vault-1.<factory>`.

Point the helper at a local vault checkout:

```bash
NEAR_VAULT_DIR=../near_vault cargo test --test real_vault_tests
```

CI checks out `sudostake/near_vault` next to this repository and sets `NEAR_VAULT_DIR` to that path.

## How to deploy

```bash
cargo near deploy build-reproducible-wasm <account-id>
```

## Useful links

- [cargo-near](https://github.com/near/cargo-near)
- [NEAR global contracts](https://docs.near.org/smart-contracts/global-contracts)
- [NEAR Rust SDK](https://docs.near.org/sdk/rust/introduction)
- [near_vault](https://github.com/sudostake/near_vault)
