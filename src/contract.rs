use crate::log_event;
use near_sdk::json_types::{Base58CryptoHash, U128};
use near_sdk::store::LookupMap;
use near_sdk::{
    env, log, near, require, AccountId, BorshStorageKey, CryptoHash, Gas, GlobalContractId,
    NearToken, Promise, PromiseError,
};

/// Default vault creation fee: 10 NEAR.
pub const DEFAULT_VAULT_MINTING_FEE: u128 = 10u128.pow(25);
/// NEAR transferred to each newly created vault account for storage staking.
const VAULT_ACCOUNT_DEPOSIT: u128 = 100_000_000_000_000_000_000_000; // 0.1 NEAR
const GAS_FOR_VAULT_INIT: Gas = Gas::from_tgas(100);
const GAS_FOR_MINT_CALLBACK: Gas = Gas::from_tgas(20);
const VAULT_CODE_VERSION: u64 = 1;
const MAX_VAULT_PAGE_SIZE: u64 = 100;

#[derive(BorshStorageKey)]
#[near]
enum StorageKey {
    Vaults,
}

#[near(serializers = [json])]
pub struct VaultView {
    pub index: u64,
    pub account_id: AccountId,
}

#[near(serializers = [json])]
pub struct FactoryViewState {
    pub owner_id: AccountId,
    pub vault_minting_fee: U128,
    pub vault_code_hash: Option<CryptoHash>,
    pub vault_global_contract: GlobalContractId,
    pub vault_count: u64,
}

#[near(contract_state)]
pub struct Contract {
    owner_id: AccountId,
    vault_minting_fee: u128,
    vault_global_contract: GlobalContractId,
    vault_count: u64,
    vaults: LookupMap<u64, AccountId>,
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

    pub fn vault_code_hash(&self) -> CryptoHash {
        self.current_vault_code_hash()
            .expect("factory is not configured with a vault code hash")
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
    /// `initial_vault_code_hash` must be the hash of a `near_vault` WASM blob that
    /// has already been published as a NEP-0591 global contract.
    #[init]
    #[private]
    pub fn new(
        owner_id: AccountId,
        vault_minting_fee: U128,
        initial_vault_code_hash: CryptoHash,
    ) -> Self {
        require!(!env::state_exists(), "Contract is already initialized");
        require!(
            vault_minting_fee.0 >= VAULT_ACCOUNT_DEPOSIT,
            "Vault minting fee is too low to cover vault account deposit"
        );
        log!(
            "Near Vault Factory Initialized. Owner {}, vault_minting_fee {}",
            owner_id,
            vault_minting_fee.0
        );
        Self {
            owner_id,
            vault_minting_fee: vault_minting_fee.0,
            vault_global_contract: GlobalContractId::CodeHash(Base58CryptoHash::from(
                initial_vault_code_hash,
            )),
            vault_count: 0,
            vaults: LookupMap::new(StorageKey::Vaults),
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

        let index = self.vault_count;
        let vault_account_id = vault_account_id(index);
        self.vault_count += 1;
        self.vaults.insert(index, vault_account_id.clone());

        log_event!(
            "vault_minted",
            near_sdk::serde_json::json!({
                "owner": caller,
                "vault": vault_account_id,
                "index": index,
                "version": VAULT_CODE_VERSION,
            })
        );

        let init_args = near_sdk::serde_json::to_vec(&near_sdk::serde_json::json!({
            "owner": caller,
            "index": index,
            "version": VAULT_CODE_VERSION,
        }))
        .unwrap_or_else(|_| env::panic_str("Failed to serialize vault init args"));

        let promise = Promise::new(vault_account_id.clone())
            .create_account()
            .transfer(NearToken::from_yoctonear(VAULT_ACCOUNT_DEPOSIT));

        let promise = match &self.vault_global_contract {
            GlobalContractId::CodeHash(code_hash) => {
                promise.use_global_contract(CryptoHash::from(*code_hash))
            }
            GlobalContractId::AccountId(account_id) => {
                promise.use_global_contract_by_account_id(account_id.clone())
            }
        };

        promise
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
    pub fn update_vault_code_hash(&mut self, vault_code_hash: CryptoHash) {
        self.assert_owner();
        self.vault_global_contract =
            GlobalContractId::CodeHash(Base58CryptoHash::from(vault_code_hash));
        log_event!(
            "vault_code_hash_updated",
            near_sdk::serde_json::json!({
                "vault_code_hash": vault_code_hash,
            })
        );
    }

    /// Points future mints at a global vault contract published under `account_id`.
    /// Vaults minted after this call follow later upgrades published by that account.
    pub fn update_vault_global_account_id(&mut self, account_id: AccountId) {
        self.assert_owner();
        self.vault_global_contract = GlobalContractId::AccountId(account_id.clone());
        log_event!(
            "vault_global_account_id_updated",
            near_sdk::serde_json::json!({
                "account_id": account_id,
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

    /// Returns the configured vault code hash when the factory is in hash mode.
    pub fn get_vault_code_hash(&self) -> CryptoHash {
        self.current_vault_code_hash()
            .unwrap_or_else(|| env::panic_str("Factory is not configured with a vault code hash"))
    }

    pub fn get_vault_global_contract(&self) -> GlobalContractId {
        self.vault_global_contract.clone()
    }

    pub fn get_vault_count(&self) -> u64 {
        self.vault_count
    }

    pub fn get_vault_account_id(&self, index: u64) -> Option<AccountId> {
        self.vaults.get(&index).cloned()
    }

    pub fn get_vaults(&self, from_index: u64, limit: u64) -> Vec<VaultView> {
        let limit = limit.min(MAX_VAULT_PAGE_SIZE);
        let mut vaults = Vec::new();
        let mut index = from_index;
        while vaults.len() < limit as usize && index < self.vault_count {
            if let Some(account_id) = self.vaults.get(&index) {
                vaults.push(VaultView {
                    index,
                    account_id: account_id.clone(),
                });
            }
            index += 1;
        }
        vaults
    }

    pub fn get_contract_state(&self) -> FactoryViewState {
        FactoryViewState {
            owner_id: self.owner_id.clone(),
            vault_minting_fee: U128(self.vault_minting_fee),
            vault_code_hash: self.current_vault_code_hash(),
            vault_global_contract: self.vault_global_contract.clone(),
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

    fn current_vault_code_hash(&self) -> Option<CryptoHash> {
        match &self.vault_global_contract {
            GlobalContractId::CodeHash(code_hash) => Some(CryptoHash::from(*code_hash)),
            GlobalContractId::AccountId(_) => None,
        }
    }
}

fn vault_account_id(index: u64) -> AccountId {
    format!("vault-{}.{}", index, env::current_account_id())
        .parse()
        .unwrap_or_else(|_| env::panic_str("Invalid vault account ID"))
}
