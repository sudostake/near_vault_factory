//! Sandbox gas measurements against the real `near_vault` WASM.

mod common;

use common::near_vault_build::real_near_vault_wasm;
use near_sdk::json_types::{Base64VecU8, U128};
use near_sdk::{CryptoHash, GlobalContractId};
use near_vault_factory::{
    GAS_FOR_MINT_CALLBACK, GAS_FOR_VAULT_INIT, GAS_SAFETY_FACTOR, MIN_GAS_FOR_MINT_VAULT,
};
use near_workspaces::network::Sandbox;
use near_workspaces::types::{Gas, NearToken};
use near_workspaces::{Account, Contract, Worker};
use sha2::{Digest, Sha256};

const PUBLISHER_WASM_PATH: &str = "tests/res/global_publisher.wasm";
const DEFAULT_FEE: u128 = 10u128.pow(25);
const RECOMMENDED_OWNER_GAS: Gas = Gas::from_tgas(10);

fn wasm_hash(bytes: &[u8]) -> CryptoHash {
    let digest = Sha256::digest(bytes);
    let mut hash = [0u8; 32];
    hash.copy_from_slice(&digest);
    hash
}

fn global_storage_deposit(code_len: usize) -> NearToken {
    NearToken::from_yoctonear(10u128.pow(20) * code_len as u128)
}

fn workspaces_gas(gas: near_sdk::Gas) -> Gas {
    Gas::from_gas(gas.as_gas())
}

fn ceil_tgas_times_safety(measured: Gas) -> u64 {
    let scaled = measured.as_gas().saturating_mul(GAS_SAFETY_FACTOR);
    scaled.div_ceil(Gas::from_tgas(1).as_gas())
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
    factory
        .call("new")
        .args_json(serde_json::json!({
            "owner_id": owner.id(),
            "vault_minting_fee": U128(DEFAULT_FEE),
            "vault_global_contract": vault_global_contract,
        }))
        .gas(RECOMMENDED_OWNER_GAS)
        .transact()
        .await?
        .into_result()?;
    Ok(factory)
}

fn vault_receipt_gas(outcome: &near_workspaces::result::ExecutionFinalResult) -> Gas {
    outcome
        .receipt_outcomes()
        .iter()
        .find(|receipt| receipt.executor_id.as_str().starts_with("vault-"))
        .map(|receipt| receipt.gas_burnt)
        .expect("mint should produce a vault receipt")
}

fn callback_receipt_gas(
    outcome: &near_workspaces::result::ExecutionFinalResult,
    factory_id: &near_workspaces::AccountId,
) -> Gas {
    outcome
        .receipt_outcomes()
        .iter()
        .rev()
        .find(|receipt| receipt.executor_id == *factory_id)
        .map(|receipt| receipt.gas_burnt)
        .expect("mint should produce an on_vault_minted callback receipt")
}

#[tokio::test]
async fn measured_real_vault_mint_gas_fits_static_reservations(
) -> Result<(), Box<dyn std::error::Error>> {
    let vault_wasm = real_near_vault_wasm();
    let worker = near_workspaces::sandbox().await?;
    let owner = worker.dev_create_account().await?;
    let user = worker.dev_create_account().await?;
    let code_hash = publish_wasm_by_hash(&worker, vault_wasm).await?;
    let factory = init_factory(&worker, &owner, GlobalContractId::CodeHash(code_hash)).await?;

    let local_vault = worker.dev_deploy(vault_wasm).await?;
    let local_init = local_vault
        .call("new")
        .args_json(serde_json::json!({
            "owner": user.id(),
            "index": 0u64,
            "global_contract_id": GlobalContractId::CodeHash(code_hash),
        }))
        .max_gas()
        .transact()
        .await?;
    assert!(
        local_init.is_success(),
        "direct vault new failed: {:?}",
        local_init.into_result().err()
    );
    let local_init_gas = local_init
        .receipt_outcomes()
        .iter()
        .find(|receipt| receipt.executor_id == *local_vault.id())
        .map(|receipt| receipt.gas_burnt)
        .expect("vault new receipt");
    assert!(
        local_init_gas.as_gas().saturating_mul(GAS_SAFETY_FACTOR)
            <= workspaces_gas(GAS_FOR_VAULT_INIT).as_gas(),
        "direct vault new burnt {local_init_gas}, which exceeds GAS_FOR_VAULT_INIT after the safety factor"
    );

    let mint = user
        .call(factory.id(), "mint_vault")
        .deposit(NearToken::from_yoctonear(DEFAULT_FEE))
        .gas(workspaces_gas(MIN_GAS_FOR_MINT_VAULT))
        .transact()
        .await?;
    assert!(
        mint.is_success(),
        "mint_vault with recommended prepaid gas failed: {:?}",
        mint.clone().into_result().err()
    );

    let vault_gas = vault_receipt_gas(&mint);
    let callback_gas = callback_receipt_gas(&mint, factory.id());
    assert!(
        vault_gas.as_gas().saturating_mul(GAS_SAFETY_FACTOR)
            <= workspaces_gas(GAS_FOR_VAULT_INIT).as_gas(),
        "vault receipt burnt {vault_gas}; ceil(measured * {GAS_SAFETY_FACTOR}) = {} Tgas, reserved {} Tgas",
        ceil_tgas_times_safety(vault_gas),
        GAS_FOR_VAULT_INIT.as_tgas()
    );
    assert!(
        callback_gas.as_gas().saturating_mul(GAS_SAFETY_FACTOR)
            <= workspaces_gas(GAS_FOR_MINT_CALLBACK).as_gas(),
        "success callback burnt {callback_gas}; reserved {} Tgas",
        GAS_FOR_MINT_CALLBACK.as_tgas()
    );
    assert!(
        mint.total_gas_burnt.as_gas() <= workspaces_gas(MIN_GAS_FOR_MINT_VAULT).as_gas(),
        "successful mint burnt {}, more than the recommended prepaid {}",
        mint.total_gas_burnt,
        MIN_GAS_FOR_MINT_VAULT.as_tgas()
    );

    let vault_id: near_workspaces::AccountId = format!("vault-0.{}", factory.id()).parse()?;
    let vault_owner: String = worker.view(&vault_id, "get_owner").await?.json()?;
    assert_eq!(vault_owner, user.id().to_string());

    Ok(())
}

