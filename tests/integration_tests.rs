use near_sdk::json_types::{Base58CryptoHash, Base64VecU8, U128};
use near_sdk::{CryptoHash, GlobalContractId};
use near_workspaces::network::Sandbox;
use near_workspaces::types::NearToken;
use near_workspaces::{Account, Contract, ContractState, Worker};
use sha2::{Digest, Sha256};

const VAULT_WASM_PATH: &str = "tests/res/vault.wasm";
const PUBLISHER_WASM_PATH: &str = "tests/res/global_publisher.wasm";
const DEFAULT_FEE: u128 = 10u128.pow(25);

fn wasm_hash(bytes: &[u8]) -> CryptoHash {
    let digest = Sha256::digest(bytes);
    let mut hash = [0u8; 32];
    hash.copy_from_slice(&digest);
    hash
}

fn global_storage_deposit(code_len: usize) -> NearToken {
    // Global contracts burn 0.0001 NEAR per byte (10x the regular storage price).
    NearToken::from_yoctonear(10u128.pow(20) * code_len as u128)
}

async fn deploy_publisher(
    worker: &Worker<Sandbox>,
) -> Result<Contract, Box<dyn std::error::Error>> {
    let wasm = std::fs::read(PUBLISHER_WASM_PATH)?;
    Ok(worker.dev_deploy(&wasm).await?)
}

async fn publish_vault_by_hash(
    worker: &Worker<Sandbox>,
) -> Result<(CryptoHash, Contract), Box<dyn std::error::Error>> {
    let vault_wasm = std::fs::read(VAULT_WASM_PATH)?;
    let publisher = deploy_publisher(worker).await?;
    let outcome = publisher
        .call("publish_by_hash")
        .args_json(serde_json::json!({ "code": Base64VecU8(vault_wasm.clone()) }))
        .deposit(global_storage_deposit(vault_wasm.len()).saturating_add(NearToken::from_near(1)))
        .max_gas()
        .transact()
        .await?;
    assert!(
        outcome.is_success(),
        "publish_by_hash failed: {:?}",
        outcome.into_result().err()
    );
    Ok((wasm_hash(&vault_wasm), publisher))
}

async fn publish_vault_by_account_id(
    worker: &Worker<Sandbox>,
) -> Result<Contract, Box<dyn std::error::Error>> {
    let vault_wasm = std::fs::read(VAULT_WASM_PATH)?;
    let publisher = deploy_publisher(worker).await?;
    let outcome = publisher
        .call("publish_by_account_id")
        .args_json(serde_json::json!({ "code": Base64VecU8(vault_wasm.clone()) }))
        .deposit(global_storage_deposit(vault_wasm.len()).saturating_add(NearToken::from_near(1)))
        .max_gas()
        .transact()
        .await?;
    assert!(
        outcome.is_success(),
        "publish_by_account_id failed: {:?}",
        outcome.into_result().err()
    );
    Ok(publisher)
}

