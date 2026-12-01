use laravel::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum DataTableColumnType {
    String,
    Number,
    Boolean,
    Datetime,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum MailboxWatcherRuleField {
    Body,
    Subject,
    To,
    From,
    HasAttachments,
    Size,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum MailboxWatcherRuleOperator {
    Contains,
    NotContains,
    Equals,
    GreaterThan,
    LessThan,
    Regex,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum IntegrationCategoryEnum {
    Ai,
    Repository,
    Vault,
    Messenger,
    Other,
}
