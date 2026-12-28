//! Sandbox tests that mint factory vaults from the real `near_vault` contract.

mod common;

use common::near_vault_build::real_near_vault_wasm;
use near_sdk::json_types::{Base64VecU8, U128};
use near_sdk::{CryptoHash, GlobalContractId};
use near_workspaces::network::Sandbox;
use near_workspaces::types::NearToken;
use near_workspaces::{Account, Contract, ContractState, Worker};
use sha2::{Digest, Sha256};

const PUBLISHER_WASM_PATH: &str = "tests/res/global_publisher.wasm";
const DEFAULT_FEE: u128 = 10u128.pow(25);

fn wasm_hash(bytes: &[u8]) -> CryptoHash {
    let digest = Sha256::digest(bytes);
    let mut hash = [0u8; 32];
    hash.copy_from_slice(&digest);
    hash
}

fn global_storage_deposit(code_len: usize) -> NearToken {
    NearToken::from_yoctonear(10u128.pow(20) * code_len as u128)
}

async fn publish_wasm_by_hash(
    worker: &Worker<Sandbox>,
    wasm: &[u8],
) -> Result<CryptoHash, Box<dyn std::error::Error>> {
    let publisher_wasm = std::fs::read(PUBLISHER_WASM_PATH)?;
    let publisher = worker.dev_deploy(&publisher_wasm).await?;
    let outcome = publisher
        .call("publish_by_hash")
        .args_json(serde_json::json!({ "code": Base64VecU8(wasm.to_vec()) }))
        .deposit(global_storage_deposit(wasm.len()).saturating_add(NearToken::from_near(1)))
        .max_gas()
        .transact()
        .await?;
    assert!(
        outcome.is_success(),
        "publish_by_hash failed: {:?}",
        outcome.into_result().err()
    );
    Ok(wasm_hash(wasm))
}

async fn init_factory(
    worker: &Worker<Sandbox>,
    owner: &Account,
    vault_global_contract: GlobalContractId,
) -> Result<Contract, Box<dyn std::error::Error>> {
    let wasm = near_workspaces::compile_project("./").await?;
    let factory = worker.dev_deploy(&wasm).await?;
    let outcome = factory
        .call("new")
        .args_json(serde_json::json!({
            "owner_id": owner.id(),
            "vault_minting_fee": U128(DEFAULT_FEE),
            "vault_global_contract": vault_global_contract,
        }))
        .max_gas()
        .transact()
        .await?;
    assert!(
        outcome.is_success(),
        "factory init failed: {:?}",
        outcome.into_result().err()
    );
    Ok(factory)
}

async fn mint_vault(user: &Account, factory: &Contract) -> Result<(), Box<dyn std::error::Error>> {
    let outcome = user
        .call(factory.id(), "mint_vault")
        .deposit(NearToken::from_yoctonear(DEFAULT_FEE))
        .max_gas()
        .transact()
        .await?;
    assert!(
        outcome.is_success(),
        "mint_vault failed: {:?}",
        outcome.into_result().err()
    );
    Ok(())
}

async fn assert_real_vault(
    worker: &Worker<Sandbox>,
    factory: &Contract,
    user: &Account,
    index: u64,
    expected_global_id: &GlobalContractId,
    expected_code_hash: CryptoHash,
) -> Result<(), Box<dyn std::error::Error>> {
    let vault_id: near_workspaces::AccountId = format!("vault-{index}.{}", factory.id()).parse()?;
    let vault_account = worker.view_account(&vault_id).await?;
    match vault_account.contract_state {
        ContractState::GlobalHash(hash) => assert_eq!(hash.0, expected_code_hash),
        state => {
            panic!("expected vault {vault_id} to reference a global contract hash, got {state:?}")
        }
    }

    let vault_global_id: GlobalContractId = worker
        .view(&vault_id, "get_global_contract_id")
        .await?
        .json()?;
    assert_eq!(&vault_global_id, expected_global_id);

    let vault_state: serde_json::Value = worker.view(&vault_id, "get_vault_state").await?.json()?;
    assert_eq!(
        vault_state.get("owner").and_then(serde_json::Value::as_str),
        Some(user.id().as_str())
    );
    assert_eq!(
        vault_state.get("index").and_then(serde_json::Value::as_u64),
        Some(index)
    );
    let state_global_id: GlobalContractId = serde_json::from_value(
        vault_state
            .get("global_contract_id")
            .cloned()
            .ok_or("get_vault_state missing global_contract_id")?,
    )?;
    assert_eq!(&state_global_id, expected_global_id);

    Ok(())
}

#[tokio::test]
async fn integration_mint_real_near_vault_global_contract() -> Result<(), Box<dyn std::error::Error>>
{
    let vault_wasm = real_near_vault_wasm();
    let worker = near_workspaces::sandbox().await?;
    let owner = worker.dev_create_account().await?;
    let user_a = worker.dev_create_account().await?;
    let user_b = worker.dev_create_account().await?;

    let code_hash = publish_wasm_by_hash(&worker, vault_wasm).await?;
    let vault_global_contract = GlobalContractId::CodeHash(code_hash);
    let factory = init_factory(&worker, &owner, vault_global_contract.clone()).await?;

    let got_global: GlobalContractId = factory.view("get_vault_global_contract").await?.json()?;
    assert_eq!(got_global, vault_global_contract);

    mint_vault(&user_a, &factory).await?;
    mint_vault(&user_b, &factory).await?;

    assert_real_vault(
        &worker,
        &factory,
        &user_a,
        0,
        &vault_global_contract,
        code_hash,
    )
    .await?;
    assert_real_vault(
        &worker,
        &factory,
        &user_b,
        1,
        &vault_global_contract,
        code_hash,
    )
    .await?;

    let count: u64 = factory.view("get_vault_count").await?.json()?;
    assert_eq!(count, 2);

    let vault0: String = factory
        .view("get_vault_account_id")
        .args_json(serde_json::json!({ "index": 0u64 }))
        .await?
        .json()?;
    let vault1: String = factory
        .view("get_vault_account_id")
        .args_json(serde_json::json!({ "index": 1u64 }))
        .await?
        .json()?;
    assert_eq!(vault0, format!("vault-0.{}", factory.id()));
    assert_eq!(vault1, format!("vault-1.{}", factory.id()));

    Ok(())
}