async fn init_factory(
    worker: &Worker<Sandbox>,
    owner: &Account,
    fee: U128,
    vault_code_hash: CryptoHash,
) -> Result<Contract, Box<dyn std::error::Error>> {
    let wasm = near_workspaces::compile_project("./").await?;
    let factory = worker.dev_deploy(&wasm).await?;
    let outcome = factory
        .call("new")
        .args_json(serde_json::json!({
            "owner_id": owner.id(),
            "vault_minting_fee": fee,
            "initial_vault_code_hash": vault_code_hash,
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

#[tokio::test]
async fn integration_new_initialization() -> Result<(), Box<dyn std::error::Error>> {
    let worker = near_workspaces::sandbox().await?;
    let owner = worker.dev_create_account().await?;
    let (code_hash, _) = publish_vault_by_hash(&worker).await?;
    let factory = init_factory(&worker, &owner, U128(DEFAULT_FEE), code_hash).await?;

    let got_owner: String = factory.view("get_owner_id").await?.json()?;
    assert_eq!(got_owner, owner.id().to_string());

    let got_fee: U128 = factory.view("get_vault_minting_fee").await?.json()?;
    assert_eq!(got_fee.0, DEFAULT_FEE);

    let got_hash: CryptoHash = factory.view("get_vault_code_hash").await?.json()?;
    assert_eq!(got_hash, code_hash);

    let got_count: u64 = factory.view("get_vault_count").await?.json()?;
    assert_eq!(got_count, 0);

    Ok(())
}

#[tokio::test]
async fn integration_mint_vault_uses_global_contract_by_hash(
) -> Result<(), Box<dyn std::error::Error>> {
    let worker = near_workspaces::sandbox().await?;
    let owner = worker.dev_create_account().await?;
    let user = worker.dev_create_account().await?;
    let (code_hash, _) = publish_vault_by_hash(&worker).await?;
    let factory = init_factory(&worker, &owner, U128(DEFAULT_FEE), code_hash).await?;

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

    let vault_id: near_workspaces::AccountId = format!("vault-0.{}", factory.id()).parse()?;
    let vault_account = worker.view_account(&vault_id).await?;
    match vault_account.contract_state {
        ContractState::GlobalHash(hash) => assert_eq!(hash.0, code_hash),
        state => panic!(
            "expected vault to reference a global contract hash, got {:?}",
            state
        ),
    }

    let vault_owner: String = worker.view(&vault_id, "get_owner").await?.json()?;
    assert_eq!(vault_owner, user.id().to_string());

    let vault_index: u64 = worker.view(&vault_id, "get_index").await?.json()?;
    assert_eq!(vault_index, 0);

    let expected_id = GlobalContractId::CodeHash(Base58CryptoHash::from(code_hash));
    let vault_global_id: GlobalContractId = worker
        .view(&vault_id, "get_global_contract_id")
        .await?
        .json()?;
    assert_eq!(vault_global_id, expected_id);

    let count: u64 = factory.view("get_vault_count").await?.json()?;
    assert_eq!(count, 1);

    let derived_id: String = factory
        .view("get_vault_account_id")
        .args_json(serde_json::json!({ "index": 0u64 }))
        .await?
        .json()?;
    assert_eq!(derived_id, vault_id.as_str());

    Ok(())
}

#[tokio::test]
async fn integration_mint_vault_uses_global_contract_by_account_id(
) -> Result<(), Box<dyn std::error::Error>> {
    let worker = near_workspaces::sandbox().await?;
    let owner = worker.dev_create_account().await?;
    let user = worker.dev_create_account().await?;
    let vault_wasm = std::fs::read(VAULT_WASM_PATH)?;
    let code_hash = wasm_hash(&vault_wasm);
    let publisher = publish_vault_by_account_id(&worker).await?;
    let factory = init_factory(&worker, &owner, U128(DEFAULT_FEE), code_hash).await?;

    let update = owner
        .call(factory.id(), "update_vault_global_account_id")
        .args_json(serde_json::json!({ "account_id": publisher.id() }))
        .max_gas()
        .transact()
        .await?;
    assert!(
        update.is_success(),
        "update_vault_global_account_id failed: {:?}",
        update.into_result().err()
    );

    let outcome = user
        .call(factory.id(), "mint_vault")
        .deposit(NearToken::from_yoctonear(DEFAULT_FEE))
        .max_gas()
        .transact()
        .await?;
    assert!(
        outcome.is_success(),
        "mint_vault by account id failed: {:?}",
        outcome.into_result().err()
    );

    let vault_id: near_workspaces::AccountId = format!("vault-0.{}", factory.id()).parse()?;
    let vault_account = worker.view_account(&vault_id).await?;
    match vault_account.contract_state {
        ContractState::GlobalAccountId(account_id) => {
            assert_eq!(account_id, *publisher.id());
        }
        state => panic!(
            "expected vault to reference a global contract account, got {:?}",
            state
        ),
    }

    let vault_owner: String = worker.view(&vault_id, "get_owner").await?.json()?;
    assert_eq!(vault_owner, user.id().to_string());

    let expected_id = GlobalContractId::AccountId(publisher.id().clone().into());
    let vault_global_id: GlobalContractId = worker
        .view(&vault_id, "get_global_contract_id")
        .await?
        .json()?;
    assert_eq!(vault_global_id, expected_id);

    let count: u64 = factory.view("get_vault_count").await?.json()?;
    assert_eq!(count, 1);

    Ok(())
}

#[tokio::test]
async fn integration_owner_admin_and_withdraw() -> Result<(), Box<dyn std::error::Error>> {
    let worker = near_workspaces::sandbox().await?;
    let owner = worker.dev_create_account().await?;
    let user = worker.dev_create_account().await?;
    let next_owner = worker.dev_create_account().await?;
    let (code_hash, _) = publish_vault_by_hash(&worker).await?;
    let factory = init_factory(&worker, &owner, U128(DEFAULT_FEE), code_hash).await?;

    user.call(factory.id(), "mint_vault")
        .deposit(NearToken::from_yoctonear(DEFAULT_FEE))
        .max_gas()
        .transact()
        .await?
        .into_result()?;

    let new_fee = U128(NearToken::from_near(12).as_yoctonear());
    owner
        .call(factory.id(), "update_vault_minting_fee")
        .args_json(serde_json::json!({ "vault_minting_fee": new_fee }))
        .max_gas()
        .transact()
        .await?
        .into_result()?;
    let got_fee: U128 = factory.view("get_vault_minting_fee").await?.json()?;
    assert_eq!(got_fee.0, new_fee.0);

    owner
        .call(factory.id(), "transfer_ownership")
        .args_json(serde_json::json!({ "new_owner_id": next_owner.id() }))
        .max_gas()
        .transact()
        .await?
        .into_result()?;
    let got_owner: String = factory.view("get_owner_id").await?.json()?;
    assert_eq!(got_owner, next_owner.id().to_string());

    let balance_before = next_owner.view_account().await?.balance;
    next_owner
        .call(factory.id(), "withdraw_available_balance")
        .args_json(serde_json::json!({ "recipient": next_owner.id() }))
        .max_gas()
        .transact()
        .await?
        .into_result()?;
    let balance_after = next_owner.view_account().await?.balance;
    assert!(
        balance_after > balance_before,
        "owner should receive withdrawn factory balance"
    );

    Ok(())
}
