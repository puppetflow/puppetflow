use std::num::NonZeroU32;

use aws_lc_rs::cipher::{
    AES_256, DecryptingKey, DecryptionContext, EncryptingKey, EncryptionContext, UnboundCipherKey,
};
use aws_lc_rs::iv::FixedLength;
use aws_lc_rs::{hkdf, hmac, pbkdf2, rand};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;

const VERSION: [u8; 4] = [0xDE, 0xF5, 0x02, 0x00];
const SALT_BYTES: usize = 32;
const IV_BYTES: usize = 16;
const MAC_BYTES: usize = 32;
const MINIMUM_CIPHERTEXT_BYTES: usize = 84;
const PBKDF2_ITERATIONS: u32 = 100_000;
const ENCRYPTION_INFO: &[u8] = b"DefusePHP|V2|KeyForEncryption";
const AUTHENTICATION_INFO: &[u8] = b"DefusePHP|V2|KeyForAuthentication";

/// Encrypts auth codes and refresh tokens like `Crypto::encryptWithPassword` with the application
/// key as the password, so codes issued here and by the previous server stay interchangeable.
pub fn encrypt(plaintext: &[u8]) -> laravel::Result<String> {
    let password = application_key()?;
    let mut salt = [0_u8; SALT_BYTES];
    let mut iv = [0_u8; IV_BYTES];
    rand::fill(&mut salt).map_err(|_| laravel::Error::msg("Unable to generate an encryption salt."))?;
    rand::fill(&mut iv).map_err(|_| laravel::Error::msg("Unable to generate an encryption IV."))?;
    let (authentication_key, encryption_key) = derive_keys(&password, &salt)?;

    let mut encrypted = plaintext.to_vec();
    let key = UnboundCipherKey::new(&AES_256, &encryption_key)
        .and_then(EncryptingKey::ctr)
        .map_err(|_| laravel::Error::msg("Unable to build the encryption key."))?;
    key.less_safe_encrypt(&mut encrypted, EncryptionContext::Iv128(FixedLength::from(iv)))
        .map_err(|_| laravel::Error::msg("Unable to encrypt the payload."))?;

    let mut ciphertext = Vec::with_capacity(VERSION.len() + SALT_BYTES + IV_BYTES + encrypted.len() + MAC_BYTES);
    ciphertext.extend_from_slice(&VERSION);
    ciphertext.extend_from_slice(&salt);
    ciphertext.extend_from_slice(&iv);
    ciphertext.extend_from_slice(&encrypted);
    let tag = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, &authentication_key), &ciphertext);
    ciphertext.extend_from_slice(tag.as_ref());

    Ok(hex::encode(ciphertext))
}

/// Decrypts a value written by [`encrypt`], or `None` when it was tampered with or encrypted
/// under another key.
pub fn decrypt(ciphertext: &str) -> laravel::Result<Option<Vec<u8>>> {
    let password = application_key()?;
    let Ok(ciphertext) = hex::decode(ciphertext) else {
        return Ok(None);
    };
    if ciphertext.len() < MINIMUM_CIPHERTEXT_BYTES || ciphertext[..VERSION.len()] != VERSION {
        return Ok(None);
    }

    let salt = &ciphertext[VERSION.len()..VERSION.len() + SALT_BYTES];
    let iv_start = VERSION.len() + SALT_BYTES;
    let mut iv = [0_u8; IV_BYTES];
    iv.copy_from_slice(&ciphertext[iv_start..iv_start + IV_BYTES]);
    let mac_start = ciphertext.len() - MAC_BYTES;
    let (authentication_key, encryption_key) = derive_keys(&password, salt)?;
    let authentic = hmac::verify(
        &hmac::Key::new(hmac::HMAC_SHA256, &authentication_key),
        &ciphertext[..mac_start],
        &ciphertext[mac_start..],
    );
    if authentic.is_err() {
        return Ok(None);
    }

    let mut plaintext = ciphertext[iv_start + IV_BYTES..mac_start].to_vec();
    let key = UnboundCipherKey::new(&AES_256, &encryption_key)
        .and_then(DecryptingKey::ctr)
        .map_err(|_| laravel::Error::msg("Unable to build the decryption key."))?;
    let decrypted = key
        .decrypt(&mut plaintext, DecryptionContext::Iv128(FixedLength::from(iv)))
        .map_err(|_| laravel::Error::msg("Unable to decrypt the payload."))?
        .to_vec();

    Ok(Some(decrypted))
}

fn derive_keys(password: &[u8], salt: &[u8]) -> laravel::Result<([u8; 32], [u8; 32])> {
    let prehash = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, password);
    let mut prekey = [0_u8; 32];
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        NonZeroU32::new(PBKDF2_ITERATIONS).expect("non-zero iterations"),
        salt,
        prehash.as_ref(),
        &mut prekey,
    );

    Ok((
        hkdf_expand(&prekey, salt, AUTHENTICATION_INFO)?,
        hkdf_expand(&prekey, salt, ENCRYPTION_INFO)?,
    ))
}

fn hkdf_expand(key: &[u8], salt: &[u8], info: &[u8]) -> laravel::Result<[u8; 32]> {
    let mut output = [0_u8; 32];
    hkdf::Salt::new(hkdf::HKDF_SHA256, salt)
        .extract(key)
        .expand(&[info], hkdf::HKDF_SHA256)
        .and_then(|okm| okm.fill(&mut output))
        .map_err(|_| laravel::Error::msg("Unable to derive the encryption keys."))?;

    Ok(output)
}

fn application_key() -> laravel::Result<Vec<u8>> {
    let config = laravel::config();
    let key = config
        .app
        .key
        .as_deref()
        .ok_or_else(|| laravel::Error::msg("No application encryption key has been specified."))?;

    match key.strip_prefix("base64:") {
        Some(encoded) => STANDARD
            .decode(encoded)
            .map_err(|_| laravel::Error::msg("The application encryption key is invalid.")),
        None => Ok(key.as_bytes().to_vec()),
    }
}
