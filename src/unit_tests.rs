#[cfg(test)]
mod tests {
    use crate::contract::{Contract, DEFAULT_VAULT_MINTING_FEE, MIN_GAS_FOR_MINT_VAULT};
    use near_sdk::json_types::U128;
    use near_sdk::state::ContractState;
    use near_sdk::test_utils::{accounts, VMContextBuilder};
    use near_sdk::testing_env;
    use near_sdk::{AccountId, CryptoHash, Gas, GlobalContractId, NearToken};

    fn set_context(predecessor: AccountId, amount: NearToken) {
        let mut builder = VMContextBuilder::new();
        builder
            .predecessor_account_id(predecessor)
            .attached_deposit(amount)
            .account_balance(NearToken::from_near(100))
            .storage_usage(1_000);
        testing_env!(builder.build());
    }

    fn sample_hash() -> CryptoHash {
        [7u8; 32]
    }

    fn sample_global_contract() -> GlobalContractId {
        GlobalContractId::CodeHash(sample_hash())
    }

    fn account_id_global_contract() -> GlobalContractId {
        GlobalContractId::AccountId("vault-code.near".parse().unwrap())
    }

    fn init_contract(owner: AccountId, fee: u128) -> Contract {
        set_context(owner.clone(), NearToken::from_near(0));
        Contract::new(owner, U128(fee), sample_global_contract())
    }

    #[test]
    fn new_initializes_fields() {
        let owner: AccountId = accounts(0);
        let contract = init_contract(owner.clone(), DEFAULT_VAULT_MINTING_FEE);
        assert_eq!(contract.owner_id(), &owner);
        assert_eq!(contract.vault_minting_fee(), DEFAULT_VAULT_MINTING_FEE);
        assert_eq!(contract.vault_count(), 0);
        assert_eq!(contract.get_vault_count(), 0);
        assert_eq!(
            contract.get_default_vault_minting_fee().0,
            DEFAULT_VAULT_MINTING_FEE
        );
        assert_eq!(
            contract.get_vault_global_contract(),
            sample_global_contract()
        );
        assert_eq!(
            contract.get_contract_state().vault_global_contract,
            sample_global_contract()
        );
    }

    #[test]
    #[should_panic(expected = "Contract is already initialized")]
    fn new_reinitialization_panics() {
        let owner: AccountId = accounts(1);
        set_context(owner.clone(), NearToken::from_near(0));
        let fee = U128(DEFAULT_VAULT_MINTING_FEE);
        let contract1 = Contract::new(owner.clone(), fee, sample_global_contract());
        contract1.state_write();
        let _ = Contract::new(owner, fee, sample_global_contract());
    }

    #[test]
    #[should_panic(expected = "Vault minting fee is too low to cover vault account deposit")]
    fn new_rejects_fee_below_vault_deposit() {
        let owner: AccountId = accounts(0);
        set_context(owner.clone(), NearToken::from_near(0));
        let _ = Contract::new(owner, U128(1), sample_global_contract());
    }

    #[test]
    #[should_panic(expected = "Only immutable code-hash global contracts are supported")]
    fn new_rejects_account_id_global_contract() {
        let owner: AccountId = accounts(0);
        set_context(owner.clone(), NearToken::from_near(0));
        let _ = Contract::new(
            owner,
            U128(DEFAULT_VAULT_MINTING_FEE),
            account_id_global_contract(),
        );
    }

    #[test]
    fn owner_can_update_minting_fee() {
        let owner: AccountId = accounts(0);
        let mut contract = init_contract(owner.clone(), DEFAULT_VAULT_MINTING_FEE);
        set_context(owner, NearToken::from_near(0));
        contract.update_vault_minting_fee(U128(NearToken::from_near(12).as_yoctonear()));
        assert_eq!(
            contract.vault_minting_fee(),
            NearToken::from_near(12).as_yoctonear()
        );
    }

    #[test]
    #[should_panic(expected = "Only the factory owner can call this method")]
    fn non_owner_cannot_update_minting_fee() {
        let owner: AccountId = accounts(0);
        let mut contract = init_contract(owner, DEFAULT_VAULT_MINTING_FEE);
        set_context(accounts(1), NearToken::from_near(0));
        contract.update_vault_minting_fee(U128(DEFAULT_VAULT_MINTING_FEE));
    }

    #[test]
    fn owner_can_update_vault_global_contract() {
        let owner: AccountId = accounts(0);
        let mut contract = init_contract(owner.clone(), DEFAULT_VAULT_MINTING_FEE);
        set_context(owner, NearToken::from_near(0));
        let next = GlobalContractId::CodeHash([9u8; 32]);
        contract.update_vault_global_contract(next.clone());
        assert_eq!(contract.get_vault_global_contract(), next);
    }

    #[test]
    #[should_panic(expected = "Only immutable code-hash global contracts are supported")]
    fn update_vault_global_contract_rejects_account_id() {
        let owner: AccountId = accounts(0);
        let mut contract = init_contract(owner.clone(), DEFAULT_VAULT_MINTING_FEE);
        set_context(owner, NearToken::from_near(0));
        contract.update_vault_global_contract(account_id_global_contract());
    }

