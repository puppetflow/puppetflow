macro_rules! backed_enum {
    (
        $(#[$meta:meta])*
        pub enum $name:ident {
            $($variant:ident = $value:literal),+ $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(
            Clone,
            Copy,
            Debug,
            PartialEq,
            Eq,
            Hash,
            ::serde::Serialize,
            ::serde::Deserialize,
            ::laravel::Enum,
        )]
        pub enum $name {
            $(#[serde(rename = $value)] $variant),+
        }

        impl $name {
            pub const CASES: &[Self] = &[$(Self::$variant),+];

            pub const fn value(self) -> &'static str {
                match self {
                    $(Self::$variant => $value),+
                }
            }

            pub fn try_from_value(value: &str) -> Option<Self> {
                match value {
                    $($value => Some(Self::$variant),)+
                    _ => None,
                }
            }

            pub fn values() -> Vec<&'static str> {
                Self::CASES.iter().map(|case| case.value()).collect()
            }
        }

        impl ::std::fmt::Display for $name {
            fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                f.write_str(self.value())
            }
        }

        impl ::std::str::FromStr for $name {
            type Err = $crate::enums::UnknownCase;

            fn from_str(value: &str) -> Result<Self, Self::Err> {
                Self::try_from_value(value).ok_or_else(|| $crate::enums::UnknownCase {
                    value: value.to_owned(),
                    enumeration: stringify!($name),
                })
            }
        }
    };
}

pub(crate) use backed_enum;

mod flow;
mod integration;
mod mailbox;
mod notification_channel;

pub use flow::FlowRunArtifactTypeEnum;
pub use integration::{
    IntegrationAiProviderEnum, IntegrationCategoryEnum, IntegrationMessengerProviderEnum, IntegrationOtherProviderEnum,
    IntegrationProvider, IntegrationProviderInterface,
};
pub use mailbox::{MailboxWatcherRuleField, MailboxWatcherRuleOperator};
pub use notification_channel::ChannelEnum;

backed_enum! {
    pub enum DataTableColumnType {
        String = "string",
        Number = "number",
        Boolean = "boolean",
        Datetime = "datetime",
    }
}

#[derive(Debug, thiserror::Error)]
#[error("\"{value}\" is not a valid backing value for enum {enumeration}")]
pub struct UnknownCase {
    pub value: String,
    pub enumeration: &'static str,
}
