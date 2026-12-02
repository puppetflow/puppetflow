use serde::{Deserialize, Serialize};

/// A policy ability chosen at runtime, named as the frontend and the API know it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Ability {
    ViewAny,
    View,
    Create,
    Update,
    Delete,
    Manage,
    ManageScope,
    TransferOwnership,
    Execute,
    ExecuteAutomated,
    Use,
    ViewRuns,
    KillRun,
    ContinueRun,
    ManageMembers,
}

impl Ability {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ViewAny => "viewAny",
            Self::View => "view",
            Self::Create => "create",
            Self::Update => "update",
            Self::Delete => "delete",
            Self::Manage => "manage",
            Self::ManageScope => "manageScope",
            Self::TransferOwnership => "transferOwnership",
            Self::Execute => "execute",
            Self::ExecuteAutomated => "executeAutomated",
            Self::Use => "use",
            Self::ViewRuns => "viewRuns",
            Self::KillRun => "killRun",
            Self::ContinueRun => "continueRun",
            Self::ManageMembers => "manageMembers",
        }
    }
}