    #[test]
    #[should_panic(expected = "Only the factory owner can call this method")]
    fn non_owner_cannot_update_vault_global_contract() {
        let owner: AccountId = accounts(0);
        let mut contract = init_contract(owner, DEFAULT_VAULT_MINTING_FEE);
        set_context(accounts(1), NearToken::from_near(0));
        contract.update_vault_global_contract(GlobalContractId::CodeHash([9u8; 32]));
    }

    #[test]
    fn mint_vault_increments_counter_without_storing_a_registry() {
        let owner: AccountId = accounts(0);
        let user: AccountId = accounts(1);
        let mut contract = init_contract(owner, DEFAULT_VAULT_MINTING_FEE);

        set_context(user, NearToken::from_yoctonear(DEFAULT_VAULT_MINTING_FEE));
        let _ = contract.mint_vault();

        assert_eq!(contract.vault_count(), 1);
        let vault_id = contract.get_vault_account_id(0);
        assert!(vault_id.as_str().starts_with("vault-0."));
        assert_eq!(
            contract.get_vault_global_contract(),
            sample_global_contract()
        );
    }

    #[test]
    #[should_panic(expected = "Must attach exactly the vault minting fee")]
    fn mint_vault_rejects_incorrect_fee() {
        let owner: AccountId = accounts(0);
        let mut contract = init_contract(owner, DEFAULT_VAULT_MINTING_FEE);
        set_context(accounts(1), NearToken::from_near(1));
        let _ = contract.mint_vault();
    }

    #[test]
    #[should_panic(expected = "Attach at least 80 Tgas of prepaid gas to mint_vault")]
    fn mint_vault_rejects_insufficient_prepaid_gas() {
        let owner: AccountId = accounts(0);
        let mut contract = init_contract(owner, DEFAULT_VAULT_MINTING_FEE);
        let mut builder = VMContextBuilder::new();
        builder
            .predecessor_account_id(accounts(1))
            .attached_deposit(NearToken::from_yoctonear(DEFAULT_VAULT_MINTING_FEE))
            .account_balance(NearToken::from_near(100))
            .storage_usage(1_000)
            .prepaid_gas(Gas::from_gas(MIN_GAS_FOR_MINT_VAULT.as_gas() - 1));
        testing_env!(builder.build());
        let _ = contract.mint_vault();
    }

    #[test]
    fn mint_vault_insufficient_prepaid_gas_does_not_increment_count() {
        let owner: AccountId = accounts(0);
        let mut contract = init_contract(owner, DEFAULT_VAULT_MINTING_FEE);
        let mut builder = VMContextBuilder::new();
        builder
            .predecessor_account_id(accounts(1))
            .attached_deposit(NearToken::from_yoctonear(DEFAULT_VAULT_MINTING_FEE))
            .account_balance(NearToken::from_near(100))
            .storage_usage(1_000)
            .prepaid_gas(Gas::from_tgas(10));
        testing_env!(builder.build());
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _promise = contract.mint_vault();
        }));
        assert!(panicked.is_err());
        assert_eq!(contract.vault_count(), 0);
    }

    #[test]
    #[should_panic(expected = "Vault creation fee has not been set")]
    fn mint_vault_rejects_zero_fee() {
        let owner: AccountId = accounts(0);
        set_context(owner.clone(), NearToken::from_near(0));
        let mut contract = init_contract(owner, DEFAULT_VAULT_MINTING_FEE);
        contract.set_vault_minting_fee_for_test(0);
        set_context(accounts(1), NearToken::from_near(10));
        let _ = contract.mint_vault();
    }

    #[test]
    fn owner_can_transfer_ownership() {
        let owner: AccountId = accounts(0);
        let next_owner: AccountId = accounts(1);
        let mut contract = init_contract(owner.clone(), DEFAULT_VAULT_MINTING_FEE);
        set_context(owner, NearToken::from_near(0));
        contract.transfer_ownership(next_owner.clone());
        assert_eq!(contract.get_owner_id(), next_owner);
    }

    #[test]
    #[should_panic(expected = "Only the factory owner can call this method")]
    fn non_owner_cannot_transfer_ownership() {
        let owner: AccountId = accounts(0);
        let mut contract = init_contract(owner, DEFAULT_VAULT_MINTING_FEE);
        set_context(accounts(1), NearToken::from_near(0));
        contract.transfer_ownership(accounts(2));
    }

    #[test]
    #[should_panic(expected = "New owner must be different from the current owner")]
    fn transfer_ownership_rejects_same_owner() {
        let owner: AccountId = accounts(0);
        let mut contract = init_contract(owner.clone(), DEFAULT_VAULT_MINTING_FEE);
        set_context(owner.clone(), NearToken::from_near(0));
        contract.transfer_ownership(owner);
    }

    #[test]
    fn owner_can_withdraw_available_balance() {
        let owner: AccountId = accounts(0);
        let mut contract = init_contract(owner.clone(), DEFAULT_VAULT_MINTING_FEE);
        set_context(owner.clone(), NearToken::from_near(0));
        let _ = contract.withdraw_available_balance(owner);
    }

    #[test]
    #[should_panic(expected = "Only the factory owner can call this method")]
    fn non_owner_cannot_withdraw() {
        let owner: AccountId = accounts(0);
        let mut contract = init_contract(owner, DEFAULT_VAULT_MINTING_FEE);
        set_context(accounts(1), NearToken::from_near(0));
        let _ = contract.withdraw_available_balance(accounts(1));
    }
}
