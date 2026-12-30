//! The variables by which an agent takes a provider of models (`provider.rs`) that does not take it
//! through the protocol. Its plugin names them (decision-154).

use std::collections::BTreeMap;

use crate::ProviderKind;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderVariables {
    /// For an address of each kind that it takes, in the order in which one is chosen.
    pub kinds: Vec<(ProviderKind, KindVariables)>,
    /// Those that it must not have beside them.
    pub without: Vec<String>,
}

impl ProviderVariables {
    /// All of them: what the agent has of them with a provider is what it is given with that.
    pub fn names(&self) -> Vec<String> {
        let named = self.kinds.iter().flat_map(|(_, its)| {
            let optional = its.bearer_key.iter().chain(&its.model);
            let named = [&its.address, &its.key].into_iter().chain(optional);
            named.chain(its.env.keys())
        });
        let mut all: Vec<String> = Vec::new();
        for name in named.chain(&self.without) {
            if !all.contains(name) {
                all.push(name.clone());
            }
        }
        all
    }
}

/// The names of the variables for an address of one kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KindVariables {
    pub address: String,
    pub key: String,
    /// For a key that is sent as `Authorization: Bearer`, if that is not `key`.
    pub bearer_key: Option<String>,
    /// It has to be told a model too.
    pub model: Option<String>,
    /// What else goes with an address of this kind.
    pub env: BTreeMap<String, String>,
}
