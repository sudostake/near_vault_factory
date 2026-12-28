use near_sdk::{near, AccountId, GlobalContractId, PanicOnDefault};

/// Minimal vault used by factory tests. Production vault WASM is built from
/// https://github.com/sudostake/near_vault and must expose the same `new` args.
#[near(contract_state)]
#[derive(PanicOnDefault)]
pub struct Contract {
    owner: AccountId,
    index: u64,
    global_contract_id: GlobalContractId,
}

#[near]
impl Contract {
    #[init]
    pub fn new(owner: AccountId, index: u64, global_contract_id: GlobalContractId) -> Self {
        Self {
            owner,
            index,
            global_contract_id,
        }
    }

    pub fn get_owner(&self) -> AccountId {
        self.owner.clone()
    }

    pub fn get_index(&self) -> u64 {
        self.index
    }

    pub fn get_global_contract_id(&self) -> GlobalContractId {
        self.global_contract_id.clone()
    }
}
