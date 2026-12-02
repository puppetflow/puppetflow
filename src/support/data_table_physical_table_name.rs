use sha2::{Digest, Sha256};

const PREFIX: &str = "pf_data_table_";

#[derive(Debug, thiserror::Error)]
pub enum InvalidName {
    #[error("The data table ID is invalid.")]
    DataTableId,
    #[error("The SQL identifier is invalid.")]
    Identifier,
}

/// The physical table that stores a data table's rows, such as `pf_data_table_3f2a...`.
pub fn from_id(data_table_id: &str) -> Result<String, InvalidName> {
    let suffix = data_table_id.strip_prefix("dtbl_").ok_or(InvalidName::DataTableId)?;
    let suffix = suffix.strip_suffix('\n').unwrap_or(suffix);
    if suffix.len() != 12 || !suffix.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return Err(InvalidName::DataTableId);
    }

    let hash = hex::encode(Sha256::digest(data_table_id.as_bytes()));

    Ok(format!("{PREFIX}{}", &hash[..40]))
}

pub fn assert_valid_identifier(identifier: &str) -> Result<(), InvalidName> {
    let identifier = identifier.strip_suffix('\n').unwrap_or(identifier);
    let mut bytes = identifier.bytes();
    let valid = bytes.next().is_some_and(|first| first.is_ascii_alphabetic())
        && identifier.len() <= 63
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');

    if valid { Ok(()) } else { Err(InvalidName::Identifier) }
}