#[tokio::test]
async fn mint_vault_rejects_prepaid_gas_below_minimum_before_creating_account(
) -> Result<(), Box<dyn std::error::Error>> {
    let vault_wasm = real_near_vault_wasm();
    let worker = near_workspaces::sandbox().await?;
    let owner = worker.dev_create_account().await?;
    let user = worker.dev_create_account().await?;
    let code_hash = publish_wasm_by_hash(&worker, vault_wasm).await?;
    let factory = init_factory(&worker, &owner, GlobalContractId::CodeHash(code_hash)).await?;

    let too_little = Gas::from_gas(workspaces_gas(MIN_GAS_FOR_MINT_VAULT).as_gas() - 1);
    let outcome = user
        .call(factory.id(), "mint_vault")
        .deposit(NearToken::from_yoctonear(DEFAULT_FEE))
        .gas(too_little)
        .transact()
        .await?;
    let err = outcome
        .into_result()
        .expect_err("mint_vault should reject insufficient prepaid gas");
    let message = format!("{err:?}");
    assert!(
        message.contains("Attach at least 80 Tgas of prepaid gas to mint_vault"),
        "unexpected rejection: {message}"
    );

    let count: u64 = factory.view("get_vault_count").await?.json()?;
    assert_eq!(
        count, 0,
        "failed prepaid-gas guard must not increment vault_count"
    );

    let vault_id: near_workspaces::AccountId = format!("vault-0.{}", factory.id()).parse()?;
    assert!(
        worker.view_account(&vault_id).await.is_err(),
        "prepaid-gas guard must fail before creating {vault_id}"
    );

    Ok(())
}

#[tokio::test]
async fn failed_mint_callback_refunds_fee_minus_vault_deposit(
) -> Result<(), Box<dyn std::error::Error>> {
    let vault_wasm = real_near_vault_wasm();
    let worker = near_workspaces::sandbox().await?;
    let owner = worker.dev_create_account().await?;
    let user = worker.dev_create_account().await?;
    let code_hash = publish_wasm_by_hash(&worker, vault_wasm).await?;
    let factory = init_factory(&worker, &owner, GlobalContractId::CodeHash(code_hash)).await?;

    owner
        .call(factory.id(), "update_vault_global_contract")
        .args_json(serde_json::json!({
            "vault_global_contract": GlobalContractId::CodeHash([5u8; 32])
        }))
        .gas(RECOMMENDED_OWNER_GAS)
        .transact()
        .await?
        .into_result()?;

    let before = user.view_account().await?.balance;
    let outcome = user
        .call(factory.id(), "mint_vault")
        .deposit(NearToken::from_yoctonear(DEFAULT_FEE))
        .gas(workspaces_gas(MIN_GAS_FOR_MINT_VAULT))
        .transact()
        .await?;
    assert!(
        outcome
            .logs()
            .iter()
            .any(|log| log.contains("vault_mint_failed")),
        "callback should record mint failure: {:?}",
        outcome.logs()
    );

    let callback_gas = callback_receipt_gas(&outcome, factory.id());
    assert!(
        callback_gas.as_gas().saturating_mul(GAS_SAFETY_FACTOR)
            <= workspaces_gas(GAS_FOR_MINT_CALLBACK).as_gas(),
        "refund callback burnt {callback_gas}; reserved {} Tgas",
        GAS_FOR_MINT_CALLBACK.as_tgas()
    );

    let after = user.view_account().await?.balance;
    let lost = before.as_yoctonear().saturating_sub(after.as_yoctonear());
    let vault_deposit = 100_000_000_000_000_000_000_000u128;
    assert!(
        lost < vault_deposit + NearToken::from_millinear(50).as_yoctonear(),
        "caller should recover the minting fee minus the 0.1 NEAR vault deposit; lost {lost} yoctoNEAR"
    );
    assert!(
        lost + NearToken::from_millinear(1).as_yoctonear() >= vault_deposit,
        "failed mint should still consume the vault account deposit; lost {lost} yoctoNEAR"
    );

    Ok(())
}

