use laravel::db;
use laravel::prelude::*;

use crate::http::handlers::ai_models::summary::BulkIds;
use crate::http::{CurrentContext, FlashMessage};
use crate::models::{McpCredential, UserVariable};
use crate::proprietary::policies::{McpCredentialPolicy, UserVariablePolicy};

use super::write::MCP_CREDENTIALS;

pub async fn destroy(CurrentContext { user, .. }: CurrentContext, variable: UserVariable) -> laravel::Result<Redirect> {
    user.authorize(UserVariablePolicy::update, &variable).await?;

    let credential = match credential_of(&variable).await? {
        Some(credential)
            if !remaining_credential_ids(&variable.workspace_id, &[variable.id.clone()])
                .await?
                .contains(&credential.id) =>
        {
            user.authorize(McpCredentialPolicy::delete, &credential).await?;
            Some(credential)
        }
        _ => None,
    };

    db::transaction(async |_| {
        variable.clone().delete().await?;
        if let Some(credential) = credential.clone() {
            credential.delete().await?;
        }

        Ok(())
    })
    .await?;

    Ok(Redirect::back().with_success("Variable deleted."))
}

pub async fn destroy_batch(
    CurrentContext { user, workspace, .. }: CurrentContext,
    Valid(input): Valid<BulkIds>,
) -> laravel::Result<Redirect> {
    input.ensure_exist("user_variables", &workspace.id).await?;

    let variables = UserVariable::query()
        .filter(UserVariable::id.is_in(&input.ids))
        .order_by(UserVariable::id)
        .get()
        .await?;
    for variable in &variables {
        user.authorize(UserVariablePolicy::update, variable).await?;
    }

    let remaining = remaining_credential_ids(&workspace.id, &input.ids).await?;
    let mut credentials: Vec<McpCredential> = Vec::new();
    for variable in &variables {
        if let Some(credential) = credential_of(variable).await?
            && !credentials.iter().any(|existing| existing.id == credential.id)
            && !remaining.contains(&credential.id)
        {
            credentials.push(credential);
        }
    }
    for credential in &credentials {
        user.authorize(McpCredentialPolicy::delete, credential).await?;
    }

    let count = variables.len();
    db::transaction_with_attempts(3, async |_| {
        for variable in variables.clone() {
            variable.delete().await?;
        }
        for credential in credentials.clone() {
            credential.delete().await?;
        }

        Ok(())
    })
    .await?;

    let message = if count == 1 {
        "Variable deleted.".to_owned()
    } else {
        format!("{count} variables deleted.")
    };

    Ok(Redirect::back().with_success(message))
}

async fn credential_of(variable: &UserVariable) -> laravel::Result<Option<McpCredential>> {
    if variable.kind != MCP_CREDENTIALS {
        return Ok(None);
    }

    McpCredential::query()
        .filter(McpCredential::id.eq(&*variable.value))
        .filter(McpCredential::workspace_id.eq(&variable.workspace_id))
        .first()
        .await
}

async fn remaining_credential_ids(
    workspace_id: &str,
    excluded_variable_ids: &[String],
) -> laravel::Result<Vec<String>> {
    let mut ids: Vec<String> = UserVariable::query()
        .filter(UserVariable::workspace_id.eq(workspace_id))
        .filter(UserVariable::kind.eq(MCP_CREDENTIALS))
        .filter(UserVariable::id.is_not_in(excluded_variable_ids))
        .get()
        .await?
        .into_iter()
        .map(|variable| variable.value.into_inner())
        .filter(|credential_id| !credential_id.is_empty())
        .collect();
    ids.dedup();

    Ok(ids)
}
