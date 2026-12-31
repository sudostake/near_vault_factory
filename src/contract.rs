use crate::log_event;
use near_sdk::json_types::U128;
use near_sdk::state::ContractState;
use near_sdk::{
    env, log, near, require, AccountId, CryptoHash, Gas, GlobalContractId, NearToken, Promise,
    PromiseError,
};

/// Default vault creation fee: 10 NEAR.
pub const DEFAULT_VAULT_MINTING_FEE: u128 = 10u128.pow(25);
/// NEAR transferred to each newly created vault account for storage staking.
const VAULT_ACCOUNT_DEPOSIT: u128 = 100_000_000_000_000_000_000_000; // 0.1 NEAR

/// Multiplier applied to sandbox worst-case measurements when sizing static gas.
/// 2x covers longer account IDs, modest `near_vault` init growth, and protocol fee drift.
pub const GAS_SAFETY_FACTOR: u64 = 2;

/// Prepaid gas attached to the vault receipt: `create_account` + 0.1 NEAR transfer +
/// `use_global_contract` + vault `new`.
///
/// Measured worst case in near-workspaces sandbox with the real `near_vault` WASM:
/// **9.4976 Tgas** (mint of `vault-1`). Direct local `new` burnt 1.9923 Tgas;
/// the batched receipt is the figure that matters because all four actions share this prepaid gas.
/// `9.4976 * GAS_SAFETY_FACTOR = 18.9952`, rounded up to **20 Tgas**.
pub const GAS_FOR_VAULT_INIT: Gas = Gas::from_tgas(20);

/// Static gas reserved for `on_vault_minted`.
///
/// Measured worst case is the failure/refund path: **1.6357 Tgas** (callback body + refund
/// transfer). Success callback burnt 1.2958 Tgas. `1.6357 * GAS_SAFETY_FACTOR = 3.2714`,
/// rounded up to **4 Tgas**. The reservation must cover the refund so a failed mint can
/// always return `fee - 0.1 NEAR` to the caller.
pub const GAS_FOR_MINT_CALLBACK: Gas = Gas::from_tgas(4);

/// Minimum prepaid gas `mint_vault` callers (including the web app) must attach.
///
/// After the static reservations above, sandbox binary search found a successful real-vault
/// mint at **36 Tgas** prepaid. The failure/refund path also completed at 36 Tgas.
/// `36 * GAS_SAFETY_FACTOR = 72`, rounded up to **80 Tgas**.
/// The guard runs before `vault_count` is incremented and before the vault account is created.
pub const MIN_GAS_FOR_MINT_VAULT: Gas = Gas::from_tgas(80);

#[near(serializers = [json])]
pub struct FactoryViewState {
    pub owner_id: AccountId,
    pub vault_minting_fee: U128,
    pub vault_global_contract: GlobalContractId,
    pub vault_count: u64,
}

#[near(contract_state)]
pub struct Contract {
    owner_id: AccountId,
    vault_minting_fee: u128,
    vault_code_hash: CryptoHash,
    vault_count: u64,
}

impl Default for Contract {
    fn default() -> Self {
        env::panic_str("Contract is not initialized");
    }
}

#[cfg(test)]
impl Contract {
    pub fn owner_id(&self) -> &AccountId {
        &self.owner_id
    }

    pub fn vault_minting_fee(&self) -> u128 {
        self.vault_minting_fee
    }

    pub fn vault_count(&self) -> u64 {
        self.vault_count
    }

    pub fn set_vault_minting_fee_for_test(&mut self, fee: u128) {
        self.vault_minting_fee = fee;
    }
}

