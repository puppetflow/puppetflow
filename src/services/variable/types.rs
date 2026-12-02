use crate::models::UserVariable;
use crate::services::variable::otp;
use crate::services::variable::vault::VaultSecrets;

/// The variable types whose value is computed or fetched rather than stored: `otp` and `vault`.
#[derive(Default)]
pub(super) struct TypeResolvers {
    vault: VaultSecrets,
}

impl TypeResolvers {
    pub(super) fn supports(kind: &str) -> bool {
        matches!(kind, "otp" | "vault")
    }

    pub(super) fn is_secret(kind: &str) -> bool {
        Self::supports(kind)
    }

    pub(super) async fn resolve_value(
        &mut self,
        variable: &UserVariable,
        workspace_id: &str,
    ) -> laravel::Result<Option<String>> {
        match variable.kind.as_str() {
            "otp" => Ok(otp::compute_totp(&variable.value)),
            "vault" => {
                self.vault
                    .fetch(
                        &variable.value,
                        workspace_id,
                        variable.vault_integration_id.as_deref(),
                        false,
                    )
                    .await
            }
            _ => Ok(None),
        }
    }

    /// The `value` and `vault_field_type` the runtime receives for the variable.
    pub(super) async fn env_entry(
        &mut self,
        variable: &UserVariable,
        workspace_id: &str,
    ) -> laravel::Result<(Option<String>, Option<String>)> {
        match variable.kind.as_str() {
            "otp" => Ok((Some(otp::otpauth_uri(&variable.value)), Some("OTP".to_owned()))),
            "vault" => {
                let is_otp = variable.vault_field_type.as_deref() == Some("OTP");
                let value = self
                    .vault
                    .fetch(
                        &variable.value,
                        workspace_id,
                        variable.vault_integration_id.as_deref(),
                        is_otp,
                    )
                    .await?;

                Ok((value, variable.vault_field_type.clone()))
            }
            _ => Ok((Some(variable.value.to_string()), None)),
        }
    }
}
