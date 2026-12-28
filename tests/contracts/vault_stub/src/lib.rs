use near_sdk::{near, AccountId, PanicOnDefault};

/// Minimal vault used by factory tests. Production vault WASM is built from
/// https://github.com/sudostake/near_vault and must expose the same `new` args.
#[near(contract_state)]
#[derive(PanicOnDefault)]
pub struct Contract {
    owner: AccountId,
    index: u64,
    version: u64,
}

#[near]
impl Contract {
    #[init]
    pub fn new(owner: AccountId, index: u64, version: u64) -> Self {
        Self {
            owner,
            index,
            version,
        }
    }

    pub fn get_owner(&self) -> AccountId {
        self.owner.clone()
    }

    pub fn get_index(&self) -> u64 {
        self.index
    }

    pub fn get_version(&self) -> u64 {
        self.version
    }
}