#[tokio::test]
async fn owner_methods_succeed_with_recommended_prepaid_gas(
) -> Result<(), Box<dyn std::error::Error>> {
    let vault_wasm = real_near_vault_wasm();
    let worker = near_workspaces::sandbox().await?;
    let owner = worker.dev_create_account().await?;
    let user = worker.dev_create_account().await?;
    let next_owner = worker.dev_create_account().await?;
    let recipient = worker.dev_create_account().await?;
    let code_hash = publish_wasm_by_hash(&worker, vault_wasm).await?;
    let factory = init_factory(&worker, &owner, GlobalContractId::CodeHash(code_hash)).await?;

    user.call(factory.id(), "mint_vault")
        .deposit(NearToken::from_yoctonear(DEFAULT_FEE))
        .gas(workspaces_gas(MIN_GAS_FOR_MINT_VAULT))
        .transact()
        .await?
        .into_result()?;

    let fee_outcome = owner
        .call(factory.id(), "update_vault_minting_fee")
        .args_json(serde_json::json!({ "vault_minting_fee": U128(DEFAULT_FEE) }))
        .gas(RECOMMENDED_OWNER_GAS)
        .transact()
        .await?;
    assert!(fee_outcome.is_success(), "update_vault_minting_fee failed");
    assert!(
        fee_outcome
            .total_gas_burnt
            .as_gas()
            .saturating_mul(GAS_SAFETY_FACTOR)
            <= RECOMMENDED_OWNER_GAS.as_gas(),
        "update_vault_minting_fee burnt {}",
        fee_outcome.total_gas_burnt
    );

    let global_outcome = owner
        .call(factory.id(), "update_vault_global_contract")
        .args_json(serde_json::json!({
            "vault_global_contract": GlobalContractId::CodeHash(code_hash)
        }))
        .gas(RECOMMENDED_OWNER_GAS)
        .transact()
        .await?;
    assert!(
        global_outcome.is_success(),
        "update_vault_global_contract failed"
    );
    assert!(
        global_outcome
            .total_gas_burnt
            .as_gas()
            .saturating_mul(GAS_SAFETY_FACTOR)
            <= RECOMMENDED_OWNER_GAS.as_gas(),
        "update_vault_global_contract burnt {}",
        global_outcome.total_gas_burnt
    );

    let transfer_outcome = owner
        .call(factory.id(), "transfer_ownership")
        .args_json(serde_json::json!({ "new_owner_id": next_owner.id() }))
        .gas(RECOMMENDED_OWNER_GAS)
        .transact()
        .await?;
    assert!(transfer_outcome.is_success(), "transfer_ownership failed");
    assert!(
        transfer_outcome
            .total_gas_burnt
            .as_gas()
            .saturating_mul(GAS_SAFETY_FACTOR)
            <= RECOMMENDED_OWNER_GAS.as_gas(),
        "transfer_ownership burnt {}",
        transfer_outcome.total_gas_burnt
    );

    let before = recipient.view_account().await?.balance;
    let withdraw_outcome = next_owner
        .call(factory.id(), "withdraw_available_balance")
        .args_json(serde_json::json!({ "recipient": recipient.id() }))
        .gas(RECOMMENDED_OWNER_GAS)
        .transact()
        .await?;
    assert!(
        withdraw_outcome.is_success(),
        "withdraw_available_balance failed: {:?}",
        withdraw_outcome.clone().into_result().err()
    );
    assert!(
        withdraw_outcome
            .total_gas_burnt
            .as_gas()
            .saturating_mul(GAS_SAFETY_FACTOR)
            <= RECOMMENDED_OWNER_GAS.as_gas(),
        "withdraw_available_balance burnt {}",
        withdraw_outcome.total_gas_burnt
    );
    let after = recipient.view_account().await?.balance;
    assert!(
        after > before,
        "withdraw_available_balance should transfer factory funds to the recipient"
    );

    Ok(())
}