#[allow(dead_code)]
#[near]
impl Contract {
    /// Initializes the factory. Only callable by the factory account.
    ///
    /// `vault_global_contract` must be a `GlobalContractId::CodeHash` for a
    /// `near_vault` WASM blob that has already been published as a NEP-0591
    /// global contract. Account-ID global contracts are rejected so every vault
    /// minted from one identifier runs the same immutable bytecode.
    #[init]
    #[private]
    pub fn new(
        owner_id: AccountId,
        vault_minting_fee: U128,
        vault_global_contract: GlobalContractId,
    ) -> Self {
        require!(!Self::state_exists(), "Contract is already initialized");
        require!(
            vault_minting_fee.0 >= VAULT_ACCOUNT_DEPOSIT,
            "Vault minting fee is too low to cover vault account deposit"
        );
        let vault_code_hash = extract_immutable_code_hash(&vault_global_contract);
        log!(
            "Near Vault Factory Initialized. Owner {}, vault_minting_fee {}",
            owner_id,
            vault_minting_fee.0
        );
        Self {
            owner_id,
            vault_minting_fee: vault_minting_fee.0,
            vault_code_hash,
            vault_count: 0,
        }
    }

    /// Mints a new vault as `vault-<index>.<factory>` and attaches the configured
    /// global vault contract. The caller must attach exactly the vault minting fee.
    #[payable]
    pub fn mint_vault(&mut self) -> Promise {
        let caller = env::predecessor_account_id();
        let deposit = env::attached_deposit().as_yoctonear();

        require!(
            self.vault_minting_fee > 0,
            "Vault creation fee has not been set"
        );
        require!(
            deposit == self.vault_minting_fee,
            "Must attach exactly the vault minting fee"
        );
        require!(
            self.vault_minting_fee >= VAULT_ACCOUNT_DEPOSIT,
            "Vault minting fee is too low to cover vault account deposit"
        );
        require!(
            env::prepaid_gas() >= MIN_GAS_FOR_MINT_VAULT,
            "Attach at least 80 Tgas of prepaid gas to mint_vault"
        );

        let index = self.vault_count;
        let vault_account_id = vault_account_id(index);
        let global_contract_id = GlobalContractId::CodeHash(self.vault_code_hash);
        self.vault_count += 1;

        log_event!(
            "vault_minted",
            near_sdk::serde_json::json!({
                "owner": caller,
                "vault": vault_account_id,
                "index": index,
                "global_contract_id": global_contract_id,
            })
        );

        let init_args = near_sdk::serde_json::to_vec(&near_sdk::serde_json::json!({
            "owner": caller,
            "index": index,
            "global_contract_id": global_contract_id,
        }))
        .unwrap_or_else(|_| env::panic_str("Failed to serialize vault init args"));

        Promise::new(vault_account_id.clone())
            .create_account()
            .transfer(NearToken::from_yoctonear(VAULT_ACCOUNT_DEPOSIT))
            .use_global_contract(self.vault_code_hash)
            .function_call(
                "new".to_string(),
                init_args,
                NearToken::from_yoctonear(0),
                GAS_FOR_VAULT_INIT,
            )
            .then(
                Self::ext(env::current_account_id())
                    .with_static_gas(GAS_FOR_MINT_CALLBACK)
                    .on_vault_minted(caller, U128(deposit), vault_account_id, index),
            )
    }

    /// Refunds the minting fee, minus the vault account deposit, if minting fails.
    #[private]
    pub fn on_vault_minted(
        &mut self,
        caller: AccountId,
        fee: U128,
        vault_account_id: AccountId,
        index: u64,
        #[callback_result] result: Result<(), PromiseError>,
    ) -> bool {
        if result.is_ok() {
            return true;
        }

        log_event!(
            "vault_mint_failed",
            near_sdk::serde_json::json!({
                "owner": caller,
                "vault": vault_account_id,
                "index": index,
            })
        );

        let refund = fee.0.saturating_sub(VAULT_ACCOUNT_DEPOSIT);
        if refund > 0 {
            Promise::new(caller)
                .transfer(NearToken::from_yoctonear(refund))
                .detach();
        }
        false
    }

