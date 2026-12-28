use near_sdk::json_types::Base64VecU8;
use near_sdk::{env, near, Promise};

/// Test helper that publishes WASM as a NEP-0591 global contract.
/// Sandbox tests deploy this contract and call it to submit `DeployGlobalContract`.
#[near(contract_state)]
#[derive(Default)]
pub struct Contract {}

#[near]
impl Contract {
    #[payable]
    pub fn publish_by_hash(&mut self, code: Base64VecU8) -> Promise {
        Promise::new(env::current_account_id()).deploy_global_contract(code.0)
    }

    #[payable]
    pub fn publish_by_account_id(&mut self, code: Base64VecU8) -> Promise {
        Promise::new(env::current_account_id()).deploy_global_contract_by_account_id(code.0)
    }
}
