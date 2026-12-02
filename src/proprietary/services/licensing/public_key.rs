// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ed25519_dalek::{Signature, VerifyingKey};
use sha2::{Digest, Sha256};

// Pinned on purpose: a configurable key would let an operator forge license files and server responses.
const OFFICIAL_KEY: &str = "FuYZzYy5OnVdJeSTKkgl7CaZdAbSpILkKMtAxPc4eZU=";

pub fn material() -> laravel::Result<VerifyingKey> {
    let decoded = STANDARD
        .decode(OFFICIAL_KEY)
        .ok()
        .and_then(|bytes| <[u8; 32]>::try_from(bytes).ok())
        .ok_or_else(|| laravel::Error::msg("Invalid license public key."))?;

    VerifyingKey::from_bytes(&decoded).map_err(|_| laravel::Error::msg("Invalid license public key."))
}

/// The fingerprint reported to the license server so tampered installations are detected remotely.
pub fn fingerprint() -> String {
    hex::encode(Sha256::digest(OFFICIAL_KEY.as_bytes()))
}

/// Whether `signature` (base64) signs `payload`, or `None` when the signature isn't 64 bytes of base64.
pub fn verify_detached(signature: &str, payload: &str) -> laravel::Result<Option<bool>> {
    let Some(signature) = STANDARD
        .decode(signature)
        .ok()
        .and_then(|bytes| <[u8; 64]>::try_from(bytes).ok())
    else {
        return Ok(None);
    };

    Ok(Some(
        material()?
            .verify_strict(payload.as_bytes(), &Signature::from_bytes(&signature))
            .is_ok(),
    ))
}
