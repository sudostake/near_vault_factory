# near_vault_factory

NEAR factory that mints per-user vault accounts. Each vault reuses one published `near_vault` WASM blob through [NEP-0591 global contracts](https://docs.near.org/smart-contracts/global-contracts) instead of storing a full copy of the vault code on every subaccount.

This repository is the standalone successor of `contracts/factory` in [sudostake/near_contracts](https://github.com/sudostake/near_contracts). Vault business logic lives in [sudostake/near_vault](https://github.com/sudostake/near_vault).

## How minting works

1. Build `near_vault` WASM.
2. Publish that WASM once as a global contract:
   - **by code hash** for immutable vaults (recommended for mainnet)
   - **by account ID** if later vaults should follow upgrades published under that account
3. Deploy and initialize this factory with the owner, minting fee, and vault code hash.
4. Users call `mint_vault` and attach exactly the minting fee (default **10 NEAR**).
5. The factory creates `vault-<index>.<factory>`, transfers a 0.1 NEAR storage deposit, attaches the global vault contract with `use_global_contract` or `use_global_contract_by_account_id`, and calls vault `new(owner, index, global_contract_id)`.
6. The factory increments `vault_count` only. It does not keep an on-chain list or map of minted vaults. Each vault stores the `global_contract_id` it was initialized with, and the `vault_minted` event includes the same identifier for indexers.

The factory never embeds vault WASM. Factory storage stays O(1): owner, fee, current global contract ID, and the next vault index. Vaults are differentiated by the exact NEP-0591 identifier they were minted from, not by a hardcoded version number.

## SDK and runtime requirements

- `near-sdk` **5.33.0**. `GlobalContractId`, `Promise::use_global_contract`, and `Promise::use_global_contract_by_account_id` are unconditional since 5.25.0. The `global-contracts` Cargo feature is still accepted, and it does nothing.
- Reproducible builds use `sourcescan/cargo-near:0.24.1-rust-1.101.0` (`sha256:062eb093e321024f59bc4c7c586438563921fa610cefcbfc0669c043c45b4882`). That image is Rust 1.101, above `near-sdk` 5.33.0's MSRV of 1.95, and ships `cargo-near` 0.24.1.
- Global contract actions require a NEAR runtime with NEP-0591 support (nearcore 2.7+ / protocol versions that enable `DeployGlobalContract` and `UseGlobalContract`). Testnet and mainnet currently support these actions.
- Integration tests use `near-workspaces` **0.24.2**. Version 0.20 cannot execute the global-contract host functions in sandbox.

## Vault WASM packaging across the split repos

The factory and vault are separate repositories:

| Artifact | Source | Used for |
| --- | --- | --- |
| Production `near_vault` WASM | Build from `sudostake/near_vault` | Publish as a global contract on testnet/mainnet |
| `tests/res/vault.wasm` | Minimal stub in this repo (`tests/contracts/vault_stub`) | `cargo test` in CI without a sibling checkout |
| `tests/res/global_publisher.wasm` | Test helper in this repo | Publishes the stub as a global contract in sandbox |

The vault initializer expected by `mint_vault` is:

```text
new(owner: AccountId, index: u64, global_contract_id: GlobalContractId)
```

`global_contract_id` is the NEP-0591 identifier the factory used for that mint:

```json
{ "hash": "<base58 vault code hash>" }
```

or

```json
{ "account_id": "vault-code.sudostake.near" }
```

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

# Optional: publish by account ID if vaults should track upgrades
# near contract deploy-as-global use-file res/vault.wasm as-global-account-id vault-code.sudostake.near \
#   network-config <network> sign-with-keychain send

# 3. Compute the vault code hash (must match the published global contract)
sha256sum res/vault.wasm

# 4. Build and deploy the factory
cargo near build
cargo near deploy build-reproducible-wasm sudostake.near
```

Initialize the factory from the factory account (`new` is private):

```bash
near contract call-function as-transaction sudostake.near new \
  json-args '{"owner_id":"<owner>","vault_minting_fee":"10000000000000000000000000","initial_vault_code_hash":[<32 hash bytes>]}' \
  prepaid-gas '100.0 Tgas' attached-deposit '0 NEAR' \
  sign-as sudostake.near network-config mainnet sign-with-keychain send
```

If the vault was published by account ID, the owner can switch minting mode after init:

```bash
near contract call-function as-transaction sudostake.near update_vault_global_account_id \
  json-args '{"account_id":"vault-code.sudostake.near"}' \
  prepaid-gas '30.0 Tgas' attached-deposit '0 NEAR' \
  sign-as <owner> network-config mainnet sign-with-keychain send
```

Hash mode pins every newly minted vault to one immutable code hash. Account-ID mode makes later mints follow whatever code is currently published under that account. Each vault keeps the `GlobalContractId` it was initialized with. The factory itself only remembers the identifier used for the next mint.

## Contract methods

- `new(owner_id, vault_minting_fee, initial_vault_code_hash)` — private initializer
- `mint_vault()` — payable; attach exactly the minting fee
- `update_vault_minting_fee(vault_minting_fee)` — owner only
- `update_vault_code_hash(vault_code_hash)` — owner only; hash mode
- `update_vault_global_account_id(account_id)` — owner only; account-ID mode
- `withdraw_available_balance(recipient)` — owner only
- `transfer_ownership(new_owner_id)` — owner only

Views: `get_owner_id`, `get_vault_minting_fee`, `get_default_vault_minting_fee`, `get_vault_code_hash`, `get_vault_global_contract`, `get_vault_count`, `get_vault_account_id`, `get_contract_state`, `storage_byte_cost`.

`get_vault_account_id(index)` is a pure helper that returns `vault-<index>.<factory>`. It does not read a stored vault registry.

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

The committed fixtures in `tests/res/` are enough for CI. Rebuild them only after changing the stub or publisher contracts.

## How to deploy

```bash
cargo near deploy build-reproducible-wasm <account-id>
```

## Useful links

- [cargo-near](https://github.com/near/cargo-near)
- [NEAR global contracts](https://docs.near.org/smart-contracts/global-contracts)
- [NEAR Rust SDK](https://docs.near.org/sdk/rust/introduction)
- [near_vault](https://github.com/sudostake/near_vault)
