// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

//! Policies of the resources that an owner shares with the workspace or a team through a scope
//! column (`scope` or `visibility`): `owner`/`user`, `workspace` or `team`.

use std::future::Future;

use laravel::auth::policy;
use laravel::db::{self, col};

use crate::models::{
    AiModel, DataTable, Flow, FlowAction, FlowTrigger, Integration, Mailbox, MailboxWatcher, McpCredential, MediaAsset,
    MediaFolder, NotificationChannel, Snippet, User, UserVariable,
};
use crate::policies::Ability;
use crate::proprietary::authorization::{AuthorizationContext, scope};

pub trait ScopedResource: Sync {
    fn workspace_id(&self) -> impl Future<Output = laravel::Result<String>> + Send;

    fn owner_id(&self) -> Option<&str>;

    fn scope(&self) -> &str;

    fn team_id(&self) -> Option<&str>;
}

pub async fn can_view<R: ScopedResource>(user: &User, resource: &R) -> laravel::Result<bool> {
    let workspace_id = resource.workspace_id().await?;
    let context = AuthorizationContext::for_current_or(user, &workspace_id).await?;

    Ok(scope::can_view(
        &context,
        &workspace_id,
        resource.owner_id(),
        resource.scope(),
        resource.team_id(),
    ))
}

pub async fn can_manage<R: ScopedResource>(user: &User, resource: &R) -> laravel::Result<bool> {
    let workspace_id = resource.workspace_id().await?;
    let context = AuthorizationContext::for_current_or(user, &workspace_id).await?;

    Ok(scope::can_manage(&context, &workspace_id, resource.owner_id()))
}

pub async fn can_use<R: ScopedResource>(user: &User, resource: &R) -> laravel::Result<bool> {
    let workspace_id = resource.workspace_id().await?;
    let context = AuthorizationContext::for_current_or(user, &workspace_id).await?;

    Ok(scope::can_use(
        &context,
        &workspace_id,
        resource.owner_id(),
        resource.scope(),
        resource.team_id(),
    ))
}

/// Checks an ability chosen at runtime. Abilities these policies don't define are denied.
pub async fn allows<R: ScopedResource>(user: &User, ability: Ability, resource: &R) -> laravel::Result<bool> {
    match ability {
        Ability::ViewAny | Ability::Create => Ok(true),
        Ability::View => can_view(user, resource).await,
        Ability::Update | Ability::Delete | Ability::Manage | Ability::ManageScope | Ability::TransferOwnership => {
            can_manage(user, resource).await
        }
        Ability::Use => can_use(user, resource).await,
        _ => Ok(false),
    }
}

macro_rules! scoped_policy {
    ($policy:ident, $model:ident) => {
        pub struct $policy;

        #[policy]
        impl $policy {
            pub fn view_any(_user: &User) -> bool {
                true
            }

            pub async fn view(user: &User, resource: &$model) -> laravel::Result<bool> {
                can_view(user, resource).await
            }

            pub fn create(_user: &User) -> bool {
                true
            }

            pub async fn update(user: &User, resource: &$model) -> laravel::Result<bool> {
                can_manage(user, resource).await
            }

            pub async fn delete(user: &User, resource: &$model) -> laravel::Result<bool> {
                can_manage(user, resource).await
            }

            pub async fn manage(user: &User, resource: &$model) -> laravel::Result<bool> {
                can_manage(user, resource).await
            }

            pub async fn manage_scope(user: &User, resource: &$model) -> laravel::Result<bool> {
                can_manage(user, resource).await
            }

            pub async fn transfer_ownership(user: &User, resource: &$model) -> laravel::Result<bool> {
                can_manage(user, resource).await
            }

            pub async fn r#use(user: &User, resource: &$model) -> laravel::Result<bool> {
                can_use(user, resource).await
            }
        }
    };
}

macro_rules! workspace_resource {
    ($model:ident, $scope:ident) => {
        impl ScopedResource for $model {
            async fn workspace_id(&self) -> laravel::Result<String> {
                Ok(self.workspace_id.clone())
            }

            fn owner_id(&self) -> Option<&str> {
                self.user_id.as_owner()
            }

            fn scope(&self) -> &str {
                &self.$scope
            }

            fn team_id(&self) -> Option<&str> {
                self.team_id.as_deref()
            }
        }
    };
}

macro_rules! flow_child_resource {
    ($model:ident) => {
        impl ScopedResource for $model {
            async fn workspace_id(&self) -> laravel::Result<String> {
                flow_workspace_id(self.flow.try_loaded(), &self.flow_id).await
            }

            fn owner_id(&self) -> Option<&str> {
                self.user_id.as_owner()
            }

            fn scope(&self) -> &str {
                &self.scope
            }

            fn team_id(&self) -> Option<&str> {
                self.team_id.as_deref()
            }
        }
    };
}

scoped_policy!(AiModelPolicy, AiModel);
workspace_resource!(AiModel, scope);

scoped_policy!(DataTablePolicy, DataTable);
workspace_resource!(DataTable, visibility);

scoped_policy!(IntegrationPolicy, Integration);
workspace_resource!(Integration, scope);

scoped_policy!(MailboxPolicy, Mailbox);
workspace_resource!(Mailbox, scope);

scoped_policy!(McpCredentialPolicy, McpCredential);
workspace_resource!(McpCredential, scope);

scoped_policy!(MediaAssetPolicy, MediaAsset);
workspace_resource!(MediaAsset, visibility);

scoped_policy!(MediaFolderPolicy, MediaFolder);
workspace_resource!(MediaFolder, visibility);

scoped_policy!(NotificationChannelPolicy, NotificationChannel);
workspace_resource!(NotificationChannel, scope);

scoped_policy!(SnippetPolicy, Snippet);
workspace_resource!(Snippet, scope);

scoped_policy!(UserVariablePolicy, UserVariable);
workspace_resource!(UserVariable, scope);

scoped_policy!(FlowActionPolicy, FlowAction);
flow_child_resource!(FlowAction);

scoped_policy!(FlowTriggerPolicy, FlowTrigger);
flow_child_resource!(FlowTrigger);

scoped_policy!(MailboxWatcherPolicy, MailboxWatcher);
flow_child_resource!(MailboxWatcher);

/// Prefers the eager-loaded flow: editor pages check every trigger and action of a flow.
async fn flow_workspace_id(flow: Option<&Flow>, flow_id: &str) -> laravel::Result<String> {
    if let Some(flow) = flow {
        return Ok(flow.workspace_id.clone());
    }

    Ok(db::table("flows")
        .filter(col("id").eq(flow_id))
        .value::<String>("workspace_id")
        .await?
        .unwrap_or_default())
}

trait OwnerColumn {
    fn as_owner(&self) -> Option<&str>;
}

impl OwnerColumn for String {
    fn as_owner(&self) -> Option<&str> {
        Some(self)
    }
}

impl OwnerColumn for Option<String> {
    fn as_owner(&self) -> Option<&str> {
        self.as_deref()
    }
}