    /// Updates the vault minting fee. Only the owner can call this.
    pub fn update_vault_minting_fee(&mut self, vault_minting_fee: U128) {
        self.assert_owner();
        require!(
            vault_minting_fee.0 >= VAULT_ACCOUNT_DEPOSIT,
            "Vault minting fee is too low to cover vault account deposit"
        );
        self.vault_minting_fee = vault_minting_fee.0;
        log_event!(
            "vault_creation_fee_updated",
            near_sdk::serde_json::json!({
                "new_fee": vault_minting_fee.0.to_string()
            })
        );
    }

    /// Points future mints at an immutable global vault contract identified by code hash.
    /// Account-ID global contracts are rejected.
    pub fn update_vault_global_contract(&mut self, vault_global_contract: GlobalContractId) {
        self.assert_owner();
        self.vault_code_hash = extract_immutable_code_hash(&vault_global_contract);
        log_event!(
            "vault_global_contract_updated",
            near_sdk::serde_json::json!({
                "vault_global_contract": vault_global_contract,
            })
        );
    }

    /// Withdraws the available contract balance (minus storage cost) to the given recipient.
    pub fn withdraw_available_balance(&mut self, recipient: AccountId) -> Promise {
        self.assert_owner();

        let total_balance = env::account_balance().as_yoctonear();
        let storage_cost = env::storage_byte_cost()
            .as_yoctonear()
            .saturating_mul(env::storage_usage() as u128);
        let available_balance = total_balance.saturating_sub(storage_cost);
        require!(available_balance > 0, "No available balance to withdraw");

        Promise::new(recipient).transfer(NearToken::from_yoctonear(available_balance))
    }

    /// Transfers ownership of the factory to a new owner.
    pub fn transfer_ownership(&mut self, new_owner_id: AccountId) {
        self.assert_owner();
        require!(
            self.owner_id != new_owner_id,
            "New owner must be different from the current owner"
        );
        let old_owner = self.owner_id.clone();
        self.owner_id = new_owner_id.clone();
        log_event!(
            "ownership_transferred",
            near_sdk::serde_json::json!({
                "old_owner": old_owner,
                "new_owner": new_owner_id,
            })
        );
    }

    pub fn get_owner_id(&self) -> AccountId {
        self.owner_id.clone()
    }

    pub fn get_vault_minting_fee(&self) -> U128 {
        U128(self.vault_minting_fee)
    }

    pub fn get_default_vault_minting_fee(&self) -> U128 {
        U128(DEFAULT_VAULT_MINTING_FEE)
    }

    pub fn get_vault_global_contract(&self) -> GlobalContractId {
        GlobalContractId::CodeHash(self.vault_code_hash)
    }

    pub fn get_vault_count(&self) -> u64 {
        self.vault_count
    }

    /// Deterministic vault account ID for `index`. Does not read or write a vault registry.
    pub fn get_vault_account_id(&self, index: u64) -> AccountId {
        vault_account_id(index)
    }

    pub fn get_contract_state(&self) -> FactoryViewState {
        FactoryViewState {
            owner_id: self.owner_id.clone(),
            vault_minting_fee: U128(self.vault_minting_fee),
            vault_global_contract: GlobalContractId::CodeHash(self.vault_code_hash),
            vault_count: self.vault_count,
        }
    }

    pub fn storage_byte_cost(&self) -> NearToken {
        env::storage_byte_cost()
    }
}

impl Contract {
    fn assert_owner(&self) {
        require!(
            env::predecessor_account_id() == self.owner_id,
            "Only the factory owner can call this method"
        );
    }
}

fn extract_immutable_code_hash(vault_global_contract: &GlobalContractId) -> CryptoHash {
    match vault_global_contract {
        GlobalContractId::CodeHash(code_hash) => *code_hash,
        GlobalContractId::AccountId(_) => {
            env::panic_str("Only immutable code-hash global contracts are supported")
        }
    }
}

fn vault_account_id(index: u64) -> AccountId {
    format!("vault-{}.{}", index, env::current_account_id())
        .parse()
        .unwrap_or_else(|_| env::panic_str("Invalid vault account ID"))
}
